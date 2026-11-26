//! Move-safety tests on REAL temp-directory fixtures (round 2): sync-root routing of plain
//! folders, recoverable-delete refusal of folders holding cloud items, local-drop/undo guards, and
//! the copy-verify-delete gate (`stamp_source_for_move` / `verify_move_copy`).
//!
//! Wiring (in `stack_popup.rs`, next to the other reparse test modules):
//! ```ignore
//! #[cfg(all(test, windows))]
//! #[path = "stack_popup/reparse_move_safety_tests.rs"]
//! mod reparse_move_safety_tests;
//! ```
//!
//! The CopyDelete flow is planned (not cross-volume): a plain DIRECTORY inside a sync root that is
//! moved out is copied, verified and only then deleted. The progress callback runs after each
//! copied file, so it is the hook that mutates the source or destination "during" the copy. A
//! genuine cross-volume rename failure cannot be produced on a single-volume machine and the
//! rename step has no injection seam; the cross-volume branch shares `stamp_source_for_move`,
//! `verify_move_copy` and `remove_after_move_copy` with the planned branch exercised here.
use super::file_ops::{move_path_with_fallback_journal, move_path_with_fallback_journal_progress};
use super::local_drop::{stage_deleted_items, undo_moves, Sources, UndoItem};
use super::models::StackLocalDropResult;
use super::reparse::MoveMethod;
use super::reparse_test_support::*;
use std::cell::Cell;
use std::fs;
use std::path::{Path, PathBuf};

macro_rules! fixture {
    ($what:expr, $result:expr) => {
        if fixture_or_skip($what, $result).is_none() {
            return;
        }
    };
}

fn is_plain_dir(path: &Path) -> bool {
    let attrs = attributes(path);
    attrs & ATTR_DIRECTORY != 0 && attrs & ATTR_REPARSE_POINT == 0
}

/// True when `root` or anything below it (never following links) is a reparse point.
fn tree_has_reparse(root: &Path) -> bool {
    if !exists_nofollow(root) {
        return false;
    }
    if has_reparse_attribute(root) {
        return true;
    }
    let Ok(entries) = fs::read_dir(root) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let path = entry.path();
        fs::symlink_metadata(&path)
            .map(|m| m.is_dir())
            .unwrap_or(false)
            && tree_has_reparse(&path)
            || has_reparse_attribute(&path)
    })
}

fn staging_root(sb: &Sandbox) -> PathBuf {
    sb.path("recovery/stack-deleted")
}

fn staged_payloads(sb: &Sandbox) -> usize {
    fn count(dir: &Path, name: &str) -> usize {
        let Ok(entries) = fs::read_dir(dir) else {
            return 0;
        };
        entries
            .flatten()
            .map(|entry| {
                let path = entry.path();
                let is_dir = fs::symlink_metadata(&path)
                    .map(|m| m.is_dir() && !m.file_type().is_symlink())
                    .unwrap_or(false);
                usize::from(entry.file_name() == name) + if is_dir { count(&path, name) } else { 0 }
            })
            .sum()
    }
    count(&staging_root(sb), "payload")
}

fn journal_state(dir: &Path) -> String {
    let files: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .collect();
    assert_eq!(files.len(), 1, "exactly one journal entry: {files:?}");
    let value: serde_json::Value = serde_json::from_slice(&fs::read(&files[0]).unwrap()).unwrap();
    value["state"].as_str().unwrap().to_string()
}

// ---------------------------------------------------------------- plain folders leaving a root

/// `OneDrive` (Cloud root) with plain folders; `out` is an ordinary sibling.
fn root_with_plain_folders(sb: &Sandbox) -> Option<PathBuf> {
    let root = sb.dir("OneDrive");
    sb.file("OneDrive/PlainOnly/a.txt", b"aaa");
    sb.file("OneDrive/PlainOnly/sub/b.txt", b"bb");
    sb.file("OneDrive/HoldsCloud/keep.txt", b"keep");
    sb.file("OneDrive/HoldsCloud/c.txt", b"cloud-bytes");
    sb.file("OneDrive/Outer/Mid/Deep/c.txt", b"deep-cloud");
    sb.file("OneDrive/Outer/Mid/side.txt", b"side");
    sb.dir("out");
    fixture_or_skip(
        "cloud file",
        set_reparse_tag(&root.join("HoldsCloud/c.txt"), TAG_CLOUD),
    )?;
    fixture_or_skip(
        "cloud file",
        set_reparse_tag(&root.join("Outer/Mid/Deep/c.txt"), TAG_CLOUD),
    )?;
    fixture_or_skip("cloud root", set_reparse_tag(&root, TAG_CLOUD))?;
    Some(root)
}

#[test]
fn a_plain_folder_with_a_cloud_child_cut_out_of_a_root_never_leaves_a_renamed_stub() {
    for (folder, cloud_file) in [
        ("HoldsCloud", "HoldsCloud/c.txt"),
        ("Outer", "Outer/Mid/Deep/c.txt"),
    ] {
        for journaled in [false, true] {
            let sb = Sandbox::new("plain-with-cloud-out");
            let Some(root) = root_with_plain_folders(&sb) else {
                return;
            };
            let journal = sb.dir("journal");
            let source = root.join(folder);
            let destination = sb.path(&format!("out/{folder}"));

            let result = move_path_with_fallback_journal(
                &source,
                &destination,
                journaled.then_some(journal.as_path()),
            );

            // The cloud file cannot be read here (no provider), so the copy must fail; if a future
            // provider made it readable the move may succeed. Either way: no stub is renamed out.
            assert!(
                !tree_has_reparse(&destination),
                "{folder} journaled={journaled}: a reparse stub reached the destination"
            );
            match result {
                Err(error) => {
                    assert!(error.contains("Failed"), "{error}");
                    assert!(
                        has_reparse_attribute(&root.join(cloud_file)),
                        "{folder}: source kept on failure"
                    );
                    assert!(
                        is_plain_dir(&source),
                        "{folder}: source folder kept on failure"
                    );
                    if journaled {
                        assert_eq!(journal_state(&journal), "failed");
                    }
                }
                Ok(()) => assert!(!exists_nofollow(&source), "{folder}: copied then deleted"),
            }
        }
    }
}

#[test]
fn a_plain_folder_without_cloud_items_leaves_a_root_by_verified_copy_and_delete() {
    for journaled in [false, true] {
        let sb = Sandbox::new("plain-out");
        let Some(root) = root_with_plain_folders(&sb) else {
            return;
        };
        let journal = sb.dir("journal");
        let destination = sb.path("out/PlainOnly");
        move_path_with_fallback_journal(
            &root.join("PlainOnly"),
            &destination,
            journaled.then_some(journal.as_path()),
        )
        .unwrap();
        assert!(is_plain_dir(&destination));
        assert_eq!(fs::read(destination.join("a.txt")).unwrap(), b"aaa");
        assert_eq!(fs::read(destination.join("sub/b.txt")).unwrap(), b"bb");
        assert!(
            !exists_nofollow(&root.join("PlainOnly")),
            "source removed after verify"
        );
        if journaled {
            assert_eq!(journal_state(&journal), "completed");
        }
    }
}

#[test]
fn a_plain_file_leaves_a_root_by_rename() {
    let sb = Sandbox::new("plain-file-out");
    let Some(root) = root_with_plain_folders(&sb) else {
        return;
    };
    let file = root.join("PlainOnly/a.txt");
    let moved = Cell::new(None);
    move_path_with_fallback_journal_progress(
        &file,
        &sb.path("out/a.txt"),
        None,
        &mut |_, _| {},
        &mut || Ok(()),
        &mut || {},
        &mut |method| moved.set(Some(method)),
    )
    .unwrap();
    assert_eq!(moved.get(), Some(MoveMethod::Rename));
    assert_eq!(fs::read(sb.path("out/a.txt")).unwrap(), b"aaa");
    assert!(!file.exists());
}

// ---------------------------------------------------------------- delete staging and cloud descendants

#[test]
fn delete_staging_refuses_a_plain_folder_inside_a_root_holding_a_cloud_descendant() {
    let sb = Sandbox::new("delete-holds-cloud");
    let Some(root) = root_with_plain_folders(&sb) else {
        return;
    };
    for (folder, cloud_file, what) in [
        ("HoldsCloud", "HoldsCloud/c.txt", "direct cloud child"),
        ("Outer", "Outer/Mid/Deep/c.txt", "nested cloud descendant"),
        ("Outer/Mid", "Outer/Mid/Deep/c.txt", "intermediate folder"),
    ] {
        let item = root.join(folder);
        let (result, undo) =
            stage_deleted_items(std::slice::from_ref(&item), &staging_root(&sb)).unwrap();
        assert_eq!(
            (result.deleted, result.failures.len(), undo.len()),
            (0, 1, 0),
            "{what}"
        );
        assert!(
            result.failures[0].message.contains(MSG_DELETE_REFUSED),
            "{what}: {}",
            result.failures[0].message
        );
        assert!(is_plain_dir(&item), "{what}: folder untouched");
        assert!(
            has_reparse_attribute(&root.join(cloud_file)),
            "{what}: cloud item untouched"
        );
        assert_eq!(staged_payloads(&sb), 0, "{what}: nothing may be staged");
    }
}

#[test]
fn delete_staging_allows_plain_folders_and_files_inside_a_root_without_cloud_items() {
    let sb = Sandbox::new("delete-plain-in-root");
    let Some(root) = root_with_plain_folders(&sb) else {
        return;
    };
    let folder = root.join("PlainOnly");
    let file = root.join("Outer/Mid/side.txt");
    let (result, undo) =
        stage_deleted_items(&[folder.clone(), file.clone()], &staging_root(&sb)).unwrap();
    assert_eq!(
        (result.deleted, result.failures.len(), undo.len()),
        (2, 0, 2),
        "{:?}",
        result.failures
    );
    assert!(!folder.exists() && !file.exists());
    let undone = undo_moves(undo);
    assert_eq!(
        (undone.moved, undone.failures.len()),
        (2, 0),
        "{:?}",
        undone.failures
    );
    assert_eq!(fs::read(folder.join("sub/b.txt")).unwrap(), b"bb");
    assert_eq!(fs::read(&file).unwrap(), b"side");
}

#[test]
fn delete_staging_does_not_follow_a_junction_when_looking_for_cloud_descendants() {
    let sb = Sandbox::new("delete-junction-walk");
    let Some(root) = root_with_plain_folders(&sb) else {
        return;
    };
    // A folder outside the root that holds a cloud item; a junction to it sits in a plain folder.
    let elsewhere = sb.dir("elsewhere");
    let outside_cloud = elsewhere.join("c.txt");
    fixture!(
        "cloud file",
        make_tagged_file(&outside_cloud, b"x", TAG_CLOUD)
    );
    let folder = root.join("PlainOnly");
    fixture!("junction", make_junction(&folder.join("link"), &elsewhere));

    let (result, undo) =
        stage_deleted_items(std::slice::from_ref(&folder), &staging_root(&sb)).unwrap();

    assert_eq!(
        (result.deleted, result.failures.len()),
        (1, 0),
        "{:?}",
        result.failures
    );
    assert!(
        !exists_nofollow(&folder),
        "folder staged with its junction inside"
    );
    assert!(
        has_reparse_attribute(&outside_cloud),
        "the junction target is untouched"
    );
    assert_eq!(undo.len(), 1);
}

#[test]
fn delete_staging_allows_a_folder_with_a_cloud_descendant_outside_any_sync_root() {
    let sb = Sandbox::new("delete-outside-root");
    let folder = sb.dir("p/Folder");
    let cloud = folder.join("sub/c.txt");
    fixture!("cloud file", make_tagged_file(&cloud, b"x", TAG_CLOUD));

    let (result, _undo) =
        stage_deleted_items(std::slice::from_ref(&folder), &staging_root(&sb)).unwrap();

    assert_eq!(
        (result.deleted, result.failures.len()),
        (1, 0),
        "{:?}",
        result.failures
    );
    assert!(!exists_nofollow(&folder));
}

// ---------------------------------------------------------------- local drop and undo guards

fn drop_items(
    parent: &Path,
    names: &[&str],
    destination: &str,
) -> Option<Result<(StackLocalDropResult, Vec<UndoItem>), String>> {
    let paths: Vec<PathBuf> = names.iter().map(|name| parent.join(name)).collect();
    Sources::snapshot(&paths).map(|sources| sources.commit(&parent.join(destination)))
}

#[test]
fn local_drop_moves_a_cloud_item_under_a_plain_folder_that_sits_inside_a_root() {
    let sb = Sandbox::new("drop-gap");
    let root = sb.dir("OneDrive");
    sb.file("OneDrive/Plain/CloudA/a.txt", b"aaa");
    sb.dir("OneDrive/Plain/Dest");
    fixture!(
        "cloud dir",
        set_reparse_tag(&root.join("Plain/CloudA"), TAG_CLOUD)
    );
    fixture!("cloud root", set_reparse_tag(&root, TAG_CLOUD));
    let parent = root.join("Plain");

    let (result, undo) = drop_items(&parent, &["CloudA"], "Dest")
        .expect("snapshot")
        .unwrap();

    assert_eq!(
        (result.moved, result.failures.len()),
        (1, 0),
        "{:?}",
        result.failures
    );
    assert!(
        has_reparse_attribute(&parent.join("Dest/CloudA")),
        "renamed within the root"
    );
    let undone = undo_moves(undo);
    assert_eq!(
        (undone.moved, undone.failures.len()),
        (1, 0),
        "{:?}",
        undone.failures
    );
    assert!(has_reparse_attribute(&parent.join("CloudA")));
}

#[test]
fn undo_of_a_plain_file_dropped_into_a_cloud_folder_returns_it() {
    let sb = Sandbox::new("undo-plain-file-from-cloud");
    let parent = sb.dir("p");
    sb.file("p/f.txt", b"f");
    fixture!(
        "cloud dest",
        make_tagged_dir(&parent.join("CloudDest"), TAG_CLOUD)
    );

    let (result, undo) = drop_items(&parent, &["f.txt"], "CloudDest")
        .unwrap()
        .unwrap();
    assert_eq!(result.moved, 1, "{:?}", result.failures);
    let undone = undo_moves(undo);
    assert_eq!(
        (undone.moved, undone.failures.len()),
        (1, 0),
        "{:?}",
        undone.failures
    );
    assert_eq!(fs::read(parent.join("f.txt")).unwrap(), b"f");
}

#[test]
fn undo_of_a_plain_folder_dropped_into_a_cloud_folder_is_safe_either_way() {
    // A plain folder leaving a root is copy-verify-delete, which undo cannot do: it may be refused,
    // but it must never be renamed out half-way or lost.
    let sb = Sandbox::new("undo-plain-dir-from-cloud");
    let parent = sb.dir("p");
    sb.file("p/Folder/inner.txt", b"i");
    fixture!(
        "cloud dest",
        make_tagged_dir(&parent.join("CloudDest"), TAG_CLOUD)
    );

    let (result, undo) = drop_items(&parent, &["Folder"], "CloudDest")
        .unwrap()
        .unwrap();
    assert_eq!(result.moved, 1, "{:?}", result.failures);
    let undone = undo_moves(undo);
    if undone.moved == 1 {
        assert_eq!(fs::read(parent.join("Folder/inner.txt")).unwrap(), b"i");
    } else {
        assert_eq!(undone.failures.len(), 1);
        assert_eq!(
            fs::read(parent.join("CloudDest/Folder/inner.txt")).unwrap(),
            b"i",
            "refused undo leaves the folder where it is"
        );
        assert!(!exists_nofollow(&parent.join("Folder")));
    }
}

#[test]
fn undo_refuses_to_rename_an_item_that_became_a_sync_root_after_the_move() {
    let sb = Sandbox::new("undo-became-cloud");
    let parent = sb.dir("p");
    sb.file("p/f.txt", b"f");
    sb.dir("p/Dest");

    let (result, undo) = drop_items(&parent, &["f.txt"], "Dest").unwrap().unwrap();
    assert_eq!(result.moved, 1, "{:?}", result.failures);
    // The moved item is now a cloud placeholder whose parent is not cloud: it IS a sync root.
    fixture!(
        "cloud file",
        set_reparse_tag(&parent.join("Dest/f.txt"), TAG_CLOUD)
    );

    let undone = undo_moves(undo);

    assert_eq!(undone.moved, 0);
    assert_eq!(undone.failures.len(), 1);
    assert!(
        undone.failures[0].message.contains(MSG_SYNC_FOLDER),
        "{}",
        undone.failures[0].message
    );
    assert!(
        has_reparse_attribute(&parent.join("Dest/f.txt")),
        "item stays put"
    );
    assert!(!exists_nofollow(&parent.join("f.txt")));
}

#[test]
fn ordinary_undo_outside_any_sync_root_is_never_refused() {
    let sb = Sandbox::new("undo-ordinary");
    let parent = sb.dir("p");
    sb.file("p/f.txt", b"f");
    sb.file("p/Folder/inner.txt", b"i");
    sb.dir("p/Dest");

    let (result, undo) = drop_items(&parent, &["f.txt", "Folder"], "Dest")
        .unwrap()
        .unwrap();
    assert_eq!((result.moved, undo.len()), (2, 2));
    let undone = undo_moves(undo);
    assert_eq!(
        (undone.moved, undone.failures.len()),
        (2, 0),
        "{:?}",
        undone.failures
    );
    assert_eq!(fs::read(parent.join("Folder/inner.txt")).unwrap(), b"i");
}

// ---------------------------------------------------------------- copy-verify-delete gate

const FILES: [(&str, &str); 3] = [
    ("f1.txt", "data-1"),
    ("f2.txt", "data-22"),
    ("sub/f3.txt", "data-333"),
];

/// Root (Cloud) holding the plain folder `Plain`; moving it to `out/Plain` is a planned CopyDelete.
fn copy_delete_fixture(sb: &Sandbox) -> Option<(PathBuf, PathBuf)> {
    let root = sb.dir("OneDrive");
    for (relative, content) in FILES {
        sb.file(&format!("OneDrive/Plain/{relative}"), content.as_bytes());
    }
    sb.dir("out");
    fixture_or_skip("cloud root", set_reparse_tag(&root, TAG_CLOUD))?;
    Some((root.join("Plain"), sb.path("out/Plain")))
}

struct Outcome {
    result: Result<(), String>,
    deleting_called: bool,
    moved: Option<MoveMethod>,
}

/// Runs the planned CopyDelete move. `mutate(copied_source_path, source, destination)` fires once,
/// right after the first file was copied.
fn run_copy_delete(
    source: &Path,
    destination: &Path,
    journal: Option<&Path>,
    mutate: impl Fn(&Path, &Path, &Path),
) -> Outcome {
    let fired = Cell::new(false);
    let deleting = Cell::new(false);
    let moved = Cell::new(None);
    let result = move_path_with_fallback_journal_progress(
        source,
        destination,
        journal,
        &mut |copied: &Path, _bytes| {
            if !fired.replace(true) {
                mutate(copied, source, destination);
            }
        },
        &mut || Ok(()),
        &mut || deleting.set(true),
        &mut |method| moved.set(Some(method)),
    );
    Outcome {
        result,
        deleting_called: deleting.get(),
        moved: moved.get(),
    }
}

fn assert_source_kept_untouched_except(source: &Path, touched: Option<&Path>) {
    for (relative, content) in FILES {
        let path = source.join(relative);
        if Some(path.as_path()) == touched {
            continue;
        }
        assert_eq!(
            fs::read(&path).unwrap(),
            content.as_bytes(),
            "{relative} kept intact"
        );
    }
}

fn destination_of(copied: &Path, source: &Path, destination: &Path) -> PathBuf {
    destination.join(copied.strip_prefix(source).unwrap())
}

#[test]
fn copy_delete_success_verifies_then_removes_the_source() {
    for journaled in [false, true] {
        let sb = Sandbox::new("cd-success");
        let Some((source, destination)) = copy_delete_fixture(&sb) else {
            return;
        };
        let journal = sb.dir("journal");
        let outcome = run_copy_delete(
            &source,
            &destination,
            journaled.then_some(journal.as_path()),
            |_, _, _| {},
        );
        outcome.result.unwrap();
        assert!(outcome.deleting_called);
        assert_eq!(outcome.moved, Some(MoveMethod::CopyDelete));
        assert!(!exists_nofollow(&source));
        assert!(is_plain_dir(&destination));
        for (relative, content) in FILES {
            assert_eq!(
                fs::read(destination.join(relative)).unwrap(),
                content.as_bytes()
            );
        }
        if journaled {
            assert_eq!(journal_state(&journal), "completed");
        }
    }
}

type Tamper = (&'static str, fn(&Path, &Path, &Path));

fn source_tampers() -> Vec<Tamper> {
    vec![
        ("an entry added to the source", |_, source, _| {
            fs::write(source.join("added.txt"), b"new").unwrap();
        }),
        ("a copied entry removed from the source", |copied, _, _| {
            fs::remove_file(copied).unwrap();
        }),
        (
            "a copied file replaced by a folder in the source",
            |copied, _, _| {
                fs::remove_file(copied).unwrap();
                fs::create_dir(copied).unwrap();
            },
        ),
        ("a copied file resized in the source", |copied, _, _| {
            use std::io::Write;
            let mut file = fs::OpenOptions::new().append(true).open(copied).unwrap();
            file.write_all(b"+more").unwrap();
        }),
        (
            "a copied file re-timed with the same size",
            |copied, _, _| {
                let file = fs::OpenOptions::new().write(true).open(copied).unwrap();
                let old = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
                file.set_modified(old).unwrap();
            },
        ),
    ]
}

#[test]
fn copy_delete_keeps_the_source_when_it_changes_during_the_copy() {
    for (what, tamper) in source_tampers() {
        for journaled in [false, true] {
            let sb = Sandbox::new("cd-source-tamper");
            let Some((source, destination)) = copy_delete_fixture(&sb) else {
                return;
            };
            let journal = sb.dir("journal");
            let touched = Cell::new(None::<PathBuf>);
            let outcome = run_copy_delete(
                &source,
                &destination,
                journaled.then_some(journal.as_path()),
                |copied, source, destination| {
                    touched.set(Some(copied.to_path_buf()));
                    tamper(copied, source, destination);
                },
            );
            let label = format!("{what} (journaled={journaled})");
            let error = outcome.result.expect_err(&label);
            assert!(
                error.contains("changed while it was being copied"),
                "{label}: {error}"
            );
            assert!(!outcome.deleting_called, "{label}: nothing may be deleted");
            assert!(outcome.moved.is_none(), "{label}");
            assert!(is_plain_dir(&source), "{label}: source folder kept");
            assert_source_kept_untouched_except(&source, touched.take().as_deref());
            if journaled {
                assert_eq!(journal_state(&journal), "failed", "{label}");
            }
        }
    }
}

#[test]
fn copy_delete_keeps_the_source_when_a_link_appears_inside_it() {
    for journaled in [false, true] {
        let sb = Sandbox::new("cd-nested-link");
        let Some((source, destination)) = copy_delete_fixture(&sb) else {
            return;
        };
        let target = sb.dir("link-target");
        sb.file("link-target/secret.txt", b"s");
        let journal = sb.dir("journal");
        let linked = Cell::new(false);
        let outcome = run_copy_delete(
            &source,
            &destination,
            journaled.then_some(journal.as_path()),
            |_, source, _| {
                linked.set(make_junction(&source.join("jlink"), &target).is_ok());
            },
        );
        if !linked.get() {
            eprintln!("SKIP: cannot create junction fixture");
            return;
        }
        assert!(outcome.result.is_err(), "journaled={journaled}");
        assert!(!outcome.deleting_called);
        assert!(is_plain_dir(&source));
        assert_eq!(
            fs::read(target.join("secret.txt")).unwrap(),
            b"s",
            "link target untouched"
        );
        assert_source_kept_untouched_except(&source, None);
        if journaled {
            assert_eq!(journal_state(&journal), "failed");
        }
    }
}

#[test]
fn copy_delete_refuses_a_source_that_already_holds_a_link() {
    let sb = Sandbox::new("cd-preexisting-link");
    let Some((source, destination)) = copy_delete_fixture(&sb) else {
        return;
    };
    let target = sb.dir("link-target");
    fixture!("junction", make_junction(&source.join("jlink"), &target));
    let outcome = run_copy_delete(&source, &destination, None, |_, _, _| {});
    assert!(outcome.result.is_err());
    assert!(!outcome.deleting_called);
    assert!(exists_nofollow(&source.join("jlink")));
    assert_source_kept_untouched_except(&source, None);
}

fn dest_tampers() -> Vec<Tamper> {
    vec![
        (
            "a copied file missing from the destination",
            |copied, source, destination| {
                fs::remove_file(destination_of(copied, source, destination)).unwrap();
            },
        ),
        ("an extra entry in the destination", |_, _, destination| {
            fs::write(destination.join("extra.txt"), b"extra").unwrap();
        }),
        (
            "a short copied file in the destination",
            |copied, source, destination| {
                let file = fs::OpenOptions::new()
                    .write(true)
                    .open(destination_of(copied, source, destination))
                    .unwrap();
                file.set_len(1).unwrap();
            },
        ),
        (
            "a copied file replaced by a folder in the destination",
            |copied, source, destination| {
                let target = destination_of(copied, source, destination);
                fs::remove_file(&target).unwrap();
                fs::create_dir(&target).unwrap();
            },
        ),
    ]
}

#[test]
fn copy_delete_keeps_the_source_when_the_destination_does_not_match() {
    for (what, tamper) in dest_tampers() {
        for journaled in [false, true] {
            let sb = Sandbox::new("cd-dest-tamper");
            let Some((source, destination)) = copy_delete_fixture(&sb) else {
                return;
            };
            let journal = sb.dir("journal");
            let outcome = run_copy_delete(
                &source,
                &destination,
                journaled.then_some(journal.as_path()),
                tamper,
            );
            let label = format!("{what} (journaled={journaled})");
            assert!(outcome.result.is_err(), "{label}");
            assert!(!outcome.deleting_called, "{label}: nothing may be deleted");
            assert!(outcome.moved.is_none(), "{label}");
            assert!(is_plain_dir(&source), "{label}");
            assert_source_kept_untouched_except(&source, None);
            if journaled {
                assert_eq!(journal_state(&journal), "failed", "{label}");
            }
        }
    }
}
