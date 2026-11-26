//! WIN-34 unit + probe tests for the NEW reparse-tag API (compile-RED until it exists).
//!
//! Wiring (in `stack_popup.rs`, next to the other test modules):
//! ```ignore
//! #[cfg(all(test, windows))]
//! #[path = "stack_popup/reparse_unit_tests.rs"]
//! mod reparse_unit_tests;
//! ```
//!
//! Required seams (this file is a child of `stack_popup`; `reparse_test_support` must be wired too):
//!
//! stack_popup.rs: `mod reparse;` (cfg(windows) is fine; tests are windows-only)
//!
//! stack_popup/reparse.rs
//! ```ignore
//! #[derive(Clone, Copy, Debug, PartialEq, Eq)]
//! pub(super) enum ReparseKind { None, NameSurrogate, Cloud, Data }
//! /// Pure. No REPARSE_POINT (0x400) attribute -> None (tag ignored); tag & 0x2000_0000 ->
//! /// NameSurrogate (checked first); (tag & 0xFFFF_0FFF) == 0x9000_001A -> Cloud; else Data.
//! pub(super) fn classify_reparse(attributes: u32, tag: u32) -> ReparseKind;
//! /// GetFileInformationByHandleEx(FileAttributeTagInfo) on a handle opened WITHOUT following links.
//! pub(super) fn reparse_kind_of_handle(file: &std::fs::File) -> io::Result<ReparseKind>;
//! /// Opens attribute-only with FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS; never
//! /// opens file content (so it never hydrates). Missing path -> Err(NotFound).
//! pub(super) fn reparse_kind_of_path(path: &Path) -> io::Result<ReparseKind>;
//! /// Topmost Cloud ancestor-or-self over the WHOLE chain (plain gaps allowed); None when nothing on
//! /// the chain is Cloud. Any classifier error anywhere on the chain aborts (fail closed).
//! pub(super) fn enclosing_sync_root(
//!     path: &Path,
//!     kind_of: impl Fn(&Path) -> io::Result<ReparseKind>,
//! ) -> io::Result<Option<PathBuf>>;
//! ```
//!
//! stack_popup/file_ops.rs
//! ```ignore
//! /// Move routing. `destination_parent` is `target.parent()`. Rules:
//! ///  * source sync root None            -> Rename (nothing can be stranded)
//! ///  * source sync root == source itself -> Err(contains "Moving a OneDrive sync folder is not supported")
//! ///  * source root Some == destination-parent root Some -> Rename
//! ///  * source root Some != destination-parent root (None or another root) -> CopyDelete
//! ///  * any classifier error (source chain or destination parent) -> Err (fail closed)
//! pub(crate) fn plan_move_method(
//!     source: &Path,
//!     destination_parent: &Path,
//!     kind_of: impl Fn(&Path) -> io::Result<ReparseKind>,
//! ) -> Result<MoveMethod, String>;
//! ```
//! `move_path_with_fallback_journal_progress` calls it with `reparse_kind_of_path` before renaming.
use super::file_ops::{plan_move_method, MoveMethod};
use super::reparse::{
    classify_reparse, enclosing_sync_root, reparse_kind_of_handle, reparse_kind_of_path,
    ReparseKind,
};
use super::reparse_test_support::*;
use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use ReparseKind::{Cloud, Data, NameSurrogate};
const NONE: ReparseKind = ReparseKind::None;

macro_rules! fixture {
    ($what:expr, $result:expr) => {
        if fixture_or_skip($what, $result).is_none() {
            return;
        }
    };
}

// ---------------------------------------------------------------- classify_reparse (pure)

#[test]
fn no_reparse_attribute_is_none_whatever_the_tag() {
    for tag in [0, TAG_SYMLINK, TAG_CLOUD, TAG_DEDUP, 0xFFFF_FFFF] {
        assert_eq!(classify_reparse(0, tag), NONE, "tag {tag:#010X}");
        assert_eq!(classify_reparse(0x20 | 0x10, tag), NONE, "tag {tag:#010X}");
    }
}

#[test]
fn name_surrogate_tags_are_links() {
    for tag in [TAG_SYMLINK, TAG_MOUNT_POINT, 0x2000_0001, 0xA000_0FFF] {
        assert_eq!(
            classify_reparse(ATTR_REPARSE_POINT, tag),
            NameSurrogate,
            "{tag:#010X}"
        );
        assert_eq!(
            classify_reparse(ATTR_REPARSE_POINT | 0x10, tag),
            NameSurrogate,
            "{tag:#010X}"
        );
    }
}

#[test]
fn all_sixteen_cloud_variants_are_cloud() {
    for variant in 0u32..16 {
        let tag = 0x9000_001A | (variant << 12);
        assert_eq!(
            classify_reparse(ATTR_REPARSE_POINT, tag),
            Cloud,
            "{tag:#010X}"
        );
    }
    assert_eq!(
        classify_reparse(ATTR_REPARSE_POINT | 0x10, TAG_CLOUD),
        Cloud
    );
    assert_eq!(classify_reparse(ATTR_REPARSE_POINT, TAG_CLOUD_7), Cloud);
}

#[test]
fn near_miss_cloud_tags_and_other_microsoft_tags_are_data() {
    for tag in [
        TAG_DEDUP,
        TAG_APPEXECLINK,
        TAG_WOF,
        TAG_WCI,
        0x9000_001B, // wrong low nibble
        0x9000_0019,
        0x9001_001A, // reserved bits 16..27 differ
        0x9100_001A,
        0x8000_001A, // not the 0x9 family
        0x0000_001A,
        0,
    ] {
        assert_eq!(
            classify_reparse(ATTR_REPARSE_POINT, tag),
            Data,
            "{tag:#010X}"
        );
    }
}

#[test]
fn name_surrogate_bit_outranks_the_cloud_pattern() {
    assert_eq!(
        classify_reparse(ATTR_REPARSE_POINT, 0xB000_001A),
        NameSurrogate
    );
}

// ---------------------------------------------------------------- real handle / path probes

fn attribute_only_handle(path: &Path) -> io::Result<fs::File> {
    const FILE_READ_ATTRIBUTES: u32 = 0x80;
    const SHARE_ALL: u32 = 7;
    const FLAGS: u32 = 0x0200_0000 | 0x0020_0000; // BACKUP_SEMANTICS | OPEN_REPARSE_POINT
    OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .share_mode(SHARE_ALL)
        .custom_flags(FLAGS)
        .open(path)
}

fn assert_probe(path: &Path, expected: ReparseKind, what: &str) {
    assert_eq!(
        reparse_kind_of_path(path).unwrap(),
        expected,
        "path probe: {what}"
    );
    let handle = attribute_only_handle(path).unwrap_or_else(|e| panic!("{what}: {e}"));
    assert_eq!(
        reparse_kind_of_handle(&handle).unwrap(),
        expected,
        "handle probe: {what}"
    );
}

#[test]
fn probes_report_none_for_plain_file_and_directory() {
    let sb = Sandbox::new("probe-plain");
    assert_probe(&sb.file("f.txt", b"x"), NONE, "plain file");
    assert_probe(&sb.dir("d"), NONE, "plain directory");
    assert_probe(&sb.root, NONE, "sandbox root");
}

#[test]
fn probes_report_name_surrogate_for_junctions_and_symlinks_without_following_them() {
    let sb = Sandbox::new("probe-links");
    let target = sb.dir("target");
    let junction = sb.path("junction");
    fixture!("junction", make_junction(&junction, &target));
    assert_probe(&junction, NameSurrogate, "junction");

    // Dangling junction: the link itself is classified, the missing target is irrelevant.
    let dangling_target = sb.dir("gone");
    let dangling = sb.path("dangling");
    fixture!(
        "dangling junction",
        make_junction(&dangling, &dangling_target)
    );
    fs::remove_dir(&dangling_target).unwrap();
    assert_probe(&dangling, NameSurrogate, "dangling junction");

    let file_target = sb.file("t.txt", b"x");
    let dir_link = sb.path("dir-link");
    let file_link = sb.path("file-link.txt");
    fixture!("dir symlink", make_dir_symlink(&dir_link, &target));
    fixture!("file symlink", make_file_symlink(&file_link, &file_target));
    assert_probe(&dir_link, NameSurrogate, "dir symlink");
    assert_probe(&file_link, NameSurrogate, "file symlink");
}

#[test]
fn probes_report_cloud_without_opening_file_content() {
    let sb = Sandbox::new("probe-cloud");
    let file = sb.path("cloud.txt");
    fixture!("cloud file", make_tagged_file(&file, b"hello", TAG_CLOUD));
    // Proves the path probe cannot be reading content: a content open fails on this fixture.
    assert!(
        fs::File::open(&file).is_err(),
        "precondition: content open fails"
    );
    assert_probe(&file, Cloud, "cloud file");

    let variant = sb.path("cloud7.txt");
    fixture!(
        "cloud variant file",
        make_tagged_file(&variant, b"hello", TAG_CLOUD_7)
    );
    assert_probe(&variant, Cloud, "cloud variant 0x9000701A");

    let dir = sb.path("cloud-dir");
    fixture!("cloud dir", make_tagged_dir(&dir, TAG_CLOUD));
    assert_probe(&dir, Cloud, "cloud directory");
}

#[test]
fn probes_report_data_for_other_microsoft_reparse_tags() {
    let sb = Sandbox::new("probe-data");
    // Dedup and AppExecLink are mandatory (verified creatable with an empty payload). WOF and WCI
    // reject an empty payload (ERROR_INVALID_PARAMETER), so they are probed only where creatable;
    // their classification is covered by the pure table above.
    for (name, tag) in [("dedup.bin", TAG_DEDUP), ("appexec.bin", TAG_APPEXECLINK)] {
        let file = sb.path(name);
        fixture!("data file", make_tagged_file(&file, b"d", tag));
        assert_probe(&file, Data, name);
    }
    for (name, tag) in [("wof.bin", TAG_WOF), ("wci.bin", TAG_WCI)] {
        let file = sb.path(name);
        if fixture_or_skip("optional data file", make_tagged_file(&file, b"d", tag)).is_some() {
            assert_probe(&file, Data, name);
        }
    }
    let dir = sb.path("data-dir");
    fixture!("data dir", make_tagged_dir(&dir, TAG_DEDUP));
    assert_probe(&dir, Data, "data directory");
}

#[test]
fn path_probe_reports_not_found_for_missing_paths() {
    let sb = Sandbox::new("probe-missing");
    let error = reparse_kind_of_path(&sb.path("missing")).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::NotFound);
}

// ---------------------------------------------------------------- enclosing_sync_root (fake classifier)

type Table = HashMap<PathBuf, io::Result<ReparseKind>>;

fn classifier(
    entries: &[(&str, ReparseKind)],
    failing: &[&str],
) -> impl Fn(&Path) -> io::Result<ReparseKind> {
    let mut table: Table = entries
        .iter()
        .map(|(path, kind)| (PathBuf::from(path), Ok(*kind)))
        .collect();
    for path in failing {
        table.insert(PathBuf::from(path), Err(io::Error::from_raw_os_error(5)));
    }
    move |path: &Path| match table.get(path) {
        Some(Ok(kind)) => Ok(*kind),
        Some(Err(error)) => Err(io::Error::from_raw_os_error(error.raw_os_error().unwrap())),
        None => Ok(NONE),
    }
}

fn root(
    path: &str,
    kind_of: impl Fn(&Path) -> io::Result<ReparseKind>,
) -> io::Result<Option<PathBuf>> {
    enclosing_sync_root(Path::new(path), kind_of)
}

#[test]
fn sync_root_is_none_when_nothing_in_the_chain_is_cloud() {
    assert_eq!(root(r"C:\data\a\b", classifier(&[], &[])).unwrap(), None);
    let junction = classifier(&[(r"C:\data\a\b", NameSurrogate), (r"C:\data", Data)], &[]);
    assert_eq!(
        root(r"C:\data\a\b", junction).unwrap(),
        None,
        "links and data items are not roots"
    );
}

#[test]
fn sync_root_of_a_lone_cloud_item_is_itself() {
    let kinds = classifier(&[(r"C:\p\OneDrive", Cloud)], &[]);
    assert_eq!(
        root(r"C:\p\OneDrive", kinds).unwrap(),
        Some(PathBuf::from(r"C:\p\OneDrive"))
    );
}

#[test]
fn sync_root_is_the_topmost_cloud_ancestor() {
    let kinds = classifier(
        &[
            (r"C:\sync", Cloud),
            (r"C:\sync\a", Cloud),
            (r"C:\sync\a\b", Cloud),
            (r"C:\sync\a\b\file.txt", Cloud),
        ],
        &[],
    );
    for path in [r"C:\sync\a\b\file.txt", r"C:\sync\a\b", r"C:\sync"] {
        assert_eq!(
            root(path, &kinds).unwrap(),
            Some(PathBuf::from(r"C:\sync")),
            "{path}"
        );
    }
}

#[test]
fn plain_folders_and_other_reparse_entries_between_cloud_ancestors_do_not_end_the_chain() {
    // A plain folder inside a sync root may hold cloud children: the root is still the topmost.
    let plain_gap = classifier(
        &[
            (r"C:\outer", Cloud),
            (r"C:\outer\gap\inner", Cloud),
            (r"C:\outer\gap\inner\leaf", Cloud),
        ],
        &[],
    );
    for path in [
        r"C:\outer\gap\inner\leaf",
        r"C:\outer\gap\inner",
        r"C:\outer\gap",
        r"C:\outer\gap\plain.txt",
    ] {
        assert_eq!(
            root(path, &plain_gap).unwrap(),
            Some(PathBuf::from(r"C:\outer")),
            "{path}"
        );
    }

    let data_gap = classifier(
        &[(r"C:\s", Cloud), (r"C:\s\d", Data), (r"C:\s\d\leaf", Cloud)],
        &[],
    );
    assert_eq!(
        root(r"C:\s\d\leaf", &data_gap).unwrap(),
        Some(PathBuf::from(r"C:\s"))
    );
    let link_gap = classifier(
        &[
            (r"C:\s", Cloud),
            (r"C:\s\j", NameSurrogate),
            (r"C:\s\j\leaf", Cloud),
        ],
        &[],
    );
    assert_eq!(
        root(r"C:\s\j\leaf", &link_gap).unwrap(),
        Some(PathBuf::from(r"C:\s"))
    );
}

#[test]
fn a_plain_item_below_a_root_is_enclosed_by_it() {
    let kinds = classifier(&[(r"C:\sync", Cloud)], &[]);
    assert_eq!(
        root(r"C:\sync\new folder\new.txt", &kinds).unwrap(),
        Some(PathBuf::from(r"C:\sync"))
    );
    assert_eq!(root(r"C:\elsewhere\x", &kinds).unwrap(), None);
}

#[test]
fn sync_root_classifier_errors_fail_closed_anywhere_on_the_chain() {
    let leaf_error = classifier(&[], &[r"C:\sync\leaf"]);
    assert_eq!(
        root(r"C:\sync\leaf", leaf_error)
            .unwrap_err()
            .raw_os_error(),
        Some(5)
    );

    let ancestor_error = classifier(
        &[(r"C:\sync\leaf", Cloud), (r"C:\sync\mid", Cloud)],
        &[r"C:\sync"],
    );
    assert_eq!(
        root(r"C:\sync\mid", ancestor_error)
            .unwrap_err()
            .raw_os_error(),
        Some(5)
    );

    // Even an error ABOVE a plain gap must not be read as "not cloud": the walk covers the chain.
    let above_gap = classifier(&[(r"C:\top\inner", Cloud)], &[r"C:\top"]);
    assert_eq!(
        root(r"C:\top\gap\inner", above_gap)
            .unwrap_err()
            .raw_os_error(),
        Some(5)
    );
}

// ---------------------------------------------------------------- plan_move_method decision table

fn method_name(method: &MoveMethod) -> &'static str {
    match method {
        MoveMethod::Rename => "Rename",
        MoveMethod::CopyDelete => "CopyDelete",
    }
}

fn plan(
    source: &str,
    destination_parent: &str,
    kind_of: impl Fn(&Path) -> io::Result<ReparseKind>,
) -> Result<&'static str, String> {
    plan_move_method(Path::new(source), Path::new(destination_parent), kind_of)
        .map(|method| method_name(&method))
}

#[test]
fn move_between_non_cloud_locations_renames() {
    assert_eq!(
        plan(r"C:\a\f.txt", r"C:\b", classifier(&[], &[])).unwrap(),
        "Rename"
    );
    let links = classifier(&[(r"C:\a\J", NameSurrogate), (r"C:\a\blob", Data)], &[]);
    assert_eq!(
        plan(r"C:\a\J", r"C:\b", &links).unwrap(),
        "Rename",
        "junctions move as links, as today"
    );
    assert_eq!(plan(r"C:\a\blob", r"C:\b", &links).unwrap(), "Rename");
}

#[test]
fn move_inside_one_sync_root_renames() {
    let kinds = classifier(
        &[
            (r"C:\OneDrive", Cloud),
            (r"C:\OneDrive\A", Cloud),
            (r"C:\OneDrive\A\f.txt", Cloud),
            (r"C:\OneDrive\B", Cloud),
        ],
        &[],
    );
    assert_eq!(
        plan(r"C:\OneDrive\A\f.txt", r"C:\OneDrive\B", &kinds).unwrap(),
        "Rename"
    );
    assert_eq!(
        plan(r"C:\OneDrive\A", r"C:\OneDrive\B", &kinds).unwrap(),
        "Rename"
    );
}

#[test]
fn move_out_of_a_sync_root_uses_copy_verify_delete() {
    let kinds = classifier(
        &[
            (r"C:\OneDrive", Cloud),
            (r"C:\OneDrive\A", Cloud),
            (r"C:\OneDrive\A\f.txt", Cloud),
        ],
        &[],
    );
    assert_eq!(
        plan(r"C:\OneDrive\A\f.txt", r"C:\Elsewhere", &kinds).unwrap(),
        "CopyDelete"
    );
    assert_eq!(
        plan(r"C:\OneDrive\A", r"C:\Elsewhere", &kinds).unwrap(),
        "CopyDelete"
    );
}

#[test]
fn move_between_two_sync_roots_uses_copy_verify_delete() {
    let kinds = classifier(
        &[
            (r"C:\OneDrive", Cloud),
            (r"C:\OneDrive\f.txt", Cloud),
            (r"C:\Work OneDrive", Cloud),
            (r"C:\Work OneDrive\Docs", Cloud),
        ],
        &[],
    );
    assert_eq!(
        plan(r"C:\OneDrive\f.txt", r"C:\Work OneDrive\Docs", &kinds).unwrap(),
        "CopyDelete"
    );
}

#[test]
fn move_into_a_sync_root_from_outside_is_never_an_error() {
    // Nothing can be stranded when a plain item enters a sync root, so a rename is expected;
    // a conservative copy-verify-delete would also be safe. Only refusal is wrong here.
    let kinds = classifier(
        &[(r"C:\OneDrive", Cloud), (r"C:\OneDrive\Docs", Cloud)],
        &[],
    );
    let method = plan(r"C:\a\f.txt", r"C:\OneDrive\Docs", &kinds).unwrap();
    assert!(method == "Rename" || method == "CopyDelete", "{method}");
}

#[test]
fn a_sync_root_folder_itself_is_never_moved() {
    let kinds = classifier(&[(r"C:\p\OneDrive", Cloud)], &[]);
    for destination in [r"C:\elsewhere", r"C:\p"] {
        let error = plan(r"C:\p\OneDrive", destination, &kinds).unwrap_err();
        assert!(
            error.contains("Moving a OneDrive sync folder is not supported"),
            "{error}"
        );
    }
}

#[test]
fn unknown_classification_fails_closed_without_renaming() {
    let source_error = classifier(&[], &[r"C:\OneDrive\A\f.txt"]);
    assert!(plan(r"C:\OneDrive\A\f.txt", r"C:\b", source_error).is_err());

    let chain_error = classifier(&[(r"C:\OneDrive\A\f.txt", Cloud)], &[r"C:\OneDrive\A"]);
    assert!(plan(r"C:\OneDrive\A\f.txt", r"C:\b", chain_error).is_err());

    let destination_error = classifier(
        &[(r"C:\OneDrive\f.txt", Cloud), (r"C:\OneDrive", Cloud)],
        &[r"C:\dest"],
    );
    assert!(plan(r"C:\OneDrive\f.txt", r"C:\dest", destination_error).is_err());
}

// ---------------------------------------------------------------- plan_move_method on real fixtures
// A plain regular file holds no placeholder and may leave a root by rename; a plain DIRECTORY may
// hold cloud children (or gain them), so leaving a root is copy-verify-delete.

fn real_plan(source: &Path, destination_parent: &Path) -> Result<&'static str, String> {
    plan_move_method(source, destination_parent, reparse_kind_of_path)
        .map(|method| method_name(&method))
}

/// `OneDrive` (Cloud, topmost root) holding a plain file, a plain folder with a Cloud file below
/// it, a Cloud folder, and a Cloud folder `B`; `out` is an ordinary sibling folder.
fn root_with_mixed_children(sb: &Sandbox) -> Option<PathBuf> {
    let root = sb.dir("OneDrive");
    sb.file("OneDrive/plain.txt", b"plain");
    sb.file("OneDrive/Plain/inner.txt", b"inner");
    sb.file("OneDrive/PlainWithCloud/c.txt", b"cloud-bytes");
    sb.dir("OneDrive/CloudDir");
    sb.dir("OneDrive/B");
    sb.dir("out");
    fixture_or_skip(
        "cloud file",
        set_reparse_tag(&root.join("PlainWithCloud/c.txt"), TAG_CLOUD),
    )?;
    fixture_or_skip(
        "cloud dir",
        set_reparse_tag(&root.join("CloudDir"), TAG_CLOUD),
    )?;
    fixture_or_skip("cloud dir", set_reparse_tag(&root.join("B"), TAG_CLOUD))?;
    fixture_or_skip("cloud root", set_reparse_tag(&root, TAG_CLOUD))?;
    Some(root)
}

#[test]
fn a_plain_regular_file_leaving_a_sync_root_is_renamed() {
    let sb = Sandbox::new("plan-plain-file");
    let Some(root) = root_with_mixed_children(&sb) else {
        return;
    };
    assert_eq!(
        real_plan(&root.join("plain.txt"), &sb.path("out")).unwrap(),
        "Rename"
    );
}

#[test]
fn a_plain_directory_leaving_a_sync_root_is_copied_verified_and_deleted() {
    let sb = Sandbox::new("plan-plain-dir");
    let Some(root) = root_with_mixed_children(&sb) else {
        return;
    };
    for dir in ["Plain", "PlainWithCloud"] {
        assert_eq!(
            real_plan(&root.join(dir), &sb.path("out")).unwrap(),
            "CopyDelete",
            "{dir}"
        );
    }
}

#[test]
fn cloud_and_data_items_leaving_a_sync_root_are_copied_verified_and_deleted() {
    let sb = Sandbox::new("plan-cloud-data");
    let Some(root) = root_with_mixed_children(&sb) else {
        return;
    };
    assert_eq!(
        real_plan(&root.join("CloudDir"), &sb.path("out")).unwrap(),
        "CopyDelete"
    );
    assert_eq!(
        real_plan(&root.join("PlainWithCloud/c.txt"), &sb.path("out")).unwrap(),
        "CopyDelete"
    );
    // A Data reparse file under the root is not a plain file either.
    fixture!(
        "data file",
        make_tagged_file(&root.join("blob.bin"), b"d", TAG_DEDUP)
    );
    assert_eq!(
        real_plan(&root.join("blob.bin"), &sb.path("out")).unwrap(),
        "CopyDelete"
    );
}

#[test]
fn a_cloud_file_under_a_plain_folder_stays_in_its_root_by_rename() {
    let sb = Sandbox::new("plan-gap-same-root");
    let Some(root) = root_with_mixed_children(&sb) else {
        return;
    };
    let cloud_file = root.join("PlainWithCloud/c.txt");
    // Same root, destination inside a Cloud folder and inside a plain folder of that root.
    assert_eq!(real_plan(&cloud_file, &root.join("B")).unwrap(), "Rename");
    assert_eq!(
        real_plan(&cloud_file, &root.join("Plain")).unwrap(),
        "Rename"
    );
    assert_eq!(
        real_plan(&root.join("CloudDir"), &root.join("Plain")).unwrap(),
        "Rename"
    );
}

#[test]
fn the_topmost_sync_root_is_refused_wherever_it_would_go() {
    let sb = Sandbox::new("plan-topmost");
    let Some(root) = root_with_mixed_children(&sb) else {
        return;
    };
    for destination in [sb.path("out"), root.join("B"), sb.root.clone()] {
        let error = real_plan(&root, &destination).unwrap_err();
        assert!(
            error.contains("Moving a OneDrive sync folder is not supported"),
            "{error}"
        );
    }
}

#[test]
fn an_unreadable_source_or_destination_never_plans_a_rename() {
    let sb = Sandbox::new("plan-missing");
    let Some(root) = root_with_mixed_children(&sb) else {
        return;
    };
    assert!(real_plan(&root.join("does-not-exist"), &sb.path("out")).is_err());
    assert!(real_plan(&root.join("CloudDir"), &sb.path("no-such-destination")).is_err());
}
