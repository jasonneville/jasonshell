//! Component theme slots grow every saved custom theme (~30 extra tokens in `palette` and `startingPalette`), so the themes
//! section cap is 1 MiB (the 100-theme count cap is unchanged). RED until `MAX_THEMES_BYTES` is raised.
//!
//! `ui_state.rs` is a binary-crate module that needs `crate::ipc`, so this test pins the source contract; the behavioral
//! twin lives in `ui_state::tests` (acceptance expectation in the handoff: accept a themes value of 700 KiB, reject one
//! above 1 MiB, both through `UiStateStore::save`).
use std::fs;
use std::path::PathBuf;

fn source() -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/ui_state.rs");
    fs::read_to_string(path)
        .expect("read ui_state.rs")
        .replace("\r\n", "\n")
}

#[test]
fn themes_section_cap_is_one_mebibyte() {
    let text = source();
    let line = text
        .lines()
        .find(|line| line.contains("const MAX_THEMES_BYTES"))
        .expect("MAX_THEMES_BYTES is declared");
    let compact: String = line
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '_')
        .collect();
    assert!(
        compact.ends_with("usize=1024*1024;") || compact.ends_with("usize=1048576;"),
        "MAX_THEMES_BYTES must be 1 MiB, got: {line}"
    );
}

#[test]
fn themes_section_size_error_names_the_new_cap_and_count_cap_is_kept() {
    let text = source();
    assert!(
        !text.contains("Saved themes exceed 512KiB"),
        "stale 512KiB error message"
    );
    assert!(
        text.contains("Saved themes exceed 1MiB"),
        "error message names the 1MiB cap"
    );
    let count = text
        .lines()
        .find(|l| l.contains("const MAX_CUSTOM_THEMES"))
        .expect("MAX_CUSTOM_THEMES");
    assert!(count.contains("100"), "100-theme cap stays: {count}");
}
