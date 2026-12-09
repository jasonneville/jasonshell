//! The `panelGeometry` UI-state section: validation, reads from the cached snapshot, the Rust-only commit and the
//! one-time migration of the older per-panel size stores.
//!
//! Shape: `{ "version": 1, "panels": { "<label>": { "width": int, "height": int, "centerX"?: int } } }`. Labels are
//! the movable panels, sizes are integers inside the panel's range, `centerX` is an integer within +-100000, nothing
//! else is accepted and the whole value stays under 8 KiB. A missing `centerX` means "docked" (follows the anchor).

use super::bounds::bounds_for;
use crate::ipc::IpcError;
use crate::shell_windows::{COMMAND_PANEL_LABEL, ISLAND_PANEL_LABEL, SEARCH_PANEL_LABEL};
use crate::ui_state::{
    store_for_app, update_section_with_retry, UiStateSection, UiStateSectionName, UiStateSnapshot,
};
use serde_json::{json, Map, Value};
use tauri::AppHandle;

const VERSION: u64 = 1;
const MAX_BYTES: usize = 8 * 1024;
pub(crate) const CENTER_LIMIT: i64 = 100_000;

/// One panel's remembered geometry (logical px). `center_x` is `None` while docked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct StoredPanel {
    pub width: u32,
    pub height: u32,
    pub center_x: Option<i64>,
}

fn invalid(message: &str) -> IpcError {
    IpcError::invalid(message.to_string())
}

fn panel_entry(label: &str, entry: &Value) -> Result<StoredPanel, IpcError> {
    let Some(bounds) = bounds_for(label) else {
        return Err(invalid("Panel geometry names an unknown panel"));
    };
    let Some(object) = entry.as_object() else {
        return Err(invalid("Panel geometry entry must be an object"));
    };
    if object
        .keys()
        .any(|key| !matches!(key.as_str(), "width" | "height" | "centerX"))
    {
        return Err(invalid("Panel geometry entry has an unsupported key"));
    }
    let size = |key: &str, min: u32, max: u32| {
        object
            .get(key)
            .and_then(Value::as_u64)
            .and_then(|value| u32::try_from(value).ok())
            .filter(|value| (min..=max).contains(value))
    };
    let (Some(width), Some(height)) = (
        size("width", bounds.min_width, bounds.max_width),
        size("height", bounds.min_height, bounds.max_height),
    ) else {
        return Err(invalid("Panel size is outside the supported range"));
    };
    let center_x = match object.get("centerX") {
        None => None,
        Some(value) => match value.as_i64() {
            Some(center) if (-CENTER_LIMIT..=CENTER_LIMIT).contains(&center) => Some(center),
            _ => return Err(invalid("Panel center is outside the supported range")),
        },
    };
    Ok(StoredPanel {
        width,
        height,
        center_x,
    })
}

/// Exact-shape validation: reject, never clamp.
pub(crate) fn validate(value: &Value) -> Result<(), IpcError> {
    let Some(object) = value.as_object() else {
        return Err(invalid("Panel geometry must be an object"));
    };
    if object.len() != 2 || object.get("version").and_then(Value::as_u64) != Some(VERSION) {
        return Err(invalid("Unsupported panel geometry schema"));
    }
    let Some(panels) = object.get("panels").and_then(Value::as_object) else {
        return Err(invalid("Panel geometry needs a panels object"));
    };
    if serde_json::to_vec(value).map_or(usize::MAX, |bytes| bytes.len()) > MAX_BYTES {
        return Err(invalid("Panel geometry exceeds 8KiB"));
    }
    for (label, entry) in panels {
        panel_entry(label, entry)?;
    }
    Ok(())
}

/// The valid panels of a stored section value, tolerant per entry: an entry that is unknown or out of range (say
/// after a bounds change) is dropped without affecting the others. A value of the wrong top-level shape or version
/// has no panels at all. (`validate` stays strict: it is the write gate.)
fn lenient_panels(value: &Value) -> Vec<(&'static str, StoredPanel)> {
    let Some(object) = value.as_object() else {
        return Vec::new();
    };
    if object.get("version").and_then(Value::as_u64) != Some(VERSION) {
        return Vec::new();
    }
    let Some(panels) = object.get("panels").and_then(Value::as_object) else {
        return Vec::new();
    };
    panels
        .iter()
        .filter_map(|(label, entry)| {
            let label = super::bounds::canonical_label(label)?;
            Some((label, panel_entry(label, entry).ok()?))
        })
        .collect()
}

/// One panel out of a section value; `None` when the panel is absent or its own entry is invalid (other panels'
/// entries do not matter).
pub(crate) fn stored_from(value: &Value, label: &str) -> Option<StoredPanel> {
    lenient_panels(value)
        .into_iter()
        .find_map(|(name, record)| (name == label).then_some(record))
}

/// The remembered geometry of `label` from the cached snapshot. Never reads the disk, so it is safe on the UI thread.
pub(crate) fn read(app_handle: &AppHandle, label: &str) -> Option<StoredPanel> {
    let snapshot = store_for_app(app_handle).ok()?.cached_snapshot()?;
    stored_from(snapshot.panel_geometry.value.as_ref()?, label)
}

fn entry_json(record: StoredPanel) -> Value {
    let mut entry = Map::new();
    entry.insert("width".into(), json!(record.width));
    entry.insert("height".into(), json!(record.height));
    if let Some(center) = record.center_x {
        entry.insert("centerX".into(), json!(center));
    }
    Value::Object(entry)
}

/// The section value with `label` set to `record`, or `None` when the stored value already says so. The other
/// panels' valid entries are kept; invalid or unknown entries are dropped (a bad entry never wipes the good ones),
/// and an absent or wrongly shaped stored value starts from an empty document.
pub(crate) fn merged(current: &UiStateSection, label: &str, record: StoredPanel) -> Option<Value> {
    let mut panels = Map::new();
    if let Some(value) = &current.value {
        for (name, kept) in lenient_panels(value) {
            panels.insert(name.to_string(), entry_json(kept));
        }
    }
    panels.insert(label.to_string(), entry_json(record));
    let document = json!({ "version": VERSION, "panels": panels });
    (current.value.as_ref() != Some(&document)).then_some(document)
}

/// Commits one panel's geometry from Rust (no renderer grant). A lost compare-and-swap race is retried; saving the
/// stored value again is a no-op. Blocking: call off the UI thread.
pub(crate) fn commit(
    app_handle: &AppHandle,
    label: &'static str,
    record: StoredPanel,
) -> Result<(), IpcError> {
    update_section_with_retry(app_handle, UiStateSectionName::PanelGeometry, |current| {
        merged(current, label, record)
    })
}

/// The panels the older stores knew, as the section value; `None` when there is nothing to carry over.
pub(crate) fn migration_value(
    island: Option<(u32, u32)>,
    search: Option<(u32, u32)>,
    command: Option<(f64, f64)>,
) -> Option<Value> {
    let mut panels = Map::new();
    for (label, size) in [(ISLAND_PANEL_LABEL, island), (SEARCH_PANEL_LABEL, search)] {
        let Some((width, height)) = size else {
            continue;
        };
        let record = StoredPanel {
            width,
            height,
            center_x: None,
        };
        // The old validators used the same ranges; a value outside the current ones is dropped.
        if panel_entry(label, &entry_json(record)).is_ok() {
            panels.insert(label.to_string(), entry_json(record));
        }
    }
    if let (Some((width, height)), Some(bounds)) = (command, bounds_for(COMMAND_PANEL_LABEL)) {
        if width.is_finite() && height.is_finite() {
            let fit = |value: f64, min: u32, max: u32| {
                // `as` saturates, and the clamp keeps it inside the panel's range.
                (value.round() as i64).clamp(i64::from(min), i64::from(max)) as u32
            };
            let record = StoredPanel {
                width: fit(width, bounds.min_width, bounds.max_width),
                height: fit(height, bounds.min_height, bounds.max_height),
                center_x: None,
            };
            panels.insert(COMMAND_PANEL_LABEL.to_string(), entry_json(record));
        }
    }
    (!panels.is_empty()).then(|| json!({ "version": VERSION, "panels": panels }))
}

/// What the one-time migration would write for `snapshot`: nothing when the store is read-only or the section was
/// ever written (so a repeat, or a section the user already moved, is left alone).
pub(crate) fn migration_plan(
    snapshot: &UiStateSnapshot,
    command: Option<(f64, f64)>,
) -> Option<Value> {
    if snapshot.read_only || snapshot.panel_geometry.revision != 0 {
        return None;
    }
    migration_value(
        crate::ui_state::saved_island_panel_size(snapshot),
        crate::ui_state::saved_search_panel_size(snapshot),
        command,
    )
}

/// Once per startup, off the UI thread: seeds an empty `panelGeometry` section from the island, search and command
/// panel sizes saved by earlier versions. The old values stay where they are and are never written again.
pub(crate) fn migrate_once(app_handle: &AppHandle) {
    let Ok(store) = store_for_app(app_handle) else {
        return;
    };
    let Ok(snapshot) = store.snapshot() else {
        return;
    };
    if snapshot.read_only || snapshot.panel_geometry.revision != 0 {
        return;
    }
    let command = crate::settings::load_shell_settings_for_app(app_handle)
        .ok()
        .map(|settings| {
            (
                settings.ui.command_panel_width_logical,
                settings.ui.command_panel_height_logical,
            )
        });
    let Some(value) = migration_plan(&snapshot, command) else {
        return;
    };
    let Ok(_admission) = crate::graceful_exit::admit_mutation(app_handle) else {
        return;
    };
    // A failed write only means the panels open at their defaults; it is retried at the next start.
    let _ = update_section_with_retry(app_handle, UiStateSectionName::PanelGeometry, |current| {
        (current.revision == 0).then(|| value.clone())
    });
}

#[cfg(test)]
#[path = "store_tests.rs"]
mod store_tests;
