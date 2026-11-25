//! Tier 3 item 3 hardening tests, round 3: does a live window match the row that named it, and which window counts as the
//! previous one (live foreground, or a recent external one when the shell's own bar took the foreground).
//!
//! Wired in `main.rs`:
//!   `#[cfg(test)] #[path = "window_snap_tier3c_tests.rs"] mod window_snap_tier3c_tests;`

use crate::window_snap::{pick_previous_window, window_matches_row, RECENT_FOREGROUND_MS};

const EXE: &str = "C:\\Apps\\Editor\\editor.exe";

// ---- window_matches_row -----------------------------------------------------------------------

#[test]
fn an_identical_window_matches() {
    assert!(window_matches_row(
        "Notes - Editor",
        Some(EXE),
        "Notes - Editor",
        false,
        EXE
    ));
}

#[test]
fn titles_compare_ignoring_case_and_outer_whitespace_only() {
    assert!(window_matches_row(
        "  notes - editor ",
        None,
        "NOTES - EDITOR",
        false,
        EXE
    ));
    assert!(!window_matches_row(
        "Notes - Editor",
        None,
        "Notes -  Editor",
        false,
        EXE
    ));
    assert!(!window_matches_row(
        "Notes - Editor",
        None,
        "Notes - Editor (modified)",
        false,
        EXE
    ));
}

#[test]
fn a_different_title_is_not_the_row_even_for_the_same_program() {
    assert!(!window_matches_row(
        "Bank statement - Browser",
        Some(EXE),
        "Cat videos - Browser",
        false,
        EXE
    ));
}

#[test]
fn a_title_cut_at_the_read_limit_matches_by_prefix_only() {
    let long = format!("{} tail", "x".repeat(1100));
    let cut = "x".repeat(1023);
    assert!(window_matches_row(&long, None, &cut, true, EXE));
    assert!(
        !window_matches_row(&long, None, &cut, false, EXE),
        "an untruncated live title must equal the row's"
    );
    assert!(!window_matches_row("yyy", None, &cut, true, EXE));
}

#[test]
fn the_program_must_be_the_one_the_row_names() {
    assert!(window_matches_row("T", Some(EXE), "T", false, EXE));
    assert!(!window_matches_row(
        "T",
        Some(EXE),
        "T",
        false,
        "C:\\Windows\\System32\\cmd.exe"
    ));
}

#[test]
fn programs_compare_ignoring_case_slashes_and_the_extended_length_prefix() {
    assert!(window_matches_row(
        "T",
        Some("c:/apps/editor/EDITOR.EXE"),
        "T",
        false,
        EXE
    ));
    assert!(window_matches_row(
        "T",
        Some(EXE),
        "T",
        false,
        "\\\\?\\C:\\Apps\\Editor\\editor.exe"
    ));
    assert!(window_matches_row(
        "T",
        Some("\\\\?\\C:\\Apps\\Editor\\editor.exe"),
        "T",
        false,
        EXE
    ));
}

#[test]
fn a_row_without_a_program_matches_on_the_title_alone() {
    for program in [None, Some(""), Some("   ")] {
        assert!(
            window_matches_row("T", program, "T", false, EXE),
            "{program:?}"
        );
    }
}

// ---- pick_previous_window ---------------------------------------------------------------------

#[test]
fn the_live_external_window_is_preferred_over_any_remembered_one() {
    assert_eq!(pick_previous_window(5, true, Some((9, 1))), Some(5));
    assert_eq!(pick_previous_window(5, true, None), Some(5));
}

#[test]
fn an_own_foreground_falls_back_to_the_remembered_window_until_it_expires() {
    assert_eq!(RECENT_FOREGROUND_MS, 5_000);
    assert_eq!(pick_previous_window(5, false, Some((9, 0))), Some(9));
    assert_eq!(pick_previous_window(5, false, Some((9, 4_999))), Some(9));
    assert_eq!(pick_previous_window(5, false, Some((9, 5_000))), Some(9));
    assert_eq!(pick_previous_window(5, false, Some((9, 5_001))), None);
    assert_eq!(pick_previous_window(5, false, Some((9, u64::MAX))), None);
}

#[test]
fn no_handle_is_ever_invented() {
    assert_eq!(pick_previous_window(0, true, None), None);
    assert_eq!(pick_previous_window(0, false, None), None);
    assert_eq!(pick_previous_window(5, false, Some((0, 1))), None);
    assert_eq!(pick_previous_window(0, true, Some((9, 1))), Some(9));
}

// ---- same_program tolerance (through window_matches_row) ------------------------------------------

#[test]
fn the_same_executable_under_another_spelling_of_its_folder_still_matches() {
    // An 8.3 or otherwise differently spelled path names the same program: the file name decides, and the title must match too.
    assert!(window_matches_row(
        "T",
        Some(r"C:\PROGRA~1\Editor\editor.exe"),
        "T",
        false,
        EXE
    ));
    assert!(window_matches_row(
        "T",
        Some(r"D:\Other\EDITOR.EXE"),
        "T",
        false,
        EXE
    ));
}

#[test]
fn a_different_file_name_never_matches_however_the_folder_is_spelled() {
    assert!(!window_matches_row(
        "T",
        Some(r"C:\Apps\Editor\other.exe"),
        "T",
        false,
        EXE
    ));
    assert!(!window_matches_row("T", Some("editor"), "T", false, EXE));
    assert!(!window_matches_row(
        "T",
        Some(r"C:\Apps\Editor\editor.exe.bak"),
        "T",
        false,
        EXE
    ));
}

#[test]
fn program_tolerance_never_relaxes_the_title() {
    assert!(!window_matches_row("Bank", Some(EXE), "Cats", false, EXE));
    assert!(!window_matches_row(
        "Bank",
        Some(r"D:\Other\editor.exe"),
        "Cats",
        false,
        EXE
    ));
}
