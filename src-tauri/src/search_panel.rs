use crate::ipc::IpcError;
use crate::shell_windows::{
    search_panel_shadow, SearchPanelBackdrop, SEARCH_PANEL_HEIGHT_LOGICAL, SEARCH_PANEL_LABEL,
    SEARCH_PANEL_WIDTH_LOGICAL, TOP_BAR_LABEL,
};
use crate::surface_hide::{request_hide, Outcome, Reason};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fmt;
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, WebviewWindow};

const SEARCH_PANEL_UPDATE_EVENT: &str = "search-panel:update";
pub const SEARCH_PANEL_SELECTION_EVENT: &str = "search-panel:selection";
pub const SEARCH_PANEL_INTERACTION_EVENT: &str = "search-panel:interaction";
pub const SEARCH_PANEL_CLOSED_EVENT: &str = "search-panel:closed";
const SEARCH_PANEL_MARGIN_PHYSICAL: i32 = 0;
const SEARCH_PANEL_EDGE_PADDING_PHYSICAL: i32 = 8;
const CENTERED_SEARCH_WIDTH_LOGICAL: f64 = 720.0;
const CENTERED_SEARCH_HEIGHT_LOGICAL: f64 = 560.0;
const CENTERED_SEARCH_MIN_WIDTH_LOGICAL: f64 = 420.0;
const CENTERED_SEARCH_MIN_HEIGHT_LOGICAL: f64 = 320.0;
const CENTERED_SEARCH_MAX_WIDTH_LOGICAL: f64 = 1_200.0;
const CENTERED_SEARCH_MAX_HEIGHT_LOGICAL: f64 = 900.0;

#[derive(Clone, Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ShowSearchPanelRequest {
    pub anchor_left: f64,
    pub anchor_width: f64,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct CenteredSearchPanelRequest {
    pub width: f64,
    pub height: f64,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ResizeSearchPanelRequest {
    pub width: f64,
    pub height: f64,
    /// True once, at pointer up, with the final size: Rust then saves it as the remembered panel size.
    /// Intermediate drag sizes resize the window only.
    #[serde(default)]
    pub commit: bool,
}

/// The panel is gone (hidden or focus lost): the rows, the pending confirmation and the remembered
/// previous window all end with it, so nothing can be resolved against a closed panel. Clipboard rows do
/// not stay in the stored payload a reopened panel would fetch.
pub fn search_panel_hidden(app_handle: &AppHandle) {
    crate::search::actions::retire_registry_for_hide();
    drop_clipboard_payload(app_handle);
    #[cfg(target_os = "windows")]
    crate::window_snap::clear_previous_window();
}

/// Clipboard history just lost its data (disabled, session lock, exit): the previews it produced go too.
/// The stored payload loses them, the panel receives an empty update and, when it showed any, is hidden
/// and the top bar told so its own copy of the rows is dropped as well.
pub(crate) fn purge_clipboard_rows(app_handle: &AppHandle) {
    let Some(state) = app_handle.try_state::<Mutex<SearchPanelRuntimeState>>() else {
        return;
    };
    let stored = take_clipboard_rows(&state);
    let panel = app_handle.get_webview_window(SEARCH_PANEL_LABEL);
    let visible = panel
        .as_ref()
        .is_some_and(|panel| panel.is_visible().unwrap_or(false));
    // A visible panel may show clipboard rows even when the stored payload no longer has them (a later
    // publish replaced it): it is emptied and hidden regardless.
    let emptied = stored.or_else(|| {
        let guard = state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        visible
            .then(|| emptied_payload(guard.latest_payload.as_ref()?))
            .flatten()
    });
    if emptied.is_none() && !visible {
        return;
    }
    if let Some(emptied) = emptied {
        // The panel may be gone already: the stored payload above is what matters then.
        let _ = app_handle.emit_to(SEARCH_PANEL_LABEL, SEARCH_PANEL_UPDATE_EVENT, emptied);
    }
    // No exit motion: the rows must be gone from the screen when this returns. The dismissal's own
    // cleanup runs even when the window cannot be hidden, as it always did.
    let _ = request_hide(
        app_handle,
        SEARCH_PANEL_LABEL,
        Reason::SessionLock,
        |app| {
            let _ = search_panel_closed(app);
        },
        |_| {},
    );
}

/// Exit: the stored payload loses its clipboard rows. Nothing is emitted or shown at this point.
pub(crate) fn drop_clipboard_payload(app_handle: &AppHandle) {
    if let Some(state) = app_handle.try_state::<Mutex<SearchPanelRuntimeState>>() {
        let _ = take_clipboard_rows(&state);
    }
}

/// Removes clipboard rows whose entry is gone (history cleared, disabled or exiting) from a payload about to
/// be published, so a search that started before a purge cannot show previews afterwards. Nothing is
/// selected when a row was removed.
fn drop_dead_clipboard_rows(payload: &mut Value, is_live: impl Fn(&str) -> bool) {
    let Some(rows) = payload.get_mut("results").and_then(Value::as_array_mut) else {
        return;
    };
    let before = rows.len();
    rows.retain(|row| {
        let clipboard = row.get("kind").and_then(Value::as_str) == Some("clipboard")
            || row.get("providerId").and_then(Value::as_str) == Some("clipboard");
        !clipboard || row.get("id").and_then(Value::as_str).is_some_and(&is_live)
    });
    if rows.len() != before {
        if let Some(fields) = payload.as_object_mut() {
            fields.insert("selectedIndex".into(), Value::from(-1));
        }
    }
}

/// The same payload with no rows, or `None` when it holds no clipboard row. Everything but the rows and
/// what describes them (selection, status, phase) is kept, so the panel accepts it as the final state of
/// the search it already shows.
fn payload_without_clipboard_rows(payload: &Value) -> Option<Value> {
    let is_clipboard = |row: &Value| {
        row.get("kind").and_then(Value::as_str) == Some("clipboard")
            || row.get("providerId").and_then(Value::as_str) == Some("clipboard")
    };
    if !payload.get("results")?.as_array()?.iter().any(is_clipboard) {
        return None;
    }
    emptied_payload(payload)
}

/// The payload with no rows and nothing selected.
fn emptied_payload(payload: &Value) -> Option<Value> {
    let mut emptied = payload.clone();
    let fields = emptied.as_object_mut()?;
    fields.insert("results".into(), Value::Array(Vec::new()));
    fields.insert("selectedIndex".into(), Value::from(-1));
    fields.insert(
        "statusMessage".into(),
        Value::from("Clipboard history was cleared"),
    );
    fields.insert("phase".into(), Value::from("complete"));
    Some(emptied)
}

/// Replaces the stored payload with its emptied form when it holds clipboard rows, and returns it.
fn take_clipboard_rows(state: &Mutex<SearchPanelRuntimeState>) -> Option<Value> {
    let mut guard = state
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let emptied = payload_without_clipboard_rows(guard.latest_payload.as_ref()?)?;
    guard.latest_payload = Some(emptied.clone());
    Some(emptied)
}

/// Remembers the foreground window before the panel takes focus, unless the panel is already open and
/// still holds one. A dismissal clears the remembered window at the request, so a reopen during the exit
/// motion (the panel is still natively visible) captures again. Our own windows are never captured.
fn remember_previous_window(panel: &WebviewWindow) {
    #[cfg(target_os = "windows")]
    if !panel.is_visible().unwrap_or(false) || crate::window_snap::previous_window().is_none() {
        crate::window_snap::capture_previous_window();
    }
    #[cfg(not(target_os = "windows"))]
    let _ = panel;
}

/// Maximum results in one published payload (the renderer shows at most 100).
const MAX_PANEL_RESULTS: usize = 200;
/// Hard cap for one serialized payload (result icons are data URLs).
const MAX_PANEL_PAYLOAD_BYTES: usize = 4 * 1024 * 1024;
const MAX_PANEL_TEXT_CHARS: usize = 4096;

#[derive(Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SearchPanelResult {
    pub id: String,
    pub provider_id: Option<String>,
    pub kind: String,
    pub title: String,
    pub subtitle: String,
    pub terms: String,
    pub priority: f64,
    pub score: Option<f64>,
    pub icon_url: Option<String>,
    pub path: Option<String>,
    pub url: Option<String>,
    pub action_id: Option<String>,
    pub action_args: Option<Vec<String>>,
    pub copy_text: Option<String>,
    pub auto_complete_text: Option<String>,
    pub title_highlight_data: Option<Vec<u32>>,
    pub subtitle_highlight_data: Option<Vec<u32>>,
    pub record_key: Option<String>,
    pub match_reason: Option<String>,
    pub run_count: Option<f64>,
    pub top_most: Option<bool>,
    pub provider_health: Option<String>,
    /// Per-scope reserve row (ACC-07): ranked below the global top N.
    pub reserve: Option<bool>,
}

impl SearchPanelResult {
    fn is_clipboard(&self) -> bool {
        self.kind == "clipboard" || self.provider_id.as_deref() == Some("clipboard")
    }
}

impl fmt::Debug for SearchPanelResult {
    /// A clipboard row's title is a preview of what was copied: it never reaches a log line or an assertion
    /// message. Icons are large data URLs and are left out of every row.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut shown = f.debug_struct("SearchPanelResult");
        shown
            .field("id", &self.id)
            .field("provider_id", &self.provider_id)
            .field("kind", &self.kind);
        if self.is_clipboard() {
            return shown.field("text", &"<redacted>").finish_non_exhaustive();
        }
        shown
            .field("title", &self.title)
            .field("subtitle", &self.subtitle)
            .field("path", &self.path)
            .field("url", &self.url)
            .field("record_key", &self.record_key)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum SearchPanelPresentation {
    Anchored,
    Centered,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum SearchPanelPhase {
    Typing,
    Local,
    Provider,
    Complete,
    Error,
}

/// Search results published by the top bar for the search panel to render.
#[derive(Clone, Debug, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SearchPanelPayload {
    pub query: String,
    pub results: Vec<SearchPanelResult>,
    /// Index into `results`; `-1` means no row is selected.
    pub selected_index: i32,
    pub status_message: String,
    pub presentation: Option<SearchPanelPresentation>,
    pub phase: Option<SearchPanelPhase>,
    /// Monotonic publish counter; a safe integer, so it travels as a JS number.
    #[specta(type = Option<f64>)]
    pub sequence: Option<u64>,
}

impl SearchPanelPayload {
    /// Size and shape bounds; the renderer is untrusted input for this command.
    pub fn validate(&self) -> Result<(), IpcError> {
        if self.results.len() > MAX_PANEL_RESULTS {
            return Err(IpcError::invalid("Too many search results"));
        }
        if self.query.chars().count() > MAX_PANEL_TEXT_CHARS
            || self.status_message.chars().count() > MAX_PANEL_TEXT_CHARS
        {
            return Err(IpcError::invalid("Search text is too long"));
        }
        if self.selected_index < -1 {
            return Err(IpcError::invalid("Search selection is out of range"));
        }
        let size = serde_json::to_vec(self)
            .map_err(|_| IpcError::invalid("Search payload is not serializable"))?
            .len();
        if size > MAX_PANEL_PAYLOAD_BYTES {
            return Err(IpcError::invalid("Search payload is too large"));
        }
        Ok(())
    }
}

#[derive(Default)]
pub struct SearchPanelRuntimeState {
    latest_payload: Option<Value>,
    latest_payload_sequence: u64,
    latest_payload_query: Option<String>,
    latest_payload_phase_rank: u8,
}

#[tauri::command]
#[specta::specta]
pub fn show_search_panel(
    app_handle: AppHandle,
    request: ShowSearchPanelRequest,
) -> Result<(), IpcError> {
    let panel = app_handle
        .get_webview_window(SEARCH_PANEL_LABEL)
        .ok_or_else(|| "Search panel window is unavailable".to_string())?;
    // A newer show supersedes an exit that is still playing.
    crate::surface_hide::cancel(&app_handle, SEARCH_PANEL_LABEL);
    let top_bar = app_handle
        .get_webview_window(TOP_BAR_LABEL)
        .ok_or_else(|| "Top bar window is unavailable".to_string())?;

    let scale_factor = top_bar
        .scale_factor()
        .map_err(|error| format!("Failed to read the top bar scale factor: {error}"))?;
    let top_position = top_bar
        .outer_position()
        .map_err(|error| format!("Failed to read the top bar position: {error}"))?;
    let top_size = top_bar
        .outer_size()
        .map_err(|error| format!("Failed to read the top bar size: {error}"))?;
    let panel_width = (SEARCH_PANEL_WIDTH_LOGICAL * scale_factor).round() as i32;
    let panel_height = (SEARCH_PANEL_HEIGHT_LOGICAL * scale_factor).round() as u32;
    let panel_x = anchored_panel_x(
        top_position.x,
        top_size.width as i32,
        request.anchor_left,
        request.anchor_width,
        panel_width,
        scale_factor,
    );
    let panel_y = top_position.y + top_size.height as i32 + SEARCH_PANEL_MARGIN_PHYSICAL;

    remember_previous_window(&panel);
    sync_search_panel_shadow(&app_handle, &panel, true);
    panel
        .set_size(PhysicalSize::new(panel_width as u32, panel_height))
        .map_err(|error| format!("Failed to size the search panel: {error}"))?;
    panel
        .set_position(PhysicalPosition::new(panel_x, panel_y))
        .map_err(|error| format!("Failed to position the search panel: {error}"))?;
    let was_visible = panel.is_visible().unwrap_or(false);
    panel
        .show()
        .map_err(|error| format!("Failed to show the search panel: {error}"))?;
    crate::surface_hide::announce_shown(&app_handle, SEARCH_PANEL_LABEL, was_visible);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn show_centered_search_panel(
    app_handle: AppHandle,
    request: CenteredSearchPanelRequest,
) -> Result<(), IpcError> {
    let panel = app_handle
        .get_webview_window(SEARCH_PANEL_LABEL)
        .ok_or_else(|| "Search panel window is unavailable".to_string())?;
    // A newer show supersedes an exit that is still playing.
    crate::surface_hide::cancel(&app_handle, SEARCH_PANEL_LABEL);
    let top_bar = app_handle
        .get_webview_window(TOP_BAR_LABEL)
        .ok_or_else(|| "Top bar window is unavailable".to_string())?;
    let monitor = top_bar
        .current_monitor()
        .map_err(|error| format!("Failed to read search monitor: {error}"))?
        .ok_or_else(|| "Search monitor is unavailable".to_string())?;
    let scale_factor = top_bar
        .scale_factor()
        .map_err(|error| format!("Failed to read the top bar scale factor: {error}"))?;
    let logical_size = bounded_centered_search_size(request);
    let width = (logical_size.width * scale_factor).round() as u32;
    let height = (logical_size.height * scale_factor).round() as u32;
    let monitor_position = monitor.position();
    let monitor_size = monitor.size();
    let (x, y) = centered_search_panel_position(
        monitor_position.x,
        monitor_position.y,
        monitor_size.width,
        monitor_size.height,
        width,
        height,
    );

    remember_previous_window(&panel);
    sync_search_panel_shadow(&app_handle, &panel, false);
    panel
        .set_size(PhysicalSize::new(width, height))
        .map_err(|error| format!("Failed to size centered search panel: {error}"))?;
    panel
        .set_position(PhysicalPosition::new(x, y))
        .map_err(|error| format!("Failed to position centered search panel: {error}"))?;
    let was_visible = panel.is_visible().unwrap_or(false);
    panel
        .show()
        .map_err(|error| format!("Failed to show centered search panel: {error}"))?;
    crate::surface_hide::announce_shown(&app_handle, SEARCH_PANEL_LABEL, was_visible);
    (panel
        .set_focus()
        .map_err(|error| format!("Failed to focus centered search panel: {error}")))
    .map_err(IpcError::from)
}

#[tauri::command]
#[specta::specta]
pub fn resize_search_panel(
    app_handle: AppHandle,
    request: ResizeSearchPanelRequest,
) -> Result<(), IpcError> {
    let panel = app_handle
        .get_webview_window(SEARCH_PANEL_LABEL)
        .ok_or_else(|| "Search panel window is unavailable".to_string())?;
    let scale_factor = panel
        .scale_factor()
        .map_err(|error| format!("Failed to read the search panel scale factor: {error}"))?;
    let commit = request.commit;
    let request = CenteredSearchPanelRequest {
        width: request.width,
        height: request.height,
    };
    let logical_size = bounded_centered_search_size(request);
    panel
        .set_size(PhysicalSize::new(
            (logical_size.width * scale_factor).round() as u32,
            (logical_size.height * scale_factor).round() as u32,
        ))
        .map_err(|error| format!("Failed to resize search panel: {error}"))?;
    if commit {
        commit_panel_size(&app_handle, logical_size)?;
    }
    Ok(())
}

/// The panel cannot save UI state itself (no grant), so Rust saves the final size: off the UI thread,
/// admitted like any mutation, and compare-and-swap retried by the store helper.
fn commit_panel_size(
    app_handle: &AppHandle,
    size: CenteredSearchPanelRequest,
) -> Result<(), IpcError> {
    let admission = crate::graceful_exit::admit_mutation(app_handle)?;
    let app = app_handle.clone();
    // `bounded_centered_search_size` already limited both to the saved range.
    let (width, height) = (size.width.round() as u32, size.height.round() as u32);
    tauri::async_runtime::spawn_blocking(move || {
        let _admission = admission;
        // A failed save only means the next open uses the previous remembered size.
        let _ = crate::ui_state::commit_search_panel_size(&app, width, height);
    });
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn hide_search_panel(
    app_handle: AppHandle,
    reason: Option<SearchHideReason>,
) -> Result<(), IpcError> {
    let reason = match reason.unwrap_or_default() {
        SearchHideReason::CloseButton => Reason::CloseButton,
        // A result was activated: the program it starts needs the foreground now, so no exit motion.
        SearchHideReason::Activation => Reason::Activation,
    };
    hide_search_panel_for(&app_handle, reason)
}

/// Why the renderer closes the search panel. Escape, the close button and the toggle play the exit;
/// activating a result (or an action that closes the panel) hides at once.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum SearchHideReason {
    #[default]
    CloseButton,
    Activation,
}

/// What a dismissal of the search panel does for the rest of the shell: its rows, confirmation and
/// remembered window end, then the top bar hears `closed`.
fn search_panel_closed(app_handle: &AppHandle) -> Result<(), String> {
    search_panel_hidden(app_handle);
    emit_search_panel_closed_to_top_bar(app_handle)
}

/// Hides the panel for `reason`: a dismissal plays the exit first, anything else hides at once.
pub(crate) fn hide_search_panel_for(
    app_handle: &AppHandle,
    reason: Reason,
) -> Result<(), IpcError> {
    match request_hide(
        app_handle,
        SEARCH_PANEL_LABEL,
        reason,
        |app| {
            let _ = search_panel_closed(app);
        },
        |_| {},
    ) {
        Outcome::Absent => Err("Search panel window is unavailable".to_string().into()),
        Outcome::Done | Outcome::Closing => Ok(()),
        Outcome::Failed(error) => Err(format!("Failed to hide the search panel: {error}").into()),
    }
}

pub fn emit_search_panel_closed_to_top_bar(app_handle: &AppHandle) -> Result<(), String> {
    app_handle
        .emit_to(TOP_BAR_LABEL, SEARCH_PANEL_CLOSED_EVENT, ())
        .map_err(|error| format!("Failed to publish search panel closed event: {error}"))
}

#[tauri::command]
#[specta::specta]
pub async fn publish_search_panel(
    window: WebviewWindow,
    app_handle: AppHandle,
    payload: SearchPanelPayload,
) -> Result<(), IpcError> {
    crate::ipc::policy::authorize(&window, "publish_search_panel")?;
    payload.validate()?;
    // Serializing, the clipboard liveness probe and the state lock stay off the runtime thread.
    crate::ipc::blocking::run_blocking_ipc("publish_search_panel", move || {
        let state = app_handle.state::<Mutex<SearchPanelRuntimeState>>();
        let mut payload = serde_json::to_value(&payload)
            .map_err(|_| IpcError::invalid("Search payload is not serializable"))?;
        drop_dead_clipboard_rows(&mut payload, crate::clipboard_history::row_is_live);
        if !store_search_panel_payload(&state, payload.clone()) {
            return Ok(());
        }
        let _panel = app_handle
            .get_webview_window(SEARCH_PANEL_LABEL)
            .ok_or_else(|| "Search panel window is unavailable".to_string())?;
        (app_handle
            .emit_to(SEARCH_PANEL_LABEL, SEARCH_PANEL_UPDATE_EVENT, payload)
            .map_err(|error| format!("Failed to publish search panel results: {error}")))
        .map_err(IpcError::from)
    })
    .await
}

/// Selection-only change: which row of the payload published under `sequence` is selected.
#[derive(Clone, Debug, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SearchPanelSelection {
    /// The publish counter of the payload this selection belongs to; a safe integer.
    #[specta(type = f64)]
    pub sequence: u64,
    pub index: i32,
    /// Identity of the selected row, so the panel never selects a different row after a reorder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub record_key: Option<String>,
}

/// Arrow keys and pointer selection move only the highlight: this sends the tiny event instead of a full
/// republish. The stored payload follows (when it is the same publish), so the polling fallback agrees.
#[tauri::command]
#[specta::specta]
pub async fn publish_search_panel_selection(
    window: WebviewWindow,
    app_handle: AppHandle,
    selection: SearchPanelSelection,
) -> Result<(), IpcError> {
    crate::ipc::policy::authorize(&window, "publish_search_panel_selection")?;
    if selection.index < -1 {
        return Err(IpcError::invalid("Search selection is out of range"));
    }
    if selection
        .record_key
        .as_ref()
        .is_some_and(|key| key.chars().count() > MAX_PANEL_TEXT_CHARS)
    {
        return Err(IpcError::invalid("Search selection key is too long"));
    }
    crate::ipc::blocking::run_blocking_ipc("publish_search_panel_selection", move || {
        let state = app_handle.state::<Mutex<SearchPanelRuntimeState>>();
        apply_selection_to_stored_payload(&state, &selection);
        crate::ipc::emit::to_label(
            &app_handle,
            SEARCH_PANEL_LABEL,
            SEARCH_PANEL_SELECTION_EVENT,
            selection,
        )
        .map_err(|error| {
            IpcError::from(format!("Failed to publish search panel selection: {error}"))
        })
    })
    .await
}

/// Updates `selectedIndex` of the stored payload when the selection belongs to it and names a real row.
fn apply_selection_to_stored_payload(
    state: &Mutex<SearchPanelRuntimeState>,
    selection: &SearchPanelSelection,
) -> bool {
    let mut guard = state
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(payload) = guard.latest_payload.as_mut() else {
        return false;
    };
    if search_panel_payload_sequence(payload) != Some(selection.sequence) {
        return false;
    }
    let Some(rows) = payload.get("results").and_then(Value::as_array) else {
        return false;
    };
    if selection.index >= 0 {
        let Some(row) = rows.get(selection.index as usize) else {
            return false;
        };
        if let Some(key) = &selection.record_key {
            if row.get("recordKey").and_then(Value::as_str) != Some(key.as_str()) {
                return false;
            }
        }
    }
    match payload.as_object_mut() {
        Some(fields) => {
            fields.insert("selectedIndex".into(), Value::from(selection.index));
            true
        }
        None => false,
    }
}

#[tauri::command]
#[specta::specta]
pub fn get_search_panel_payload(
    window: WebviewWindow,
    state: tauri::State<'_, Mutex<SearchPanelRuntimeState>>,
) -> Result<Option<SearchPanelPayload>, IpcError> {
    crate::ipc::policy::authorize(&window, "get_search_panel_payload")?;
    latest_search_panel_payload(&state)
        .map(|value| {
            serde_json::from_value(value)
                .map_err(|_| IpcError::internal("Stored search payload is malformed"))
        })
        .transpose()
}

const MAX_COPY_SEARCH_TEXT_CHARS: usize = 4096;

pub(crate) fn validate_copy_search_text(text: &str) -> Result<(), String> {
    if text.is_empty() {
        return Err("There is no text to copy".to_string());
    }
    if text.chars().count() > MAX_COPY_SEARCH_TEXT_CHARS {
        return Err("Text is too long to copy".to_string());
    }
    if text.contains('\0') {
        return Err("Text contains characters that cannot be copied".to_string());
    }
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn copy_search_text(window: WebviewWindow, text: String) -> Result<(), IpcError> {
    crate::ipc::policy::authorize(&window, "copy_search_text")?;
    validate_copy_search_text(&text)?;
    (crate::ipc::blocking::run_blocking("copy_search_text", move || {
        crate::speech_clipboard::write_unicode_text(&text)
            .map_err(|error| format!("Could not copy to the clipboard ({})", error.code()))
    })
    .await)
        .map_err(IpcError::from)
}

#[tauri::command]
#[specta::specta]
pub async fn open_search_url(window: WebviewWindow, url: String) -> Result<(), IpcError> {
    crate::ipc::policy::authorize(&window, "open_search_url")?;
    let url = crate::search::providers::web::validate_search_open_url(&url)?;
    // ShellExecute may load COM protocol handlers or show a prompt: it gets its
    // own bounded interactive STA thread, never the shared short-job worker.
    (crate::ipc::blocking::run_blocking("open_search_url", move || {
        crate::ipc::workers::run_interactive_blocking("open_search_url", move || {
            open_url_native(&url)
        })
    })
    .await)
        .map_err(IpcError::from)
}

/// The same launch `open_search_url` performs, for a caller that already runs on a blocking worker.
pub(crate) fn open_search_url_blocking(url: String) -> Result<(), String> {
    crate::ipc::workers::run_interactive_blocking("open_search_url", move || open_url_native(&url))
}

#[cfg(target_os = "windows")]
fn open_url_native(url: &str) -> Result<(), String> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    struct ComGuard(bool);
    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.0 {
                // SAFETY: balances the successful CoInitializeEx on this same thread.
                unsafe { CoUninitialize() }
            }
        }
    }

    let url_wide = url.encode_utf16().chain([0]).collect::<Vec<_>>();
    // SAFETY: the shell may use COM protocol handlers; an already-initialized pool thread is left
    // alone. `url_wide` is NUL-terminated and outlives the call, which does not retain it.
    let result = unsafe {
        let _com = ComGuard(CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok());
        ShellExecuteW(
            Some(HWND::default()),
            None,
            PCWSTR(url_wide.as_ptr()),
            None,
            None,
            SW_SHOWNORMAL,
        )
    };
    let code = result.0 as isize;
    if code <= 32 {
        return Err(format!("Could not open the URL (code {code})"));
    }
    Ok(())
}

#[cfg(not(target_os = "windows"))]
fn open_url_native(_url: &str) -> Result<(), String> {
    Err("Opening URLs is only supported on Windows".to_string())
}

fn store_search_panel_payload(state: &Mutex<SearchPanelRuntimeState>, payload: Value) -> bool {
    let mut guard = state
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(sequence) = search_panel_payload_sequence(&payload) {
        let query = search_panel_payload_query(&payload);
        let phase_rank = search_panel_payload_phase_rank(&payload);
        if sequence < guard.latest_payload_sequence {
            return false;
        }
        if sequence == guard.latest_payload_sequence {
            if query.as_deref() != guard.latest_payload_query.as_deref() {
                return false;
            }
            if phase_rank < guard.latest_payload_phase_rank {
                return false;
            }
        }
        guard.latest_payload_sequence = sequence;
        guard.latest_payload_query = query;
        guard.latest_payload_phase_rank = phase_rank;
    }
    guard.latest_payload = Some(payload);
    true
}

fn latest_search_panel_payload(state: &Mutex<SearchPanelRuntimeState>) -> Option<Value> {
    state
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .latest_payload
        .clone()
}

fn search_panel_payload_sequence(payload: &Value) -> Option<u64> {
    payload.get("sequence").and_then(Value::as_u64)
}

fn search_panel_payload_query(payload: &Value) -> Option<String> {
    payload
        .get("query")
        .and_then(Value::as_str)
        .map(|query| query.trim().to_string())
}

fn search_panel_payload_phase_rank(payload: &Value) -> u8 {
    match payload.get("phase").and_then(Value::as_str) {
        Some("typing") => 0,
        Some("local") => 1,
        Some("provider") => 2,
        Some("error") => 2,
        Some("complete") => 3,
        _ => 3,
    }
}

fn centered_search_panel_position(
    monitor_x: i32,
    monitor_y: i32,
    monitor_width: u32,
    monitor_height: u32,
    panel_width: u32,
    panel_height: u32,
) -> (i32, i32) {
    let x_offset = monitor_width.saturating_sub(panel_width) / 2;
    // Anchor the query region, not the full panel's center, near the eye line.
    let y_offset = ((u64::from(monitor_height) * 25) / 100)
        .min(u64::from(monitor_height.saturating_sub(panel_height)));
    let x = (i64::from(monitor_x) + i64::from(x_offset))
        .clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
    let y = (i64::from(monitor_y) + y_offset as i64).clamp(i64::from(i32::MIN), i64::from(i32::MAX))
        as i32;
    (x, y)
}

fn bounded_centered_search_size(request: CenteredSearchPanelRequest) -> CenteredSearchPanelRequest {
    CenteredSearchPanelRequest {
        width: bounded_centered_dimension(
            request.width,
            CENTERED_SEARCH_MIN_WIDTH_LOGICAL,
            CENTERED_SEARCH_MAX_WIDTH_LOGICAL,
            CENTERED_SEARCH_WIDTH_LOGICAL,
        ),
        height: bounded_centered_dimension(
            request.height,
            CENTERED_SEARCH_MIN_HEIGHT_LOGICAL,
            CENTERED_SEARCH_MAX_HEIGHT_LOGICAL,
            CENTERED_SEARCH_HEIGHT_LOGICAL,
        ),
    }
}

fn bounded_centered_dimension(value: f64, min: f64, max: f64, default: f64) -> f64 {
    if value.is_finite() {
        value.clamp(min, max)
    } else {
        default
    }
}

/// Docked search drops the native shadow; centered search keeps it (see [`search_panel_shadow`]).
/// Cosmetic, so a failure leaves the previous shadow rather than failing the show.
fn sync_search_panel_shadow(app_handle: &AppHandle, panel: &WebviewWindow, docked: bool) {
    let backdrop_capable = app_handle
        .try_state::<SearchPanelBackdrop>()
        .is_some_and(|state| state.0.transparent);
    let _ = panel.set_shadow(search_panel_shadow(backdrop_capable, docked));
}

fn anchored_panel_x(
    host_x: i32,
    host_width: i32,
    anchor_left: f64,
    anchor_width: f64,
    panel_width: i32,
    scale_factor: f64,
) -> i32 {
    let anchor_right = host_x + ((anchor_left + anchor_width) * scale_factor).round() as i32;
    let min_x = host_x + SEARCH_PANEL_EDGE_PADDING_PHYSICAL;
    let max_x = host_x + host_width - panel_width - SEARCH_PANEL_EDGE_PADDING_PHYSICAL;
    (anchor_right - panel_width).clamp(min_x, max_x.max(min_x))
}

#[cfg(test)]
mod centered_placement_tests {
    use super::centered_search_panel_position;

    #[test]
    fn default_query_region_starts_near_eye_line_not_at_panel_center() {
        let position = centered_search_panel_position(0, 0, 1_920, 1_080, 720, 560);
        assert_eq!(position, (600, 270));
        assert_eq!(position.1 + 560, 830);
    }

    #[test]
    fn varied_monitor_sizes_keep_query_near_25_percent_or_clamp_bottom() {
        for (width, height, expected) in [
            (1_366, 768, (323, 192)),
            (2_560, 1_440, (920, 360)),
            (3_840, 2_160, (1_560, 540)),
            (1_001, 1_001, (140, 250)),
        ] {
            assert_eq!(
                centered_search_panel_position(0, 0, width, height, 720, 560),
                expected,
                "monitor {width}x{height}"
            );
        }
    }

    #[test]
    fn monitor_origin_translates_position_including_negative_coordinates() {
        assert_eq!(
            centered_search_panel_position(-1_920, -1_080, 1_920, 1_080, 720, 560),
            (-1_320, -810)
        );
        assert_eq!(
            centered_search_panel_position(120, 80, 1_920, 1_080, 720, 560),
            (720, 350)
        );
    }

    #[test]
    fn placement_uses_dpi_scaled_physical_panel_dimensions() {
        // The command converts logical 720x560 before calling this helper.
        assert_eq!(
            centered_search_panel_position(0, 0, 1_920, 1_080, 900, 700),
            (510, 270)
        );
        assert_eq!(
            centered_search_panel_position(0, 0, 3_840, 2_160, 1_080, 840),
            (1_380, 540)
        );
    }

    #[test]
    fn reopened_resized_panel_keeps_query_anchor_unless_bottom_clamped() {
        assert_eq!(
            centered_search_panel_position(0, 0, 1_920, 1_080, 420, 320),
            (750, 270)
        );
        assert_eq!(
            centered_search_panel_position(0, 0, 1_920, 1_080, 1_000, 900),
            (460, 180)
        );
        assert_eq!(
            centered_search_panel_position(0, 0, 1_001, 1_001, 420, 320),
            (290, 250)
        );
    }

    #[test]
    fn equal_or_oversized_panel_anchors_to_monitor_origin_without_resizing() {
        for (panel_width, panel_height) in [(800, 600), (1_200, 900)] {
            assert_eq!(
                centered_search_panel_position(-800, 40, 800, 600, panel_width, panel_height),
                (-800, 40)
            );
        }
        assert_eq!(centered_search_panel_position(0, 0, 0, 0, 720, 560), (0, 0));
    }

    #[test]
    fn fitting_panel_stays_inside_monitor_and_horizontal_center_is_unchanged() {
        for monitor_height in [600, 768, 1_080, 1_440, 2_160] {
            for panel_height in [320, 560, 900] {
                let (x, y) = centered_search_panel_position(
                    -1_920,
                    -100,
                    1_920,
                    monitor_height,
                    720,
                    panel_height,
                );
                assert_eq!(x, -1_320);
                assert!(y >= -100);
                if panel_height <= monitor_height {
                    assert!(
                        i64::from(y) + i64::from(panel_height) <= -100 + i64::from(monitor_height)
                    );
                } else {
                    assert_eq!(y, -100);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::SearchPanelPayload;
    use super::{
        anchored_panel_x, bounded_centered_search_size, latest_search_panel_payload,
        store_search_panel_payload, CenteredSearchPanelRequest, SearchPanelRuntimeState,
        CENTERED_SEARCH_HEIGHT_LOGICAL, CENTERED_SEARCH_WIDTH_LOGICAL,
    };
    use crate::shell_windows::{SEARCH_PANEL_HEIGHT_LOGICAL, SEARCH_PANEL_WIDTH_LOGICAL};
    use serde_json::json;
    use std::sync::Mutex;

    #[test]
    fn panel_payload_accepts_no_selection_and_rejects_lower_indexes() {
        let payload = |index: i64| {
            serde_json::from_value::<SearchPanelPayload>(json!({
                "query": "q", "results": [], "selectedIndex": index,
                "statusMessage": "", "presentation": null, "phase": "complete", "sequence": 1
            }))
            .expect("renderer payload deserializes")
        };
        assert!(payload(-1).validate().is_ok());
        assert!(payload(0).validate().is_ok());
        assert!(payload(-2).validate().is_err());
    }

    #[test]
    fn anchors_panel_to_search_control_right_edge() {
        assert_eq!(anchored_panel_x(0, 1_920, 1_600.0, 260.0, 420, 1.0), 1_440);
    }

    #[test]
    fn clamps_panel_inside_host_edges() {
        assert_eq!(anchored_panel_x(0, 500, 20.0, 100.0, 420, 1.0), 8);
        assert_eq!(anchored_panel_x(0, 500, 470.0, 40.0, 420, 1.0), 72);
    }

    #[test]
    fn centered_search_uses_larger_keyboard_launcher_size() {
        assert_eq!(SEARCH_PANEL_WIDTH_LOGICAL, 420.0);
        assert_eq!(SEARCH_PANEL_HEIGHT_LOGICAL, 320.0);
        assert_eq!(CENTERED_SEARCH_WIDTH_LOGICAL, 720.0);
        assert_eq!(CENTERED_SEARCH_HEIGHT_LOGICAL, 560.0);
    }

    #[test]
    fn centered_search_resize_clamps_to_supported_bounds() {
        assert_eq!(
            bounded_centered_search_size(CenteredSearchPanelRequest {
                width: 12.0,
                height: 9_999.0,
            })
            .width,
            420.0
        );
        assert_eq!(
            bounded_centered_search_size(CenteredSearchPanelRequest {
                width: 12.0,
                height: 9_999.0,
            })
            .height,
            900.0
        );
        assert_eq!(
            bounded_centered_search_size(CenteredSearchPanelRequest {
                width: f64::NAN,
                height: f64::INFINITY,
            }),
            CenteredSearchPanelRequest {
                width: CENTERED_SEARCH_WIDTH_LOGICAL,
                height: CENTERED_SEARCH_HEIGHT_LOGICAL,
            }
        );
    }

    #[test]
    fn stores_latest_payload_with_visible_results_for_panel_fetch() {
        let state = Mutex::new(SearchPanelRuntimeState::default());
        let payload = json!({
            "query": "firefox",
            "results": [{
                "id": "app:C:\\Pins\\Firefox.lnk",
                "kind": "app",
                "title": "Firefox",
                "subtitle": "Pinned app",
                "terms": "firefox browser",
                "priority": 100
            }],
            "selectedIndex": 0,
            "statusMessage": "Type to search apps, windows, folders, and commands"
        });

        assert!(store_search_panel_payload(&state, payload.clone()));

        let stored = latest_search_panel_payload(&state).expect("payload should be stored");
        assert_eq!(stored["query"], "firefox");
        assert_eq!(stored["selectedIndex"], 0);
        assert_eq!(stored["results"][0]["title"], "Firefox");
    }

    #[test]
    fn rejects_stale_search_payload_sequences() {
        let state = Mutex::new(SearchPanelRuntimeState::default());
        let latest = json!({
            "query": "spotify",
            "results": [],
            "selectedIndex": 0,
            "statusMessage": "Searching",
            "phase": "local",
            "sequence": 4
        });
        let stale = json!({
            "query": "spot",
            "results": [],
            "selectedIndex": 0,
            "statusMessage": "Searching",
            "phase": "provider",
            "sequence": 3
        });

        assert!(store_search_panel_payload(&state, latest));
        assert!(!store_search_panel_payload(&state, stale));

        let stored = latest_search_panel_payload(&state).expect("payload should be stored");
        assert_eq!(stored["query"], "spotify");
        assert_eq!(stored["sequence"], 4);
    }

    #[test]
    fn rejects_same_sequence_for_different_query() {
        let state = Mutex::new(SearchPanelRuntimeState::default());
        assert!(store_search_panel_payload(
            &state,
            json!({
                "query": "spotify",
                "results": [],
                "selectedIndex": 0,
                "statusMessage": "Showing local results",
                "phase": "local",
                "sequence": 7
            })
        ));
        assert!(!store_search_panel_payload(
            &state,
            json!({
                "query": "spot",
                "results": [],
                "selectedIndex": 0,
                "statusMessage": "Showing provider results",
                "phase": "provider",
                "sequence": 7
            })
        ));
    }

    #[test]
    fn accepts_same_sequence_when_only_trailing_space_differs() {
        let state = Mutex::new(SearchPanelRuntimeState::default());
        assert!(store_search_panel_payload(
            &state,
            json!({
                "query": "spotify ",
                "results": [],
                "selectedIndex": 0,
                "statusMessage": "Searching",
                "phase": "typing",
                "sequence": 9
            })
        ));
        assert!(store_search_panel_payload(
            &state,
            json!({
                "query": "spotify",
                "results": [{
                    "id": "app:spotify",
                    "kind": "app",
                    "title": "Spotify",
                    "subtitle": "Installed app",
                    "terms": "spotify",
                    "priority": 100
                }],
                "selectedIndex": 0,
                "statusMessage": "Showing search results",
                "phase": "complete",
                "sequence": 9
            })
        ));

        let stored = latest_search_panel_payload(&state).expect("payload should be stored");
        assert_eq!(stored["query"], "spotify");
        assert_eq!(stored["results"][0]["title"], "Spotify");
    }

    #[test]
    fn rejects_phase_regression_for_same_query_and_sequence() {
        let state = Mutex::new(SearchPanelRuntimeState::default());
        assert!(store_search_panel_payload(
            &state,
            json!({
                "query": "spotify",
                "results": [],
                "selectedIndex": 0,
                "statusMessage": "Showing provider results",
                "phase": "provider",
                "sequence": 8
            })
        ));
        assert!(!store_search_panel_payload(
            &state,
            json!({
                "query": "spotify",
                "results": [],
                "selectedIndex": 0,
                "statusMessage": "Showing local results",
                "phase": "local",
                "sequence": 8
            })
        ));
    }

    #[test]
    fn allows_complete_after_recoverable_provider_error() {
        let state = Mutex::new(SearchPanelRuntimeState::default());
        assert!(store_search_panel_payload(
            &state,
            json!({
                "query": "spotify",
                "results": [],
                "selectedIndex": 0,
                "statusMessage": "Everything unavailable",
                "phase": "error",
                "sequence": 9
            })
        ));
        assert!(store_search_panel_payload(
            &state,
            json!({
                "query": "spotify",
                "results": [],
                "selectedIndex": 0,
                "statusMessage": "Showing search results",
                "phase": "complete",
                "sequence": 9
            })
        ));

        let stored = latest_search_panel_payload(&state).expect("payload should be stored");
        assert_eq!(stored["phase"], "complete");
        assert_eq!(stored["statusMessage"], "Showing search results");
    }
}

#[cfg(test)]
#[path = "search_panel_tier3c_tests.rs"]
mod tier3c_tests;

#[cfg(test)]
#[path = "search_panel_reserve_tests.rs"]
mod reserve_tests;
