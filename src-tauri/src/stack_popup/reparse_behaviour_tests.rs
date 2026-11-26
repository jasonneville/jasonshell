//! WIN-34 / WIN-35 behaviour tests on REAL temp-directory fixtures (filesystem E2E).
//!
//! Uses only APIs that exist today, so they give behavioural RED before the fix:
//! copy / scan / paste guards, `StackItem` classification, folder listing, local drop
//! (move + undo), cut/paste moves, and recoverable-delete staging.
//!
//! Wiring (in `stack_popup.rs`, next to the other test modules):
//! ```ignore
//! #[cfg(all(test, windows))]
//! #[path = "stack_popup/reparse_test_support.rs"]
//! mod reparse_test_support;
//! #[cfg(all(test, windows))]
//! #[path = "stack_popup/reparse_behaviour_tests.rs"]
//! mod reparse_behaviour_tests;
//! ```
//!
//! Contract under test (design):
//! * Only NAME-SURROGATE reparse points (junction, symlink) are "links": copy refuses them with the
//!   existing message, `StackItem.is_reparse_point` is true, local drop refuses them.
//! * Cloud (OneDrive placeholder 0x9000_X01A) and other data reparse points (dedup, AppExecLink,
//!   WOF, WCI) are ordinary items: shown as plain rows, copied by content through the normal open
//!   (open errors surface), accepted by local drop as source and destination.
//! * A Cloud item is never renamed out of its sync root, and a sync root itself is never moved.
//! * Delete staging keeps refusing every reparse item, with the OneDrive/reparse message.
use super::local_drop::{stage_deleted_items, undo_moves, Sources, UndoItem};
use super::models::StackLocalDropResult;
use super::reparse_test_support::*;
use super::{
    file_ops::{
        copy_path, copy_path_with_journal, ensure_paste_destination_allowed,
        move_path_with_fallback_journal, scan_copy_totals,
    },
    items::stack_item_from_path,
    paging::read_stack_folder_page,
};
use std::fs;
use std::path::{Path, PathBuf};

fn is_plain_dir(path: &Path) -> bool {
    let attrs = attributes(path);
    attrs & ATTR_DIRECTORY != 0 && attrs & ATTR_REPARSE_POINT == 0
}

macro_rules! fixture {
    ($what:expr, $result:expr) => {
        if fixture_or_skip($what, $result).is_none() {
            return;
        }
    };
}

/// Builds `root/<name>` as a Cloud directory holding `files` (relative path, content); nested
/// folders are tagged Cloud too (bottom-up), like real OneDrive placeholders.
fn cloud_tree(sb: &Sandbox, name: &str, files: &[(&str, &str)]) -> PathBuf {
    let root = sb.dir(name);
    let mut dirs = Vec::new();
    for (relative, content) in files {
        let path = root.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, content).unwrap();
        let mut parent = path.parent().unwrap().to_path_buf();
        while parent != root {
            if !dirs.contains(&parent) {
                dirs.push(parent.clone());
            }
            parent = parent.parent().unwrap().to_path_buf();
        }
    }
    dirs.sort_by_key(|dir| std::cmp::Reverse(dir.components().count()));
    for dir in dirs {
        set_reparse_tag(&dir, TAG_CLOUD).unwrap();
    }
    set_reparse_tag(&root, TAG_CLOUD).unwrap();
    root
}

fn paths_named(root: &Path, name: &str) -> Vec<PathBuf> {
    let mut found = Vec::new();
    fn walk(dir: &Path, name: &str, found: &mut Vec<PathBuf>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if entry.file_name() == name {
                found.push(path.clone());
            }
            if fs::symlink_metadata(&path)
                .map(|m| m.is_dir() && !m.file_type().is_symlink())
                .unwrap_or(false)
            {
                walk(&path, name, found);
            }
        }
    }
    walk(root, name, &mut found);
    found
}

// ---------------------------------------------------------------- StackItem classification

#[test]
fn plain_file_and_folder_are_not_reparse_rows() {
    let sb = Sandbox::new("item-plain");
    let file = sb.file("note.txt", b"x");
    let dir = sb.dir("folder");
    let file_item = stack_item_from_path(file).unwrap();
    let dir_item = stack_item_from_path(dir).unwrap();
    assert!(!file_item.is_reparse_point && !file_item.is_symlink);
    assert_eq!(
        (file_item.kind.as_str(), file_item.type_label.as_str()),
        ("file", "TXT File")
    );
    assert!(!dir_item.is_reparse_point && !dir_item.is_symlink);
    assert_eq!(
        (dir_item.kind.as_str(), dir_item.type_label.as_str()),
        ("folder", "Folder")
    );
}

#[test]
fn junction_row_is_a_reparse_link() {
    let sb = Sandbox::new("item-junction");
    let target = sb.dir("target");
    let link = sb.path("link");
    fixture!("junction", make_junction(&link, &target));
    let item = stack_item_from_path(link).unwrap();
    assert!(item.is_reparse_point, "junction must stay a link row");
    assert_eq!(item.kind, "folder");
    assert!(item.type_label.contains("Folder"), "{}", item.type_label);
}

#[test]
fn symlink_rows_are_reparse_links() {
    let sb = Sandbox::new("item-symlink");
    let dir_target = sb.dir("dir-target");
    let file_target = sb.file("file-target.txt", b"x");
    let dir_link = sb.path("dir-link");
    let file_link = sb.path("file-link.txt");
    fixture!("dir symlink", make_dir_symlink(&dir_link, &dir_target));
    fixture!("file symlink", make_file_symlink(&file_link, &file_target));
    for link in [dir_link, file_link] {
        let item = stack_item_from_path(link.clone()).unwrap();
        assert!(item.is_reparse_point || item.is_symlink, "{link:?}");
        assert!(
            item.is_reparse_point,
            "symlink must keep isReparsePoint: {link:?}"
        );
    }
}

#[test]
fn cloud_directory_row_is_an_ordinary_folder() {
    let sb = Sandbox::new("item-cloud-dir");
    let dir = cloud_tree(&sb, "OneDrive", &[("a.txt", "aaa")]);
    assert!(has_reparse_attribute(&dir));
    let item = stack_item_from_path(dir).unwrap();
    assert!(
        !item.is_reparse_point,
        "OneDrive folder must not be a Link row"
    );
    assert!(!item.is_symlink);
    assert_eq!(
        (item.kind.as_str(), item.type_label.as_str()),
        ("folder", "Folder")
    );
}

#[test]
fn cloud_file_row_is_an_ordinary_file() {
    let sb = Sandbox::new("item-cloud-file");
    let file = sb.path("doc.txt");
    fixture!("cloud file", make_tagged_file(&file, b"hello", TAG_CLOUD));
    let item = stack_item_from_path(file).unwrap();
    assert!(!item.is_reparse_point && !item.is_symlink);
    assert_eq!(
        (item.kind.as_str(), item.type_label.as_str()),
        ("file", "TXT File")
    );
}

#[test]
fn data_reparse_rows_are_ordinary() {
    let sb = Sandbox::new("item-data");
    for (name, tag) in [("dedup.bin", TAG_DEDUP), ("appexec.bin", TAG_APPEXECLINK)] {
        let file = sb.path(name);
        fixture!("data file", make_tagged_file(&file, b"data", tag));
        let item = stack_item_from_path(file).unwrap();
        assert!(!item.is_reparse_point, "{name}");
        assert_eq!(
            (item.kind.as_str(), item.type_label.as_str()),
            ("file", "BIN File"),
            "{name}"
        );
    }
    let dir = sb.path("data-dir");
    fixture!("data dir", make_tagged_dir(&dir, TAG_DEDUP));
    let item = stack_item_from_path(dir).unwrap();
    assert!(!item.is_reparse_point);
    assert_eq!(
        (item.kind.as_str(), item.type_label.as_str()),
        ("folder", "Folder")
    );
}

#[test]
fn folder_listing_marks_only_name_surrogates_as_links() {
    let sb = Sandbox::new("listing");
    let target = sb.dir("target");
    sb.file("plain.txt", b"p");
    let cloud = cloud_tree(&sb, "Cloud Folder", &[("a.txt", "a")]);
    fixture!(
        "data file",
        make_tagged_file(&sb.path("blob.bin"), b"d", TAG_DEDUP)
    );
    fixture!("junction", make_junction(&sb.path("Jump"), &target));
    assert!(has_reparse_attribute(&cloud));

    let page = read_stack_folder_page(sb.root.to_str().unwrap(), 0, 50).unwrap();
    let find = |name: &str| {
        page.items
            .iter()
            .find(|item| item.name == name)
            .unwrap_or_else(|| panic!("{name} missing from listing"))
    };
    assert!(!find("plain.txt").is_reparse_point);
    assert!(
        !find("Cloud Folder").is_reparse_point,
        "cloud folder must be a normal row"
    );
    assert_eq!(find("Cloud Folder").kind, "folder");
    assert!(!find("blob.bin").is_reparse_point);
    assert!(find("Jump").is_reparse_point, "junction stays a link row");
    assert!(page.warnings.is_empty(), "{:?}", page.warnings);
}

// ---------------------------------------------------------------- copy / scan / paste guard

#[test]
fn plain_tree_still_copies() {
    let sb = Sandbox::new("copy-plain");
    let src = sb.dir("src");
    sb.file("src/a.txt", b"aaa");
    sb.file("src/sub/b.txt", b"bb");
    copy_path(&src, &sb.path("dst")).unwrap();
    assert_eq!(fs::read(sb.path("dst/a.txt")).unwrap(), b"aaa");
    assert_eq!(fs::read(sb.path("dst/sub/b.txt")).unwrap(), b"bb");
    assert_eq!(scan_copy_totals(&src).unwrap(), (2, 5));
}

#[test]
fn junction_copy_and_scan_are_refused_without_touching_the_target() {
    let sb = Sandbox::new("copy-junction");
    let target = sb.dir("target");
    sb.file("target/secret.txt", b"s");
    let link = sb.path("link");
    fixture!("junction", make_junction(&link, &target));

    let error = copy_path(&link, &sb.path("dst")).unwrap_err();
    assert!(error.contains(MSG_COPY_REFUSED), "{error}");
    assert!(!sb.path("dst").exists());
    assert!(scan_copy_totals(&link)
        .unwrap_err()
        .contains(MSG_COPY_REFUSED));

    // A junction nested in an otherwise plain folder still aborts and is never followed.
    let folder = sb.dir("folder");
    fixture!(
        "nested junction",
        make_junction(&folder.join("inner"), &target)
    );
    let error = copy_path(&folder, &sb.path("folder-copy")).unwrap_err();
    assert!(error.contains(MSG_COPY_REFUSED), "{error}");
    assert!(!sb.path("folder-copy/inner").exists());
    assert!(scan_copy_totals(&folder)
        .unwrap_err()
        .contains(MSG_COPY_REFUSED));
}

#[test]
fn symlink_copy_is_refused() {
    let sb = Sandbox::new("copy-symlink");
    let dir_target = sb.dir("dir-target");
    let file_target = sb.file("file-target.txt", b"x");
    let dir_link = sb.path("dir-link");
    let file_link = sb.path("file-link.txt");
    fixture!("dir symlink", make_dir_symlink(&dir_link, &dir_target));
    fixture!("file symlink", make_file_symlink(&file_link, &file_target));
    for (index, link) in [dir_link, file_link].into_iter().enumerate() {
        let destination = sb.path(&format!("dst{index}"));
        let error = copy_path(&link, &destination).unwrap_err();
        assert!(error.contains(MSG_COPY_REFUSED), "{error}");
        assert!(!destination.exists());
        assert!(scan_copy_totals(&link)
            .unwrap_err()
            .contains(MSG_COPY_REFUSED));
    }
}

#[test]
fn cloud_folder_is_copied_by_content_into_ordinary_folders() {
    let sb = Sandbox::new("copy-cloud-dir");
    let src = cloud_tree(&sb, "OneDrive", &[("a.txt", "aaa"), ("sub/b.txt", "bb")]);
    assert!(has_reparse_attribute(&src) && has_reparse_attribute(&src.join("sub")));

    assert_eq!(scan_copy_totals(&src).unwrap(), (2, 5));
    let dst = sb.path("dst");
    copy_path(&src, &dst).unwrap();

    assert!(
        is_plain_dir(&dst),
        "copy must be an ordinary folder, not a reparse clone"
    );
    assert!(is_plain_dir(&dst.join("sub")));
    assert_eq!(fs::read(dst.join("a.txt")).unwrap(), b"aaa");
    assert_eq!(fs::read(dst.join("sub/b.txt")).unwrap(), b"bb");
    assert!(has_reparse_attribute(&src), "source untouched");

    // The journaled (verify-manifest) copy path agrees.
    let journal = sb.dir("journal");
    let dst2 = sb.path("dst-journaled");
    copy_path_with_journal(&src, &dst2, Some(&journal)).unwrap();
    assert!(is_plain_dir(&dst2));
    assert_eq!(fs::read(dst2.join("sub/b.txt")).unwrap(), b"bb");
}

#[test]
fn cloud_and_data_file_copy_attempts_the_content_open_and_surfaces_its_error() {
    let sb = Sandbox::new("copy-tagged-file");
    for (name, tag) in [
        ("cloud.txt", TAG_CLOUD),
        ("cloud7.txt", TAG_CLOUD_7),
        ("dedup.bin", TAG_DEDUP),
        ("appexec.bin", TAG_APPEXECLINK),
    ] {
        let src = sb.path(name);
        fixture!("tagged file", make_tagged_file(&src, b"payload", tag));
        // No provider/filter: a content open must fail (that is what makes these fixtures useful).
        assert!(fs::File::open(&src).is_err(), "{name}: precondition");

        // Pre-scan only needs metadata: it must accept the item (it is not a link).
        assert_eq!(scan_copy_totals(&src).unwrap().0, 1, "{name}");

        let dst = sb.path(&format!("copy-of-{name}"));
        let error = copy_path(&src, &dst).unwrap_err();
        assert!(
            !error.contains(MSG_COPY_REFUSED),
            "{name}: must not be refused as a link, but surface the open error: {error}"
        );
        assert!(
            error.starts_with("Failed to copy stack item"),
            "{name}: {error}"
        );
        assert!(
            !exists_nofollow(&dst),
            "{name}: no partial destination may remain"
        );
        assert!(has_reparse_attribute(&src), "{name}: source untouched");
    }
}

#[test]
fn data_folder_copy_surfaces_errors_instead_of_the_link_refusal() {
    let sb = Sandbox::new("copy-data-dir");
    let src = sb.path("data-dir");
    fixture!("data dir", make_tagged_dir(&src, TAG_DEDUP));
    let error = copy_path(&src, &sb.path("dst")).unwrap_err();
    assert!(!error.contains(MSG_COPY_REFUSED), "{error}");
}

#[test]
fn pasting_a_cloud_folder_into_itself_is_rejected() {
    let sb = Sandbox::new("paste-self");
    let src = cloud_tree(&sb, "OneDrive", &[("sub/b.txt", "bb")]);
    let nested = src.join("sub").join("OneDrive");

    let error = ensure_paste_destination_allowed(&src, &nested).unwrap_err();
    assert!(
        error.contains("Cannot paste a folder into itself"),
        "{error}"
    );
    let error = copy_path(&src, &nested).unwrap_err();
    assert!(
        error.contains("Cannot paste a folder into itself"),
        "{error}"
    );
    assert!(!nested.exists());
}

#[test]
fn junction_is_still_not_a_real_directory_for_the_self_paste_guard() {
    let sb = Sandbox::new("paste-junction");
    let target = sb.dir("target");
    let link = sb.path("link");
    fixture!("junction", make_junction(&link, &target));
    assert!(ensure_paste_destination_allowed(&link, &link.join("x")).is_ok());
}

// ---------------------------------------------------------------- local drop (move + undo)

fn drop_items(
    parent: &Path,
    names: &[&str],
    destination: &str,
) -> Option<Result<(StackLocalDropResult, Vec<UndoItem>), String>> {
    let paths: Vec<PathBuf> = names.iter().map(|name| parent.join(name)).collect();
    Sources::snapshot(&paths).map(|sources| sources.commit(&parent.join(destination)))
}

#[test]
fn local_drop_moves_and_undoes_plain_items() {
    let sb = Sandbox::new("drop-plain");
    sb.file("p/f.txt", b"f");
    sb.file("p/d/inner.txt", b"i");
    sb.dir("p/Dest");
    let parent = sb.path("p");

    let (result, undo) = drop_items(&parent, &["f.txt", "d"], "Dest")
        .expect("snapshot")
        .unwrap();
    assert_eq!((result.moved, result.failures.len(), undo.len()), (2, 0, 2));
    assert!(parent.join("Dest/f.txt").is_file() && parent.join("Dest/d/inner.txt").is_file());
    assert!(!parent.join("f.txt").exists());

    let undone = undo_moves(undo);
    assert_eq!((undone.moved, undone.failures.len()), (2, 0));
    assert!(parent.join("f.txt").is_file() && parent.join("d/inner.txt").is_file());
}

#[test]
fn local_drop_still_refuses_junction_and_symlink_sources() {
    let sb = Sandbox::new("drop-links");
    let target = sb.dir("target");
    let parent = sb.dir("p");
    sb.dir("p/Dest");
    fixture!("junction", make_junction(&parent.join("J"), &target));
    assert!(
        Sources::snapshot(&[parent.join("J")]).is_none(),
        "junction source"
    );
    // A refused member refuses the whole snapshot.
    sb.file("p/ok.txt", b"x");
    assert!(Sources::snapshot(&[parent.join("ok.txt"), parent.join("J")]).is_none());

    let dir_link = parent.join("S");
    let file_link = parent.join("S.txt");
    fixture!("dir symlink", make_dir_symlink(&dir_link, &target));
    fixture!(
        "file symlink",
        make_file_symlink(&file_link, &parent.join("ok.txt"))
    );
    assert!(
        Sources::snapshot(&[dir_link]).is_none(),
        "dir symlink source"
    );
    assert!(
        Sources::snapshot(&[file_link]).is_none(),
        "file symlink source"
    );
}

#[test]
fn local_drop_still_refuses_a_junction_destination() {
    let sb = Sandbox::new("drop-junction-dest");
    let target = sb.dir("target");
    let parent = sb.dir("p");
    sb.file("p/f.txt", b"f");
    fixture!("junction", make_junction(&parent.join("J"), &target));

    let outcome = drop_items(&parent, &["f.txt"], "J").expect("plain source snapshots");
    assert!(outcome.is_err(), "junction destination must be refused");
    assert!(parent.join("f.txt").is_file());
    assert!(
        fs::read_dir(&target).unwrap().next().is_none(),
        "nothing leaked through the link"
    );
}

#[test]
fn local_drop_moves_and_undoes_data_reparse_files_and_folders() {
    for (name, tag) in [("dedup", TAG_DEDUP), ("appexec", TAG_APPEXECLINK)] {
        let sb = Sandbox::new(&format!("drop-data-{name}"));
        let parent = sb.dir("p");
        sb.dir("p/Dest");
        let file = parent.join("blob.bin");
        let dir = parent.join("DataDir");
        fixture!("data file", make_tagged_file(&file, b"d", tag));
        fixture!("data dir", make_tagged_dir(&dir, tag));

        let (result, undo) = drop_items(&parent, &["blob.bin", "DataDir"], "Dest")
            .unwrap_or_else(|| panic!("{name}: data reparse items must be accepted"))
            .unwrap();
        assert_eq!(
            (result.moved, result.failures.len()),
            (2, 0),
            "{name}: {:?}",
            result.failures
        );
        assert!(
            has_reparse_attribute(&parent.join("Dest/blob.bin")),
            "{name}"
        );
        assert!(
            has_reparse_attribute(&parent.join("Dest/DataDir")),
            "{name}"
        );
        assert!(!exists_nofollow(&file) && !exists_nofollow(&dir), "{name}");

        let undone = undo_moves(undo);
        assert_eq!(
            (undone.moved, undone.failures.len()),
            (2, 0),
            "{name}: {:?}",
            undone.failures
        );
        assert!(
            has_reparse_attribute(&file) && has_reparse_attribute(&dir),
            "{name}"
        );
    }
}

#[test]
fn local_drop_moves_cloud_folders_between_siblings_inside_one_sync_root() {
    let sb = Sandbox::new("drop-cloud-sibling");
    let root = sb.dir("OneDrive");
    sb.file("OneDrive/A/a.txt", b"aaa");
    sb.dir("OneDrive/Dest");
    set_reparse_tag(&root.join("A"), TAG_CLOUD).unwrap();
    set_reparse_tag(&root.join("Dest"), TAG_CLOUD).unwrap();
    set_reparse_tag(&root, TAG_CLOUD).unwrap();

    let (result, undo) = drop_items(&root, &["A"], "Dest")
        .expect("cloud parent and entries must be accepted")
        .unwrap();
    assert_eq!(
        (result.moved, result.failures.len()),
        (1, 0),
        "{:?}",
        result.failures
    );
    assert!(
        has_reparse_attribute(&root.join("Dest/A")),
        "renamed, not copied"
    );
    assert_eq!(fs::read(root.join("Dest/A/a.txt")).unwrap(), b"aaa");

    let undone = undo_moves(undo);
    assert_eq!(
        (undone.moved, undone.failures.len()),
        (1, 0),
        "{:?}",
        undone.failures
    );
    assert!(has_reparse_attribute(&root.join("A")));
    assert!(!exists_nofollow(&root.join("Dest/A")));
}

#[test]
fn local_drop_never_moves_a_sync_root_folder() {
    let sb = Sandbox::new("drop-sync-root");
    let parent = sb.dir("p");
    sb.dir("p/Dest");
    let docs = parent.join("OneDrive");
    sb.file("p/OneDrive/a.txt", b"aaa");
    set_reparse_tag(&docs, TAG_CLOUD).unwrap();

    let (result, undo) = drop_items(&parent, &["OneDrive"], "Dest")
        .expect("cloud entries are accepted by the snapshot; the commit refuses the sync root")
        .unwrap();
    assert_eq!((result.moved, result.failures.len(), undo.len()), (0, 1, 0));
    assert_eq!(result.failures[0].message, MSG_SYNC_FOLDER);
    assert!(has_reparse_attribute(&docs) && docs.join("a.txt").is_file());
    assert!(!exists_nofollow(&parent.join("Dest/OneDrive")));
}

#[test]
fn local_drop_accepts_a_cloud_folder_as_destination() {
    let sb = Sandbox::new("drop-into-cloud-dest");
    let parent = sb.dir("p");
    sb.file("p/f.txt", b"f");
    fixture!(
        "cloud dest",
        make_tagged_dir(&parent.join("CloudDest"), TAG_CLOUD)
    );

    let (result, undo) = drop_items(&parent, &["f.txt"], "CloudDest")
        .expect("snapshot")
        .unwrap_or_else(|e| panic!("cloud destination must be accepted: {e}"));
    assert_eq!(
        (result.moved, result.failures.len()),
        (1, 0),
        "{:?}",
        result.failures
    );
    assert!(parent.join("CloudDest/f.txt").is_file() && !parent.join("f.txt").exists());
    let undone = undo_moves(undo);
    assert_eq!(
        (undone.moved, undone.failures.len()),
        (1, 0),
        "{:?}",
        undone.failures
    );
    assert!(parent.join("f.txt").is_file());
}

#[test]
fn local_drop_does_not_reject_a_data_reparse_folder_destination_as_a_link() {
    // The OS may still refuse to create entries under a folder whose tag has no handler; what must
    // change is that the identity gate no longer calls it a "linked entry".
    let sb = Sandbox::new("drop-into-data-dest");
    let parent = sb.dir("p");
    sb.file("p/g.txt", b"g");
    fixture!(
        "data dest",
        make_tagged_dir(&parent.join("DataDest"), TAG_DEDUP)
    );

    let outcome = drop_items(&parent, &["g.txt"], "DataDest").expect("snapshot");
    match outcome {
        Err(message) => assert!(!message.contains("non-linked"), "{message}"),
        Ok((result, undo)) => {
            for failure in &result.failures {
                assert!(
                    !failure.message.contains("non-linked"),
                    "{}",
                    failure.message
                );
            }
            if result.moved == 1 {
                let undone = undo_moves(undo);
                assert_eq!(
                    (undone.moved, undone.failures.len()),
                    (1, 0),
                    "{:?}",
                    undone.failures
                );
                assert!(parent.join("g.txt").is_file());
            } else {
                eprintln!(
                    "NOTE: OS refused the rename into the data folder: {:?}",
                    result.failures
                );
            }
        }
    }
}

// ---------------------------------------------------------------- cut / paste moves

#[test]
fn cut_paste_renames_plain_items() {
    let sb = Sandbox::new("cut-plain");
    let file = sb.file("src/f.txt", b"f");
    let dir = sb.file("src/d/inner.txt", b"i");
    sb.dir("dst");
    move_path_with_fallback_journal(&file, &sb.path("dst/f.txt"), None).unwrap();
    move_path_with_fallback_journal(dir.parent().unwrap(), &sb.path("dst/d"), None).unwrap();
    assert!(sb.path("dst/f.txt").is_file() && sb.path("dst/d/inner.txt").is_file());
    assert!(!file.exists());
}

#[test]
fn cut_paste_moves_a_junction_itself_never_its_target() {
    let sb = Sandbox::new("cut-junction");
    let target = sb.dir("target");
    sb.file("target/keep.txt", b"k");
    sb.dir("dst");
    let link = sb.path("link");
    fixture!("junction", make_junction(&link, &target));

    move_path_with_fallback_journal(&link, &sb.path("dst/link"), None).unwrap();
    assert!(!exists_nofollow(&link));
    assert!(has_reparse_attribute(&sb.path("dst/link")));
    assert_eq!(
        fs::read(target.join("keep.txt")).unwrap(),
        b"k",
        "target untouched"
    );
}

#[test]
fn cut_paste_of_a_data_reparse_file_never_loses_it() {
    let sb = Sandbox::new("cut-data-file");
    let src = sb.path("blob.bin");
    fixture!("data file", make_tagged_file(&src, b"data", TAG_DEDUP));
    sb.dir("dst");
    let dst = sb.path("dst/blob.bin");

    match move_path_with_fallback_journal(&src, &dst, None) {
        Ok(()) => {
            assert!(
                has_reparse_attribute(&dst),
                "renamed item keeps its reparse data"
            );
            assert!(!exists_nofollow(&src));
        }
        Err(_) => {
            assert!(
                has_reparse_attribute(&src),
                "failed move must leave the source intact"
            );
            assert!(!exists_nofollow(&dst));
        }
    }
}

#[test]
fn cut_paste_refuses_to_move_a_sync_root_folder() {
    let sb = Sandbox::new("cut-sync-root");
    let docs = cloud_tree(&sb, "OneDrive", &[("a.txt", "aaa")]);
    sb.dir("elsewhere");
    let dst = sb.path("elsewhere/OneDrive");

    let error = move_path_with_fallback_journal(&docs, &dst, None).unwrap_err();
    assert!(error.contains(MSG_SYNC_FOLDER), "{error}");
    assert!(
        has_reparse_attribute(&docs) && docs.join("a.txt").is_file(),
        "source untouched"
    );
    assert!(!exists_nofollow(&dst));

    // Same with the recovery journal enabled.
    let journal = sb.dir("journal");
    let error = move_path_with_fallback_journal(&docs, &dst, Some(&journal)).unwrap_err();
    assert!(error.contains(MSG_SYNC_FOLDER), "{error}");
    assert!(has_reparse_attribute(&docs) && !exists_nofollow(&dst));
}

#[test]
fn cut_paste_out_of_a_sync_root_copies_then_deletes_instead_of_renaming() {
    let sb = Sandbox::new("cut-out-of-root");
    let root = sb.dir("OneDrive");
    sb.file("OneDrive/Sub/inner.txt", b"payload");
    set_reparse_tag(&root.join("Sub"), TAG_CLOUD).unwrap();
    set_reparse_tag(&root, TAG_CLOUD).unwrap();
    sb.dir("out");
    let dst = sb.path("out/Sub");

    move_path_with_fallback_journal(&root.join("Sub"), &dst, None).unwrap();

    // Not a rename: the destination is an ordinary folder, never a stranded cloud placeholder.
    assert!(is_plain_dir(&dst), "destination must be an ordinary folder");
    assert_eq!(fs::read(dst.join("inner.txt")).unwrap(), b"payload");
    assert!(
        !exists_nofollow(&root.join("Sub")),
        "source removed only after the verified copy"
    );
}

#[test]
fn cut_paste_between_folders_of_one_sync_root_renames() {
    let sb = Sandbox::new("cut-within-root");
    let root = sb.dir("OneDrive");
    sb.file("OneDrive/A/a.txt", b"aaa");
    sb.dir("OneDrive/B");
    set_reparse_tag(&root.join("A"), TAG_CLOUD).unwrap();
    set_reparse_tag(&root.join("B"), TAG_CLOUD).unwrap();
    set_reparse_tag(&root, TAG_CLOUD).unwrap();

    move_path_with_fallback_journal(&root.join("A"), &root.join("B/A"), None).unwrap();
    assert!(
        has_reparse_attribute(&root.join("B/A")),
        "same sync root: plain rename keeps the placeholder"
    );
    assert_eq!(fs::read(root.join("B/A/a.txt")).unwrap(), b"aaa");
    assert!(!exists_nofollow(&root.join("A")));
}

#[test]
fn cut_paste_of_an_unreadable_cloud_file_out_of_its_root_never_loses_data() {
    let sb = Sandbox::new("cut-cloud-file-out");
    let root = sb.dir("OneDrive");
    let file = root.join("c.txt");
    fs::write(&file, b"cloud-bytes").unwrap();
    fixture!("cloud file", set_reparse_tag(&file, TAG_CLOUD));
    set_reparse_tag(&root, TAG_CLOUD).unwrap();
    sb.dir("out");
    let dst = sb.path("out/c.txt");

    assert!(move_path_with_fallback_journal(&file, &dst, None).is_err());
    assert!(
        has_reparse_attribute(&file),
        "dehydrated stub must stay in the sync root"
    );
    assert!(!exists_nofollow(&dst), "no stranded or partial destination");
}

// ---------------------------------------------------------------- delete staging (still refuses)

fn staging_root(sb: &Sandbox) -> PathBuf {
    sb.path("recovery/stack-deleted")
}

fn assert_delete_refused(sb: &Sandbox, item: &Path, what: &str) {
    let staging = staging_root(sb);
    let (result, undo) = stage_deleted_items(&[item.to_path_buf()], &staging).unwrap();
    assert_eq!(result.deleted, 0, "{what}");
    assert!(undo.is_empty(), "{what}");
    assert_eq!(result.failures.len(), 1, "{what}");
    assert!(
        result.failures[0].message.contains(MSG_DELETE_REFUSED),
        "{what}: {}",
        result.failures[0].message
    );
    assert!(
        has_reparse_attribute(item),
        "{what}: item must be untouched"
    );
    assert!(
        paths_named(&staging, "payload").is_empty(),
        "{what}: nothing may be staged"
    );
    assert!(paths_named(&staging, "manifest.json").is_empty(), "{what}");
}

#[test]
fn delete_staging_still_stages_plain_items() {
    let sb = Sandbox::new("delete-plain");
    let file = sb.file("p/f.txt", b"f");
    let (result, undo) =
        stage_deleted_items(std::slice::from_ref(&file), &staging_root(&sb)).unwrap();
    assert_eq!(
        (result.deleted, result.failures.len(), undo.len()),
        (1, 0, 1)
    );
    assert!(!file.exists());
    assert_eq!(paths_named(&staging_root(&sb), "f.txt").len(), 1);
    let undone = undo_moves(undo);
    assert_eq!(undone.moved, 1);
    assert!(file.is_file());
}

#[test]
fn delete_staging_refuses_junction_and_symlink_items() {
    let sb = Sandbox::new("delete-links");
    let target = sb.dir("target");
    let junction = sb.path("p/J");
    fs::create_dir_all(sb.path("p")).unwrap();
    fixture!("junction", make_junction(&junction, &target));
    assert_delete_refused(&sb, &junction, "junction");

    let dir_link = sb.path("p/S");
    let file_link = sb.path("p/S.txt");
    fixture!("dir symlink", make_dir_symlink(&dir_link, &target));
    fixture!(
        "file symlink",
        make_file_symlink(&file_link, &sb.file("f.txt", b"x"))
    );
    assert_delete_refused(&sb, &dir_link, "dir symlink");
    assert_delete_refused(&sb, &file_link, "file symlink");
}

#[test]
fn delete_staging_refuses_cloud_items_because_staging_leaves_the_sync_root() {
    let sb = Sandbox::new("delete-cloud");
    let dir = cloud_tree(&sb, "p/OneDrive", &[("a.txt", "aaa"), ("sub/b.txt", "bb")]);
    assert_delete_refused(&sb, &dir, "cloud folder");
    assert!(dir.join("a.txt").is_file() && dir.join("sub/b.txt").is_file());

    let file = sb.path("p/cloud.txt");
    fixture!("cloud file", make_tagged_file(&file, b"c", TAG_CLOUD));
    assert_delete_refused(&sb, &file, "cloud file");
}

#[test]
fn delete_staging_refuses_other_data_reparse_items() {
    let sb = Sandbox::new("delete-data");
    let file = sb.path("p/blob.bin");
    let dir = sb.path("p/data-dir");
    fixture!("data file", make_tagged_file(&file, b"d", TAG_DEDUP));
    fixture!("data dir", make_tagged_dir(&dir, TAG_APPEXECLINK));
    assert_delete_refused(&sb, &file, "data file");
    assert_delete_refused(&sb, &dir, "data dir");
}

#[test]
fn delete_batch_stages_plain_items_but_leaves_the_cloud_item_untouched() {
    let sb = Sandbox::new("delete-mixed");
    let plain = sb.file("p/plain.txt", b"plain");
    let cloud = cloud_tree(&sb, "p/OneDrive", &[("a.txt", "aaa")]);

    let (result, undo) =
        stage_deleted_items(&[plain.clone(), cloud.clone()], &staging_root(&sb)).unwrap();
    assert_eq!(
        (result.deleted, result.failures.len(), undo.len()),
        (1, 1, 1)
    );
    assert_eq!(result.failures[0].path, cloud.to_string_lossy());
    assert!(result.failures[0].message.contains(MSG_DELETE_REFUSED));
    assert!(!plain.exists());
    assert!(has_reparse_attribute(&cloud) && cloud.join("a.txt").is_file());
    assert!(
        paths_named(&staging_root(&sb), "OneDrive").is_empty(),
        "cloud item never staged"
    );

    let undone = undo_moves(undo);
    assert_eq!((undone.moved, undone.failures.len()), (1, 0));
    assert_eq!(fs::read(&plain).unwrap(), b"plain");
}
