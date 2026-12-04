//! PRD-25 / WIN-23 Rust-side registration guards for the opt-in secondary-monitor bars (source-text level, no Win32).
//! Whitespace-insensitive where rustfmt may reflow. Behaviour lives in `secondary_bars_{plan,exec,acl}.rs`.
use std::{fs, path::PathBuf};

fn read(rel: &str) -> String {
    fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(rel))
        .unwrap_or_else(|_| panic!("{rel} must exist"))
}

fn compact(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

#[test]
fn the_module_is_declared() {
    assert!(compact(&read("src/main.rs")).contains("modsecondary_bars;"));
}

#[test]
fn taskbar_snapshots_carry_the_monitor_key() {
    assert!(compact(&read("src/task_windows/mod.rs")).contains("pubmonitor_key:String"));
}

#[test]
fn window_build_injects_the_monitor_key_as_json_escaped_init_script_data() {
    let source = read("src/shell_windows.rs");
    assert!(source.contains("__JASONSHELL_MONITOR_KEY__"));
    assert!(
        source.contains("serde_json::to_string") || source.contains("json!"),
        "device name must be JSON-escaped, never string-formatted raw"
    );
}
