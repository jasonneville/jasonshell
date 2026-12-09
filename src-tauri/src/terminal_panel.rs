use crate::ipc::IpcError;
use serde::Deserialize;
use tauri::{AppHandle, Emitter, Manager, WebviewWindow};

use crate::panel_geometry::{self, Anchor};
use crate::shell_windows::{TERMINAL_PANEL_LABEL, TOP_BAR_LABEL};

pub const TERMINAL_PANEL_OPEN_EVENT: &str = "terminal-panel:open";
pub const TERMINAL_PANEL_CLOSED_EVENT: &str = "terminal-panel:closed";

#[derive(Clone, Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ShowTerminalPanelRequest {
    pub anchor_left: f64,
    pub anchor_width: f64,
}

/// Creates the panel on first use. Resolves once it is shown (`Ok`), or immediately when a
/// hide overtook the open. Terminal sessions are owned by Rust and outlive the window: a
/// window created later lists and reattaches them when it mounts.
#[tauri::command]
#[specta::specta]
pub async fn show_terminal_panel(
    app_handle: AppHandle,
    request: ShowTerminalPanelRequest,
) -> Result<(), IpcError> {
    // A hide that arrived after this show (IPC order) means it must not open anything.
    let Some(intent) = crate::lazy_windows::begin_intent(&app_handle, TERMINAL_PANEL_LABEL) else {
        return Ok(());
    };
    crate::lazy_windows::open_for(&app_handle, intent, move |panel| {
        place_and_show(panel, &request)
    })
    .await
    .map(|_| ())
}

/// UI thread, on the live window.
fn place_and_show(
    panel: &WebviewWindow,
    request: &ShowTerminalPanelRequest,
) -> Result<(), IpcError> {
    let app_handle = panel.app_handle();
    let geometry = panel_geometry::place(
        panel,
        Anchor::BarItem {
            left: request.anchor_left,
            width: request.anchor_width,
        },
    )?;
    panel
        .show()
        .map_err(|error| format!("Failed to show the terminal panel: {error}"))?;
    panel
        .set_focus()
        .map_err(|error| format!("Failed to focus the terminal panel: {error}"))?;
    (app_handle
        .emit_to(TERMINAL_PANEL_LABEL, TERMINAL_PANEL_OPEN_EVENT, ())
        .map_err(|error| format!("Failed to publish terminal panel open event: {error}")))
    .map_err(IpcError::from)?;
    panel_geometry::emit_placed(panel, &geometry)
}

#[tauri::command]
#[specta::specta]
pub fn hide_terminal_panel(app_handle: AppHandle) -> Result<(), IpcError> {
    crate::lazy_windows::hide_window(&app_handle, TERMINAL_PANEL_LABEL)
        .map_err(|error| format!("Failed to hide the terminal panel: {error}"))?;
    (app_handle
        .emit_to(TOP_BAR_LABEL, TERMINAL_PANEL_CLOSED_EVENT, ())
        .map_err(|error| format!("Failed to publish terminal panel closed event: {error}")))
    .map_err(IpcError::from)
}

const HISTORY_MAX_ENTRIES: usize = 500;
const HISTORY_TAIL_BYTES: u64 = 512 * 1024;

/// PSReadLine shell history for the autocomplete dropdown, newest first. Missing file or any
/// read failure yields an empty list: history is a convenience, never an error surface.
#[tauri::command]
#[specta::specta]
pub async fn read_terminal_history(window: tauri::WebviewWindow) -> Result<Vec<String>, IpcError> {
    crate::ipc::policy::authorize(&window, "read_terminal_history")?;
    let history = tauri::async_runtime::spawn_blocking(read_history_file)
        .await
        .unwrap_or_default();
    Ok(history)
}

fn history_file_path() -> Option<std::path::PathBuf> {
    let appdata = std::env::var_os("APPDATA")?;
    Some(
        std::path::PathBuf::from(appdata)
            .join("Microsoft")
            .join("Windows")
            .join("PowerShell")
            .join("PSReadLine")
            .join("ConsoleHost_history.txt"),
    )
}

fn read_history_file() -> Vec<String> {
    let Some(path) = history_file_path() else {
        return Vec::new();
    };
    read_history_tail(&path).unwrap_or_default()
}

fn read_history_tail(path: &std::path::Path) -> std::io::Result<Vec<String>> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let len = file.metadata()?.len();
    let start = len.saturating_sub(HISTORY_TAIL_BYTES);
    file.seek(SeekFrom::Start(start))?;
    let mut bytes = Vec::with_capacity((len - start) as usize);
    file.take(HISTORY_TAIL_BYTES).read_to_end(&mut bytes)?;
    let text = String::from_utf8_lossy(&bytes);
    Ok(parse_history(&text, start > 0))
}

/// Newest-first, deduped history lines. Blank lines and multi-line entries (a line ending in a
/// backtick continues onto the next) are dropped. `partial_head` drops the first, possibly cut, line.
fn parse_history(text: &str, partial_head: bool) -> Vec<String> {
    let mut lines = text.lines();
    if partial_head {
        lines.next();
    }
    let mut entries: Vec<&str> = Vec::new();
    let mut continuing = false;
    for line in lines {
        let line = line.trim_end();
        let continues = line.ends_with('`');
        if continuing || continues {
            continuing = continues;
            continue;
        }
        if !line.trim().is_empty() {
            entries.push(line);
        }
    }
    let mut seen = std::collections::HashSet::new();
    entries
        .into_iter()
        .rev()
        .filter(|line| seen.insert(*line))
        .take(HISTORY_MAX_ENTRIES)
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{parse_history, HISTORY_MAX_ENTRIES};

    #[test]
    fn history_is_newest_first_deduped_and_blank_free() {
        let text = "a\r\n\r\nb\r\n   \r\na\r\nc\r\n";
        assert_eq!(parse_history(text, false), vec!["c", "a", "b"]);
    }

    #[test]
    fn history_skips_backtick_continuation_entries() {
        let text = "one\nmulti `\n  second `\n  third\ntwo\n";
        assert_eq!(parse_history(text, false), vec!["two", "one"]);
    }

    #[test]
    fn history_drops_a_cut_first_line_only_when_partial() {
        assert_eq!(parse_history("cut\nfull\n", true), vec!["full"]);
        assert_eq!(parse_history("cut\nfull\n", false), vec!["full", "cut"]);
    }

    #[test]
    fn history_is_capped_and_handles_empty() {
        assert!(parse_history("", false).is_empty());
        let text: String = (0..HISTORY_MAX_ENTRIES + 50)
            .map(|i| format!("cmd {i}\n"))
            .collect();
        let out = parse_history(&text, false);
        assert_eq!(out.len(), HISTORY_MAX_ENTRIES);
        assert_eq!(out[0], format!("cmd {}", HISTORY_MAX_ENTRIES + 49));
    }
}
