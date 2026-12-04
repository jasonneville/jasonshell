//! PRD-24 virtual desktop awareness: Rust-side wiring contracts (source-text level, no Win32). They pin where each
//! piece must be registered so the feed topic, the command, the setting and the watcher cannot drift apart.
//! Whitespace-insensitive where rustfmt may reflow.
use std::{fs, path::PathBuf};

fn read(rel: &str) -> String {
    fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(rel))
        .unwrap_or_else(|_| panic!("{rel} must exist"))
        .replace("\r\n", "\n")
}

fn compact(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

/// Text between two markers (start inclusive); panics when either is missing.
fn between(source: &str, start: &str, end: &str) -> String {
    let from = source
        .find(start)
        .unwrap_or_else(|| panic!("`{start}` not found"));
    let rest = &source[from..];
    let to = rest
        .find(end)
        .unwrap_or_else(|| panic!("`{end}` not found after `{start}`"));
    rest[..to].to_string()
}

#[test]
fn open_task_view_opens_the_task_view_shell_folder_and_authorizes_the_caller() {
    let source = read("src/virtual_desktop.rs");
    assert!(source
        .to_lowercase()
        .contains("shell:::{3080f90e-d7ad-11d9-bd98-0000947b0257}"));
    let command = between(&source, "#[tauri::command]", "mod launch {");
    let command = compact(&command);
    assert!(
        command.contains("pubasyncfnopen_task_view(window:"),
        "the command's only input is the calling window"
    );
    assert!(command.contains("authorize(&window,\"open_task_view\")"));
    assert!(
        command.find("authorize(").unwrap() < command.find("launch::open_task_view").unwrap(),
        "the caller is authorized before anything launches"
    );
}

#[test]
fn the_virtual_desktops_topic_is_registered_in_every_state_feed_layer() {
    assert!(compact(&read("src/state_feed/mod.rs")).contains("VirtualDesktops"));
    let topics = compact(&read("src/state_feed/topics.rs"));
    assert!(topics.contains("\"virtual-desktops\""));
    assert!(
        topics.contains("(\"virtual-desktops\",&[\"top-bar\"])"),
        "authorised for the top bar only"
    );
    assert!(
        compact(&read("src/state_feed/sources.rs")).contains("VirtualDesktops"),
        "snapshot arm + demand_changed"
    );
    assert!(read("src/ipc/bindings.rs").contains("VirtualDesktopSnapshot"));
}

#[test]
fn the_virtual_desktops_payload_is_capped_at_16_kib() {
    let feed = compact(&read("src/state_feed/mod.rs"));
    assert!(
        feed.contains("StateTopic::VirtualDesktops=>16*1024"),
        "frame cap 16 KiB"
    );
}

#[test]
fn the_registry_watcher_starts_on_demand_and_stops_with_the_last_subscriber() {
    let source = read("src/virtual_desktop.rs");
    for needle in [
        "RegNotifyChangeKeyValue",
        "VirtualDesktopIDs",
        "CurrentVirtualDesktop",
        "SessionInfo",
    ] {
        assert!(source.contains(needle), "{needle}");
    }
    let sources = compact(&read("src/state_feed/sources.rs"));
    let at = sources.find("demand_changed").expect("demand_changed");
    assert!(
        sources[at..]
            .chars()
            .take(1500)
            .collect::<String>()
            .contains("virtual_desktop::"),
        "demand_changed drives the watcher"
    );
    assert!(
        source.contains("fn stop") || source.contains("fn shutdown"),
        "an explicit stop path exists"
    );
}

#[test]
fn the_taskbar_show_all_desktops_setting_is_rust_owned_defaults_off_and_loads_from_old_files() {
    let settings = compact(&read("src/settings.rs"));
    assert!(settings.contains("pubstructTaskbarSettings{"));
    assert!(settings.contains("pubshow_all_desktops:bool"));
    assert!(
        settings.contains("#[serde(default)]pubtaskbar:TaskbarSettings"),
        "a missing `taskbar` key must deserialize to the default"
    );
    let at = settings.find("structTaskbarSettings").expect("struct");
    let head: String = settings[..at]
        .chars()
        .rev()
        .take(200)
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    assert!(
        head.contains("rename_all=\"camelCase\""),
        "wire name is showAllDesktops"
    );
    assert!(
        settings.contains("structTaskbarSettings{#[serde(default)]pubshow_all_desktops:bool"),
        "bool defaults to false"
    );
}

#[test]
fn the_windows_scan_reads_the_setting_applies_include_cloaked_and_reports_on_current_desktop() {
    let scan = read("src/task_windows/windows.rs");
    for needle in [
        "include_cloaked(",
        "IsWindowOnCurrentVirtualDesktop",
        "on_current_desktop",
    ] {
        assert!(scan.contains(needle), "{needle}");
    }
    assert!(scan.contains("IVirtualDesktopManager") || scan.contains("VirtualDesktopManager"));
    let model = compact(&read("src/task_windows/mod.rs"));
    assert!(model.contains("pubon_current_desktop:bool"));
    assert!(model.contains("pubdesktop_index:Option<u32>"));
}

#[test]
fn apply_demand_takes_the_worker_out_of_the_map_before_running_a_stop_hook() {
    let feed = read("src/state_feed/mod.rs");
    let body = compact(&between(&feed, "fn apply_demand", "fn start_worker"));
    assert!(body.contains("letremoved=self.workers().remove(topic.name());"));
    assert!(
        !body.contains("ifletSome(worker)=self.workers().remove"),
        "the workers guard would live through the else-if body"
    );
}

#[test]
fn graceful_shutdown_runs_the_stop_hook_of_every_drained_topic_outside_the_workers_lock() {
    let feed = read("src/state_feed/mod.rs");
    let body = compact(&between(
        &feed,
        "fn shutdown(self",
        "pub(crate) struct StateFeed",
    ));
    assert!(body.contains("letdrained:Vec<_>=self.workers().drain().collect();"));
    assert!(body.contains("sources::demand_changed(&self.app,topic,false)"));
}

#[test]
fn stop_watcher_releases_the_running_lock_before_it_joins() {
    let source = compact(&read("src/virtual_desktop.rs"));
    assert!(source.contains("lettaken=RUNNING.lock_or_recover().take();"));
}

#[test]
fn a_window_cloaked_by_the_shell_is_listed_only_when_its_desktop_is_in_the_current_desktop_list() {
    let source = compact(&read("src/virtual_desktop.rs"));
    assert!(source.contains("letdesktop_index=manager.desktop_index(hwnd)?;"));
    assert!(source.contains("desktop_index_of("));
}

#[test]
fn every_published_settings_value_refreshes_the_taskbar_scan_mirror() {
    let settings = read("src/settings.rs");
    let store = compact(&between(
        &settings,
        "fn store_if(",
        "/// Cached settings when the file is unchanged",
    ));
    assert!(store.contains("note_show_all_desktops(show_all_desktops)"));
}
