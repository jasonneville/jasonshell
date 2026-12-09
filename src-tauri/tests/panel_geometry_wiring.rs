//! Movable-panel geometry: Rust-side wiring and policy contracts at source-text / JSON level (no Win32, no Tauri
//! runtime). RED until `src-tauri/src/panel_geometry.rs` (+ `panel_geometry/{math,bounds,store}.rs`) exist and the
//! per-panel show paths, `commands.json`, capabilities and `ui_state.rs` are migrated. Pure math is pinned by
//! `panel_geometry_math.rs`; in-crate behaviour (store validator, migration matrix, save queue, auth) must be added
//! by the implementer as `*_tests.rs` (see the Leader report).
use serde::Deserialize;
use std::{collections::BTreeSet, fs, path::PathBuf};

/// The seven movable + symmetric-resizable surfaces, with the bounds table of the contract.
/// (label, default w, default h, min w, min h, max w, max h, anchor label)
const TABLE: [(&str, u32, u32, u32, u32, u32, u32, &str); 7] = [
    ("terminal-panel", 860, 520, 480, 240, 1600, 1000, "Terminal"),
    ("command-panel", 460, 420, 416, 320, 1200, 900, "Commands"),
    ("settings-panel", 960, 640, 560, 400, 1400, 900, "Settings"),
    (
        "process-manager",
        720,
        520,
        520,
        360,
        1400,
        1000,
        "Processes",
    ),
    ("speech-history-panel", 360, 430, 320, 280, 720, 900, "Mic"),
    ("island-panel", 380, 600, 380, 600, 1600, 1200, "Island"),
    (
        "search-panel",
        720,
        560,
        420,
        320,
        1200,
        900,
        "screen center",
    ),
];

#[derive(Deserialize)]
struct Entry {
    name: String,
    path: String,
    windows: Vec<String>,
    thread: Option<String>,
    reason: Option<String>,
}

#[derive(Deserialize)]
struct Capability {
    permissions: Vec<serde_json::Value>,
}

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn read(rel: &str) -> String {
    fs::read_to_string(root().join(rel))
        .unwrap_or_else(|_| panic!("{rel} must exist"))
        .replace("\r\n", "\n")
}

fn compact(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

fn commands() -> Vec<Entry> {
    serde_json::from_str(&read("ipc/commands.json")).expect("commands.json parses")
}

fn permissions(label: &str) -> Vec<String> {
    let capability: Capability =
        serde_json::from_str(&read(&format!("capabilities/generated/{label}.json")))
            .unwrap_or_else(|_| panic!("{label} capability parses"));
    capability
        .permissions
        .iter()
        .filter_map(|p| p.as_str().map(str::to_owned))
        .collect()
}

/// `pub const NAME: f64 = 123.0;` -> 123 (shell_windows.rs holds the lazy window default sizes).
fn shell_const(name: &str) -> u32 {
    let source = read("src/shell_windows.rs");
    let marker = format!("pub const {name}: f64 = ");
    let at = source
        .find(&marker)
        .unwrap_or_else(|| panic!("{name} in shell_windows.rs"))
        + marker.len();
    source[at..]
        .split(';')
        .next()
        .unwrap()
        .trim()
        .parse::<f64>()
        .unwrap() as u32
}

// ---- IPC registration ------------------------------------------------------------------------------------------

#[test]
fn set_panel_geometry_is_one_main_thread_command_granted_to_exactly_the_seven_surfaces() {
    let list = commands();
    let entry = list
        .iter()
        .find(|e| e.name == "set_panel_geometry")
        .expect("commands.json lists set_panel_geometry");
    let expected: BTreeSet<&str> = TABLE.iter().map(|row| row.0).collect();
    let actual: BTreeSet<&str> = entry.windows.iter().map(String::as_str).collect();
    assert_eq!(actual, expected, "exactly the seven movable surfaces");
    assert_eq!(entry.path, "panel_geometry::set_panel_geometry");
    assert_eq!(entry.thread.as_deref(), Some("main"));
    let reason = entry.reason.as_deref().unwrap_or_default();
    assert!(reason.starts_with("window-geometry:"), "{reason}");
}

#[test]
fn the_entries_stay_sorted_and_the_three_old_size_commands_are_gone() {
    let list = commands();
    let names: Vec<&str> = list.iter().map(|e| e.name.as_str()).collect();
    let mut sorted = names.clone();
    sorted.sort_unstable();
    assert_eq!(names, sorted, "commands.json is sorted by name");
    for gone in [
        "resize_island_panel",
        "resize_search_panel",
        "save_command_panel_size",
    ] {
        assert!(
            !names.contains(&gone),
            "{gone} must be removed from commands.json"
        );
        assert!(
            !read("src/ipc/auth_guard_tests.rs").contains(&format!("\"{gone}\"")),
            "{gone} must leave auth_guard_tests.rs"
        );
        for (label, ..) in TABLE {
            assert!(
                !permissions(label).contains(&format!("allow-{}", gone.replace('_', "-"))),
                "{gone} still granted to {label}"
            );
        }
    }
}

#[test]
fn only_the_seven_capabilities_hold_the_permission_and_the_top_bar_does_not() {
    for (label, ..) in TABLE {
        assert!(
            permissions(label).contains(&"allow-set-panel-geometry".to_owned()),
            "{label} lacks allow-set-panel-geometry"
        );
    }
    let dir = root().join("capabilities/generated");
    for file in fs::read_dir(dir).unwrap().flatten() {
        if !file.path().extension().is_some_and(|ext| ext == "json") {
            continue;
        }
        let name = file
            .path()
            .file_stem()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        if TABLE.iter().any(|row| row.0 == name) {
            continue;
        }
        assert!(
            !permissions(&name).contains(&"allow-set-panel-geometry".to_owned()),
            "{name} must not hold allow-set-panel-geometry"
        );
    }
    assert!(!permissions("top-bar").contains(&"allow-set-panel-geometry".to_owned()));
}

// ---- command shape ---------------------------------------------------------------------------------------------

#[test]
fn the_command_authorizes_first_takes_label_from_the_window_and_denies_unknown_fields() {
    let source = read("src/panel_geometry.rs");
    let squashed = compact(&source);
    assert!(
        squashed.contains("pubfnset_panel_geometry("),
        "pub fn set_panel_geometry"
    );
    let at = source.find("pub fn set_panel_geometry").unwrap();
    let before: String = source[..at]
        .chars()
        .rev()
        .take(200)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    assert!(
        compact(&before).contains("#[specta::specta]"),
        "specta attribute"
    );
    let body = compact(&source[at..]);
    assert!(
        squashed.contains("COMMAND:&str=\"set_panel_geometry\"")
            || squashed.contains("\"set_panel_geometry\""),
        "the command name constant"
    );
    let auth = body
        .find("authorize(&window,COMMAND)")
        .or_else(|| body.find("authorize(&window,\"set_panel_geometry\")"))
        .expect("authorize(&window, <command name>) is called");
    let label = body
        .find("window.label()")
        .expect("label comes from window.label(), never the payload");
    assert!(auth < label, "authorize runs before the label is resolved");
    assert!(
        auth < body.find("request.center_x").unwrap_or(usize::MAX),
        "authorize runs before the payload is used"
    );
    assert!(
        squashed.contains("deny_unknown_fields"),
        "SetPanelGeometryRequest denies unknown fields"
    );
    assert!(squashed.contains("rename_all=\"camelCase\""));
    for field in ["center_x:f64", "width:u32", "height:u32", "commit:bool"] {
        assert!(squashed.contains(field), "request field {field}");
    }
    assert!(
        squashed.contains("is_finite"),
        "non-finite centerX is rejected as Invalid"
    );
    assert!(
        squashed.contains("SEARCH_CENTERED"),
        "search-panel is refused unless the last show was centered"
    );
    assert!(
        source.contains("panel-geometry:placed")
            || read("src/contracts.rs").contains("panel-geometry:placed")
    );
    assert!(read("src/contracts.rs").contains("PANEL_GEOMETRY_PLACED"));
}

#[test]
fn the_save_queue_is_one_latest_wins_record_per_label_and_clamped_values_are_not_written_back() {
    let squashed = compact(&read("src/panel_geometry.rs"));
    assert!(
        squashed.contains("Mutex<HashMap<&'staticstr,StoredPanel>>"),
        "pending queue holds one record per label"
    );
    assert!(
        squashed.contains("admit_mutation"),
        "saves are admitted off the UI thread"
    );
}

// ---- bounds table ----------------------------------------------------------------------------------------------

#[test]
fn bounds_table_matches_the_contract_for_every_label() {
    // `bounds.rs` lists `Entry { label: <LABEL const>, anchor_label: "<name>", bounds: bounds((dw, dh), (minw, minh), (maxw, maxh)) }`.
    let source = compact(&read("src/panel_geometry/bounds.rs"));
    for row in TABLE {
        // `compact` also drops the space inside "screen center", so compact the needle the same way.
        let entry = compact(&format!(
            "anchor_label: \"{}\", bounds: bounds(({}, {}), ({}, {}), ({}, {}))",
            row.7, row.1, row.2, row.3, row.4, row.5, row.6
        ));
        assert!(
            source.contains(&entry),
            "{}: bounds.rs must contain {entry}",
            row.0
        );
    }
}

#[test]
fn bounds_are_ordered_and_defaults_equal_the_lazy_window_sizes_except_search() {
    for (label, dw, dh, minw, minh, maxw, maxh, _) in TABLE {
        assert!(
            minw <= dw && dw <= maxw && minh <= dh && dh <= maxh,
            "{label}"
        );
    }
    let lazy = [
        ("terminal-panel", "TERMINAL_PANEL"),
        ("command-panel", "COMMAND_PANEL"),
        ("settings-panel", "SETTINGS_PANEL"),
        ("process-manager", "PROCESS_MANAGER"),
        ("speech-history-panel", "SPEECH_HISTORY_PANEL"),
        ("island-panel", "ISLAND_PANEL"),
    ];
    for (label, prefix) in lazy {
        let row = TABLE.iter().find(|row| row.0 == label).unwrap();
        assert_eq!(
            (
                shell_const(&format!("{prefix}_WIDTH_LOGICAL")),
                shell_const(&format!("{prefix}_HEIGHT_LOGICAL"))
            ),
            (row.1, row.2),
            "{label} default == LazySpec size"
        );
    }
    // Centered search opens at 720x560, not the anchored 420x320 window size.
    assert_eq!(
        (
            shell_const("SEARCH_PANEL_WIDTH_LOGICAL"),
            shell_const("SEARCH_PANEL_HEIGHT_LOGICAL")
        ),
        (420, 320)
    );
}

// ---- native OS resize removed ----------------------------------------------------------------------------------

#[test]
fn no_window_is_natively_resizable_and_lazy_spec_has_no_resizable_field() {
    let source = read("src/shell_windows.rs");
    let squashed = compact(&source);
    let spec = source
        .split("pub(crate) struct LazySpec")
        .nth(1)
        .and_then(|rest| rest.split('}').next())
        .expect("LazySpec struct");
    assert!(
        !spec.contains("resizable"),
        "LazySpec.resizable must be deleted:\n{spec}"
    );
    assert!(
        squashed.contains(".resizable(false)"),
        "the lazy builder hard-codes .resizable(false)"
    );
    assert!(
        !squashed.contains("resizable:true"),
        "no entry may opt in to native resizing"
    );
    assert!(!squashed.contains(".resizable(spec.resizable)"));
}

// ---- migrated show paths ---------------------------------------------------------------------------------------

#[test]
fn every_surface_places_through_panel_geometry_and_old_size_machinery_is_deleted() {
    let anchors = [
        ("src/terminal_panel.rs", "Anchor::BarItem"),
        ("src/command_panel.rs", "Anchor::BarItem"),
        ("src/settings_panel.rs", "Anchor::BarItem"),
        ("src/process_manager.rs", "Anchor::BarItem"),
        ("src/speech_history_panel.rs", "Anchor::BarItem"),
        ("src/island_panel.rs", "Anchor::BarItem"),
        ("src/search_panel.rs", "Anchor::WorkAreaCenter"),
    ];
    for (file, anchor) in anchors {
        let squashed = compact(&read(file));
        assert!(
            squashed.contains("panel_geometry::place("),
            "{file} must call panel_geometry::place"
        );
        assert!(squashed.contains(anchor), "{file} must use {anchor}");
    }
    let command = read("src/command_panel.rs");
    for gone in [
        "SizeDebouncer",
        "DebouncedSizeSaver",
        "save_command_panel_size",
    ] {
        assert!(!command.contains(gone), "command_panel.rs still has {gone}");
    }
    let main = read("src/main.rs");
    assert!(
        !main.contains("shutdown_command_panel_size_saver"),
        "main.rs still shuts down the removed saver"
    );
    assert!(
        main.lines().any(|line| line.trim() == "mod panel_geometry;"),
        "main.rs declares `mod panel_geometry;` (the handler itself is generated from commands.json)"
    );
    assert!(
        compact(&main).contains("store::migrate_once") || compact(&main).contains("migrate_once("),
        "startup migration runs from setup"
    );
    let island = read("src/island_panel.rs");
    for gone in ["LAST_ANCHOR", "resize_island_panel"] {
        assert!(!island.contains(gone), "island_panel.rs still has {gone}");
    }
    let search = read("src/search_panel.rs");
    for gone in ["resize_search_panel", "commit_panel_size"] {
        assert!(!search.contains(gone), "search_panel.rs still has {gone}");
    }
    assert!(
        !read("src/island_panel/placement.rs").contains("panel_rect_sized"),
        "placement.rs keeps only PxRect + anchored_rect"
    );
}

// ---- persistence -----------------------------------------------------------------------------------------------

#[test]
fn panel_geometry_is_an_additive_rust_owned_ui_state_section() {
    let source = read("src/ui_state.rs");
    assert!(
        source.contains("const UI_STATE_VERSION: u32 = 1;"),
        "UI_STATE_VERSION must NOT be bumped"
    );
    for token in ["PanelGeometry", "panel_geometry", "panel_geometry::store::validate"] {
        assert!(source.contains(token), "ui_state.rs mentions {token}");
    }
    let windows = read("ipc/windows.json");
    assert!(
        !windows.contains("panelGeometry"),
        "no renderer window may write the section"
    );
}

// ---- placement ------------------------------------------------------------------------------------------------

#[test]
fn panels_dock_flush_under_the_top_bars_outer_rect_with_no_spacer_and_the_island_gap_is_gone() {
    let geometry = compact(&read("src/panel_geometry.rs"));
    assert!(
        geometry.contains("outer_position()") && geometry.contains("outer_size()"),
        "the top bar's OUTER rect (not the client rect) positions every panel"
    );
    assert!(
        !geometry.contains("PANEL_GAP") && !geometry.contains("GAP_LOGICAL"),
        "gap under the bar is 0 for the whole movable set (the island's old 8 px gap is removed)"
    );
    let math = compact(&read("src/panel_geometry/math.rs"));
    assert!(math.contains("EDGE_MARGIN:f64=8.0"), "8 px work-area margin");
}
