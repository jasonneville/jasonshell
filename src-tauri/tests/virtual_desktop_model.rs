//! PRD-24 virtual desktop awareness: the pure, Win32-free model layer.
//! RED until `src-tauri/src/virtual_desktop/model.rs` exists.
//!
//! # Seam the production code must provide
//!
//! `src-tauri/src/virtual_desktop/model.rs` is `std` + `serde` only (no `crate::`, no `windows`), so this test
//! includes it by path. `virtual_desktop.rs` declares `mod model;`, owns the registry reads/watcher and feeds raw
//! bytes and the names map to these functions. Required API (all `pub`):
//!
//! * `parse_desktop_ids(&[u8]) -> Vec<[u8; 16]>`: concatenated 16-byte GUIDs; trailing partial bytes ignored.
//! * `guid_to_string([u8; 16]) -> String`: Windows mixed-endian, `{XXXXXXXX-XXXX-XXXX-XXXX-XXXXXXXXXXXX}`, uppercase.
//! * `build_snapshot(&[[u8; 16]], Option<[u8; 16]>, &HashMap<String, String>) -> VirtualDesktopSnapshot`
//!   (names keyed by `guid_to_string`). `VirtualDesktopSnapshot { count: u32, current_index: Option<u32> (1-based),
//!   current_name: Option<String>, desktops: Vec<VirtualDesktop { id: String, index: u32 (1-based), name: String }> }`,
//!   `Debug + Clone + PartialEq + Serialize` with camelCase wire names.
//! * `include_cloaked(cloak_flags: u32, on_current: Option<bool>, show_all: bool) -> bool`
//! * `DWM_CLOAKED_SHELL: u32 = 0x2`, `MAX_DESKTOP_NAME_CHARS: usize = 64`.
#[path = "../src/virtual_desktop/model.rs"]
mod model;

use model::*;
use serde_json::json;
use std::collections::HashMap;

/// {5E8A3B5A-1C2D-4E3F-8A9B-0C1D2E3F4A5B} as the registry stores it (data1..3 little-endian, rest verbatim).
const KNOWN: [u8; 16] = [
    0x5A, 0x3B, 0x8A, 0x5E, 0x2D, 0x1C, 0x3F, 0x4E, 0x8A, 0x9B, 0x0C, 0x1D, 0x2E, 0x3F, 0x4A, 0x5B,
];
const KNOWN_STR: &str = "{5E8A3B5A-1C2D-4E3F-8A9B-0C1D2E3F4A5B}";

fn id(seed: u8) -> [u8; 16] {
    let mut bytes = [seed; 16];
    bytes[15] = seed.wrapping_add(1);
    bytes
}
fn names(pairs: &[([u8; 16], &str)]) -> HashMap<String, String> {
    pairs
        .iter()
        .map(|(g, n)| (guid_to_string(*g), n.to_string()))
        .collect()
}

// ---------------------------------------------------------------- parse_desktop_ids

#[test]
fn empty_and_too_short_registry_values_yield_no_desktops() {
    assert!(parse_desktop_ids(&[]).is_empty());
    assert!(parse_desktop_ids(&[1, 2, 3]).is_empty());
    assert!(parse_desktop_ids(&[0u8; 15]).is_empty());
}

#[test]
fn concatenated_guids_split_in_order() {
    let bytes: Vec<u8> = [id(1), id(2), id(3)].concat();
    assert_eq!(parse_desktop_ids(&bytes), vec![id(1), id(2), id(3)]);
}

#[test]
fn trailing_partial_bytes_are_ignored_not_an_error() {
    let mut bytes: Vec<u8> = [id(1), KNOWN].concat();
    bytes.extend_from_slice(&[9, 9, 9, 9, 9]);
    assert_eq!(parse_desktop_ids(&bytes), vec![id(1), KNOWN]);
    let mut single = KNOWN.to_vec();
    single.push(0xFF);
    assert_eq!(parse_desktop_ids(&single), vec![KNOWN]);
}

// ---------------------------------------------------------------- guid_to_string

#[test]
fn guid_formats_mixed_endian_uppercase_with_braces() {
    assert_eq!(guid_to_string(KNOWN), KNOWN_STR);
}

#[test]
fn guid_all_zero_and_all_ff_boundaries() {
    assert_eq!(
        guid_to_string([0; 16]),
        "{00000000-0000-0000-0000-000000000000}"
    );
    assert_eq!(
        guid_to_string([0xFF; 16]),
        "{FFFFFFFF-FFFF-FFFF-FFFF-FFFFFFFFFFFF}"
    );
}

// ---------------------------------------------------------------- build_snapshot

#[test]
fn snapshot_numbers_desktops_from_one_and_finds_the_current_one() {
    let snap = build_snapshot(
        &[id(1), id(2), id(3)],
        Some(id(2)),
        &names(&[(id(2), "Work")]),
    );
    assert_eq!(snap.count, 3);
    assert_eq!(snap.current_index, Some(2));
    assert_eq!(snap.current_name.as_deref(), Some("Work"));
    assert_eq!(snap.desktops.len(), 3);
    assert_eq!(
        snap.desktops[0],
        VirtualDesktop {
            id: guid_to_string(id(1)),
            index: 1,
            name: "Desktop 1".into()
        }
    );
    assert_eq!(snap.desktops[1].name, "Work");
    assert_eq!(snap.desktops[2].index, 3);
    assert_eq!(snap.desktops[2].name, "Desktop 3");
}

#[test]
fn missing_empty_or_blank_names_fall_back_to_desktop_n() {
    let map = names(&[(id(1), ""), (id(2), "   \t "), (id(3), "\u{7}\u{0}")]);
    let snap = build_snapshot(&[id(1), id(2), id(3), id(4)], Some(id(1)), &map);
    let got: Vec<_> = snap.desktops.iter().map(|d| d.name.as_str()).collect();
    assert_eq!(got, ["Desktop 1", "Desktop 2", "Desktop 3", "Desktop 4"]);
    assert_eq!(snap.current_name.as_deref(), Some("Desktop 1"));
}

#[test]
fn names_are_trimmed_stripped_of_control_characters_and_capped_at_64_chars() {
    let long = "\u{e9}".repeat(70);
    let map = names(&[
        (id(1), "  Focus\u{0}\u{1b}[31m\n time  "),
        (id(2), long.as_str()),
    ]);
    let snap = build_snapshot(&[id(1), id(2)], None, &map);
    assert_eq!(snap.desktops[0].name, "Focus[31m time");
    assert!(snap.desktops[0].name.chars().all(|c| !c.is_control()));
    assert_eq!(
        snap.desktops[1].name.chars().count(),
        MAX_DESKTOP_NAME_CHARS
    );
    assert_eq!(MAX_DESKTOP_NAME_CHARS, 64);
    assert!(snap.desktops[1].name.chars().all(|c| c == '\u{e9}'));
}

#[test]
fn name_exactly_at_the_cap_is_kept_whole() {
    let exact = "n".repeat(64);
    let snap = build_snapshot(&[id(1)], Some(id(1)), &names(&[(id(1), exact.as_str())]));
    assert_eq!(snap.desktops[0].name, exact);
}

#[test]
fn current_desktop_not_in_the_list_or_unknown_gives_no_index_or_name() {
    let unknown = build_snapshot(&[id(1), id(2)], Some(id(9)), &HashMap::new());
    assert_eq!(unknown.count, 2);
    assert_eq!(unknown.current_index, None);
    assert_eq!(unknown.current_name, None);
    let none = build_snapshot(&[id(1), id(2)], None, &HashMap::new());
    assert_eq!(none.current_index, None);
    assert_eq!(none.current_name, None);
}

#[test]
fn no_desktops_gives_an_empty_snapshot() {
    let snap = build_snapshot(&[], Some(id(1)), &HashMap::new());
    assert_eq!(snap.count, 0);
    assert!(snap.desktops.is_empty());
    assert_eq!(snap.current_index, None);
}

#[test]
fn single_desktop_snapshot_is_representable_so_the_renderer_can_hide_it() {
    let snap = build_snapshot(&[KNOWN], Some(KNOWN), &HashMap::new());
    assert_eq!(snap.count, 1);
    assert_eq!(snap.current_index, Some(1));
    assert_eq!(snap.desktops[0].id, KNOWN_STR);
}

#[test]
fn duplicate_ids_do_not_panic_and_keep_positions() {
    let snap = build_snapshot(&[id(1), id(1)], Some(id(1)), &HashMap::new());
    assert_eq!(snap.count, 2);
    assert_eq!(snap.current_index, Some(1), "first match wins");
}

#[test]
fn wire_shape_is_camel_case_with_nulls_present() {
    let snap = build_snapshot(&[id(1), id(2)], Some(id(2)), &names(&[(id(2), "Work")]));
    assert_eq!(
        serde_json::to_value(&snap).unwrap(),
        json!({
            "count": 2,
            "currentIndex": 2,
            "currentName": "Work",
            "desktops": [
                { "id": guid_to_string(id(1)), "index": 1, "name": "Desktop 1" },
                { "id": guid_to_string(id(2)), "index": 2, "name": "Work" }
            ]
        })
    );
    let lost = serde_json::to_value(build_snapshot(&[id(1)], None, &HashMap::new())).unwrap();
    assert_eq!(lost["currentIndex"], json!(null));
    assert_eq!(lost["currentName"], json!(null));
}

// ---------------------------------------------------------------- include_cloaked truth table

const SHELL: u32 = 0x2;
const APP: u32 = 0x1;
const INHERITED: u32 = 0x4;

#[test]
fn shell_constant_is_dwm_cloaked_shell() {
    assert_eq!(DWM_CLOAKED_SHELL, 0x2);
}

#[test]
fn include_cloaked_only_for_exact_shell_cloak_on_another_desktop_with_the_setting_on() {
    assert!(include_cloaked(SHELL, Some(false), true));
}

#[test]
fn include_cloaked_is_false_when_the_setting_is_off_whatever_else() {
    for flags in [0, APP, SHELL, INHERITED, SHELL | APP] {
        for current in [None, Some(true), Some(false)] {
            assert!(
                !include_cloaked(flags, current, false),
                "flags {flags:#x} current {current:?}"
            );
        }
    }
}

#[test]
fn include_cloaked_is_false_when_on_current_is_true_or_unknown() {
    assert!(!include_cloaked(SHELL, Some(true), true));
    assert!(
        !include_cloaked(SHELL, None, true),
        "unknown desktop: stay hidden (today's behaviour)"
    );
}

#[test]
fn include_cloaked_rejects_every_cloak_that_is_not_exactly_the_shell_bit() {
    for flags in [
        0,
        APP,
        INHERITED,
        SHELL | APP,
        SHELL | INHERITED,
        SHELL | APP | INHERITED,
        u32::MAX,
    ] {
        assert!(
            !include_cloaked(flags, Some(false), true),
            "flags {flags:#x} must stay excluded"
        );
    }
}
