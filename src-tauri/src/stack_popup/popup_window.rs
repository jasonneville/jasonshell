use crate::ipc::IpcError;
use crate::lazy_windows::Intent;
use crate::shell_windows::{STACK_POPUP_LABEL, TOP_BAR_LABEL};
use crate::stack_popup::models::{
    ShowStackPopupRequest, StackPopupLogicalSize, StackPopupRuntimeState,
};
use crate::stack_popup::paths::normalize_existing_dir;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Manager, PhysicalPosition, PhysicalSize, State, WebviewWindow};

const STACK_POPUP_WIDTH_LOGICAL: f64 = 980.0;
const STACK_POPUP_HEIGHT_RATIO: f64 = 0.35;
const STACK_POPUP_MIN_WIDTH_LOGICAL: f64 = 560.0;
const STACK_POPUP_MIN_HEIGHT_LOGICAL: f64 = 280.0;
const STACK_POPUP_GEOMETRY_SCHEMA: &str = "jasonshell.stackPopupGeometry";
const STACK_POPUP_GEOMETRY_VERSION: u32 = 1;
const STACK_POPUP_GEOMETRY_FILE: &str = "stack-popup-geometry-v1.json";
const EDGE_PADDING_PHYSICAL: i32 = 8;
const STACK_POPUP_FOCUS_LOSS_SUPPRESSION_TTL_MS: u64 = 1_000;
const STACK_POPUP_TOPMOST_RESTORE_SUPPRESSION_TTL_MS: u64 = 3_000;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct StackPopupGeometryFile {
    schema: String,
    version: u32,
    size: StackPopupLogicalSize,
}

pub(crate) async fn show_stack_popup_window(
    app_handle: AppHandle,
    request: ShowStackPopupRequest,
    intent: Intent,
) -> Result<(), String> {
    show_stack_popup_window_inner(app_handle, request, true, intent).await
}

pub(crate) async fn reopen_stack_popup_window(
    app_handle: AppHandle,
    intent: Intent,
) -> Result<(), String> {
    let request = latest_stack_popup_request(app_handle.state::<Mutex<StackPopupRuntimeState>>())
        .ok_or_else(|| "Stack popup request is unavailable".to_string())?;
    show_stack_popup_window_inner(app_handle, request, false, intent).await
}

/// The latest request is stored first, so a popup created by this open (or a later one) can
/// read it when it mounts. The window itself is created on first use.
async fn show_stack_popup_window_inner(
    app_handle: AppHandle,
    request: ShowStackPopupRequest,
    emit_open_event: bool,
    intent: Intent,
) -> Result<(), String> {
    // Canonicalizes the target folder (filesystem stats): off the async threads.
    let request = crate::ipc::blocking::run_blocking("show_stack_popup", move || {
        normalize_show_stack_popup_request(request)
    })
    .await?;
    // A hide landed during the normalization: the show is overtaken and stores nothing.
    if !intent.is_current(&app_handle) {
        return Ok(());
    }
    store_latest_request(
        &app_handle.state::<Mutex<StackPopupRuntimeState>>(),
        request.clone(),
    );
    crate::lazy_windows::open_for(&app_handle, intent, move |popup| {
        place_and_show(popup, &request, emit_open_event)
    })
    .await
    .map(|_| ())
    .map_err(String::from)
}

/// UI thread, on the live window.
fn place_and_show(
    popup: &WebviewWindow,
    request: &ShowStackPopupRequest,
    emit_open_event: bool,
) -> Result<(), IpcError> {
    let app_handle = popup.app_handle();
    let state = app_handle.state::<Mutex<StackPopupRuntimeState>>();
    let top = app_handle
        .get_webview_window(TOP_BAR_LABEL)
        .ok_or_else(|| "Top bar window is unavailable".to_string())?;
    let monitor = top
        .current_monitor()
        .map_err(|error| format!("Failed to inspect current monitor: {error}"))?
        .or_else(|| app_handle.primary_monitor().ok().flatten())
        .ok_or_else(|| "Primary monitor is unavailable".to_string())?;
    let scale_factor = monitor.scale_factor();
    let monitor_position = monitor.position();
    let monitor_size = monitor.size();
    let top_position = top
        .outer_position()
        .map_err(|error| format!("Failed to read top bar position: {error}"))?;
    let top_size = top
        .outer_size()
        .map_err(|error| format!("Failed to read top bar size: {error}"))?;

    let default_size = default_stack_popup_size(monitor_size.height, scale_factor);
    let requested_size = load_stack_popup_size(&app_handle).unwrap_or(default_size);
    let y = top_position.y + top_size.height as i32;
    let available_height = available_height_below_y(monitor_position.y, monitor_size.height, y);
    let clamped_size = clamp_stack_popup_size(
        requested_size,
        scale_factor,
        monitor_size.width,
        available_height,
    );
    let width = logical_to_physical(clamped_size.width, scale_factor);
    let height = logical_to_physical(clamped_size.height, scale_factor);
    let anchor_right = top_position.x
        + ((request.anchor_left + request.anchor_width) * scale_factor).round() as i32;
    let min_x = monitor_position.x + EDGE_PADDING_PHYSICAL;
    let max_x =
        monitor_position.x + monitor_size.width as i32 - width as i32 - EDGE_PADDING_PHYSICAL;
    let x = (anchor_right - width as i32).clamp(min_x, max_x.max(min_x));

    popup
        .set_size(PhysicalSize::new(width, height))
        .map_err(|error| format!("Failed to size the stack popup: {error}"))?;
    popup
        .set_position(PhysicalPosition::new(x, y))
        .map_err(|error| format!("Failed to position the stack popup: {error}"))?;
    popup
        .show()
        .map_err(|error| format!("Failed to show the stack popup: {error}"))?;
    popup
        .set_focus()
        .map_err(|error| format!("Failed to focus the stack popup: {error}"))?;
    restore_stack_popup_topmost_if_allowed(app_handle, &state);
    if emit_open_event {
        crate::ipc::emit::to_label(
            popup,
            popup.label(),
            crate::contracts::events::STACK_POPUP_OPEN,
            request.clone(),
        )
        .map_err(|error| format!("Failed to publish stack popup path: {error}"))
        .map_err(IpcError::from)
    } else {
        Ok(())
    }
}

pub(crate) fn hide_stack_popup_window(app_handle: AppHandle) -> Result<(), String> {
    let state = app_handle.state::<Mutex<StackPopupRuntimeState>>();
    {
        let mut guard = state.lock().expect("stack popup runtime state is poisoned");
        if guard.native_drag_active {
            return Ok(());
        }
        #[cfg(windows)]
        {
            if guard.local_drop_hiding {
                return Ok(());
            }
            guard.local_drop_hiding = true;
            guard.local_drop_generation = guard.local_drop_generation.wrapping_add(1);
            guard.native_drop = None;
        }
        guard.focus_loss_hold_count = 0;
        guard.focus_loss_suppression_expires_at_ms = None;
        guard.topmost_restore_suppression_expires_at_ms = None;
        guard.restore_focus_after_hold = false;
    }

    // A popup that was never created is already hidden; this also cancels an open in flight.
    let hidden = crate::lazy_windows::hide_window(&app_handle, STACK_POPUP_LABEL)
        .map_err(|error| format!("Failed to hide the stack popup: {error}"));
    #[cfg(windows)]
    {
        state
            .lock()
            .map_err(|_| "Stack popup state unavailable")?
            .local_drop_hiding = false;
    }
    hidden?;
    super::folder_watch::retire(&app_handle);
    // Deliver authoritative retirement to the mounted popup even when hide and
    // reopen happen too quickly for focus/document visibility observation. Absent
    // popup: harmless no-op, and the top bar below still learns it is closed.
    let popup_closed = crate::ipc::emit::to_label(
        &app_handle,
        STACK_POPUP_LABEL,
        crate::contracts::events::STACK_POPUP_CLOSED,
        (),
    )
    .map_err(|error| format!("Failed to publish stack popup retirement: {error}"));
    let top_closed = crate::ipc::emit::to_label(
        &app_handle,
        TOP_BAR_LABEL,
        crate::contracts::events::STACK_POPUP_CLOSED,
        (),
    )
    .map_err(|error| format!("Failed to publish stack popup closed state: {error}"));
    popup_closed.and(top_closed)
}

pub(crate) fn latest_stack_popup_request(
    state: State<'_, Mutex<StackPopupRuntimeState>>,
) -> Option<ShowStackPopupRequest> {
    state
        .lock()
        .expect("stack popup runtime state is poisoned")
        .latest_request
        .clone()
}

pub(crate) fn suppress_stack_popup_focus_loss(app_handle: &AppHandle) -> bool {
    let state = app_handle.state::<Mutex<StackPopupRuntimeState>>();
    suppress_stack_popup_focus_loss_for_runtime_state(&state)
}

fn suppress_stack_popup_focus_loss_for_runtime_state(
    state: &Mutex<StackPopupRuntimeState>,
) -> bool {
    let mut guard = state.lock().expect("stack popup runtime state is poisoned");
    if guard.native_drag_active {
        return true;
    }
    if let Some(expires_at) = guard.focus_loss_suppression_expires_at_ms.take() {
        if current_time_millis() <= expires_at {
            return true;
        }
    }
    if guard.focus_loss_hold_count == 0 {
        return false;
    }
    guard.restore_focus_after_hold = true;
    true
}

pub(crate) fn suppress_next_stack_popup_focus_loss(
    state: &State<'_, Mutex<StackPopupRuntimeState>>,
) {
    suppress_next_stack_popup_focus_loss_for_runtime_state(state);
}

fn suppress_next_stack_popup_focus_loss_for_runtime_state(state: &Mutex<StackPopupRuntimeState>) {
    let expires_at =
        current_time_millis().saturating_add(STACK_POPUP_FOCUS_LOSS_SUPPRESSION_TTL_MS);
    let mut guard = state.lock().expect("stack popup runtime state is poisoned");
    guard.focus_loss_suppression_expires_at_ms = Some(expires_at);
}

pub(crate) fn clear_stack_popup_focus_loss_suppression(
    state: &State<'_, Mutex<StackPopupRuntimeState>>,
) {
    clear_stack_popup_focus_loss_suppression_for_runtime_state(state);
}

fn clear_stack_popup_focus_loss_suppression_for_runtime_state(
    state: &Mutex<StackPopupRuntimeState>,
) {
    let mut guard = state.lock().expect("stack popup runtime state is poisoned");
    guard.focus_loss_suppression_expires_at_ms = None;
}

pub(crate) fn suppress_next_stack_popup_topmost_restore(
    state: &State<'_, Mutex<StackPopupRuntimeState>>,
) {
    suppress_next_stack_popup_topmost_restore_for_runtime_state(state);
}

fn suppress_next_stack_popup_topmost_restore_for_runtime_state(
    state: &Mutex<StackPopupRuntimeState>,
) {
    let expires_at =
        current_time_millis().saturating_add(STACK_POPUP_TOPMOST_RESTORE_SUPPRESSION_TTL_MS);
    let mut guard = state.lock().expect("stack popup runtime state is poisoned");
    guard.topmost_restore_suppression_expires_at_ms = Some(expires_at);
}

pub(crate) fn clear_stack_popup_topmost_restore_suppression(
    state: &State<'_, Mutex<StackPopupRuntimeState>>,
) {
    clear_stack_popup_topmost_restore_suppression_for_runtime_state(state);
}

fn clear_stack_popup_topmost_restore_suppression_for_runtime_state(
    state: &Mutex<StackPopupRuntimeState>,
) {
    let mut guard = state.lock().expect("stack popup runtime state is poisoned");
    guard.topmost_restore_suppression_expires_at_ms = None;
}

pub(crate) fn suppress_stack_popup_topmost_restore(app_handle: &AppHandle) -> bool {
    let state = app_handle.state::<Mutex<StackPopupRuntimeState>>();
    suppress_stack_popup_topmost_restore_for_runtime_state(&state)
}

fn suppress_stack_popup_topmost_restore_for_runtime_state(
    state: &Mutex<StackPopupRuntimeState>,
) -> bool {
    let mut guard = state.lock().expect("stack popup runtime state is poisoned");
    if guard.native_drag_active {
        return true;
    }
    match guard.topmost_restore_suppression_expires_at_ms {
        Some(expires_at) if current_time_millis() <= expires_at => true,
        Some(_) => {
            guard.topmost_restore_suppression_expires_at_ms = None;
            false
        }
        None => false,
    }
}

#[cfg(target_os = "windows")]
pub(crate) struct NativeDragHold {
    app: AppHandle,
}

#[cfg(target_os = "windows")]
impl NativeDragHold {
    pub(crate) fn new(app: AppHandle) -> Self {
        Self { app }
    }
}

#[cfg(target_os = "windows")]
impl Drop for NativeDragHold {
    fn drop(&mut self) {
        let state = self.app.state::<Mutex<StackPopupRuntimeState>>();
        if let Ok(mut guard) = state.lock() {
            guard.native_drag_active = false;
        }
        // A focus event can arrive after OLE returns; suppress that event without refocusing.
        suppress_next_stack_popup_focus_loss_for_runtime_state(&state);
        if let Some(popup) = self.app.get_webview_window(STACK_POPUP_LABEL) {
            if popup.is_visible().unwrap_or(false) && popup.is_focused().unwrap_or(false) {
                if let Ok(hwnd) = super::stack_popup_owner_hwnd(&self.app) {
                    let _ = super::set_stack_popup_topmost(hwnd, true);
                }
            }
        }
    }
}

fn current_time_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis().min(u128::from(u64::MAX)) as u64)
        .unwrap_or(0)
}

#[cfg(target_os = "windows")]
fn restore_stack_popup_topmost_if_allowed(
    app_handle: &AppHandle,
    state: &State<'_, Mutex<StackPopupRuntimeState>>,
) {
    if suppress_stack_popup_topmost_restore_for_runtime_state(state) {
        return;
    }
    if let Ok(hwnd) = super::stack_popup_owner_hwnd(app_handle) {
        let _ = super::set_stack_popup_topmost(hwnd, true);
    }
}

#[cfg(not(target_os = "windows"))]
fn restore_stack_popup_topmost_if_allowed(
    _app_handle: &AppHandle,
    _state: &State<'_, Mutex<StackPopupRuntimeState>>,
) {
}

pub(crate) fn begin_stack_popup_focus_hold(state: &State<'_, Mutex<StackPopupRuntimeState>>) {
    let mut guard = state.lock().expect("stack popup runtime state is poisoned");
    guard.focus_loss_hold_count += 1;
}

pub(crate) fn end_stack_popup_focus_hold(
    app_handle: &AppHandle,
    state: &State<'_, Mutex<StackPopupRuntimeState>>,
) {
    let should_restore_focus = {
        let mut guard = state.lock().expect("stack popup runtime state is poisoned");
        guard.focus_loss_hold_count = guard.focus_loss_hold_count.saturating_sub(1);
        if guard.focus_loss_hold_count == 0 && guard.restore_focus_after_hold {
            guard.restore_focus_after_hold = false;
            true
        } else {
            false
        }
    };

    if should_restore_focus {
        if let Some(popup) = app_handle.get_webview_window(STACK_POPUP_LABEL) {
            let _ = popup.show();
            let _ = popup.set_focus();
        }
    }
}

pub(crate) fn resize_stack_popup_window(
    app_handle: AppHandle,
    width: f64,
    height: f64,
    persist: bool,
) -> Result<StackPopupLogicalSize, String> {
    let popup = app_handle
        .get_webview_window(STACK_POPUP_LABEL)
        .ok_or_else(|| "Stack popup window is unavailable".to_string())?;
    let monitor = popup
        .current_monitor()
        .map_err(|error| format!("Failed to inspect current monitor: {error}"))?
        .or_else(|| app_handle.primary_monitor().ok().flatten())
        .ok_or_else(|| "Primary monitor is unavailable".to_string())?;
    let scale_factor = monitor.scale_factor();
    let monitor_position = monitor.position();
    let monitor_size = monitor.size();
    let popup_position = popup
        .outer_position()
        .map_err(|error| format!("Failed to read stack popup position: {error}"))?;
    let available_width =
        available_width_from_x(monitor_position.x, monitor_size.width, popup_position.x);
    let available_height =
        available_height_below_y(monitor_position.y, monitor_size.height, popup_position.y);
    let clamped_size = clamp_stack_popup_size(
        StackPopupLogicalSize { width, height },
        scale_factor,
        available_width,
        available_height,
    );

    popup
        .set_size(PhysicalSize::new(
            logical_to_physical(clamped_size.width, scale_factor),
            logical_to_physical(clamped_size.height, scale_factor),
        ))
        .map_err(|error| format!("Failed to resize the stack popup: {error}"))?;

    if persist {
        save_stack_popup_size(&app_handle, clamped_size)?;
    }

    Ok(clamped_size)
}

fn store_latest_request(
    state: &State<'_, Mutex<StackPopupRuntimeState>>,
    request: ShowStackPopupRequest,
) {
    state
        .lock()
        .expect("stack popup runtime state is poisoned")
        .latest_request = Some(request);
}

pub(crate) fn normalize_show_stack_popup_request(
    request: ShowStackPopupRequest,
) -> Result<ShowStackPopupRequest, String> {
    let path = normalize_existing_dir(&request.path)?;
    Ok(ShowStackPopupRequest { path, ..request })
}

fn default_stack_popup_size(
    monitor_height_physical: u32,
    scale_factor: f64,
) -> StackPopupLogicalSize {
    StackPopupLogicalSize {
        width: STACK_POPUP_WIDTH_LOGICAL,
        height: (monitor_height_physical as f64 * STACK_POPUP_HEIGHT_RATIO / scale_factor)
            .max(STACK_POPUP_MIN_HEIGHT_LOGICAL),
    }
}

fn clamp_stack_popup_size(
    size: StackPopupLogicalSize,
    scale_factor: f64,
    available_width_physical: u32,
    available_height_physical: u32,
) -> StackPopupLogicalSize {
    let max_width = (available_width_physical.saturating_sub((EDGE_PADDING_PHYSICAL * 2) as u32)
        as f64
        / scale_factor)
        .max(STACK_POPUP_MIN_WIDTH_LOGICAL);
    let max_height = (available_height_physical.saturating_sub(EDGE_PADDING_PHYSICAL as u32)
        as f64
        / scale_factor)
        .max(STACK_POPUP_MIN_HEIGHT_LOGICAL);

    StackPopupLogicalSize {
        width: finite_or_default(size.width, STACK_POPUP_WIDTH_LOGICAL)
            .clamp(STACK_POPUP_MIN_WIDTH_LOGICAL, max_width),
        height: finite_or_default(size.height, STACK_POPUP_MIN_HEIGHT_LOGICAL)
            .clamp(STACK_POPUP_MIN_HEIGHT_LOGICAL, max_height),
    }
}

fn finite_or_default(value: f64, fallback: f64) -> f64 {
    if value.is_finite() {
        value
    } else {
        fallback
    }
}

fn logical_to_physical(value: f64, scale_factor: f64) -> u32 {
    ((value * scale_factor).round() as u32).max(1)
}

fn available_width_from_x(monitor_x: i32, monitor_width: u32, popup_x: i32) -> u32 {
    let monitor_right = monitor_x + monitor_width as i32;
    monitor_right
        .saturating_sub(popup_x)
        .max(EDGE_PADDING_PHYSICAL) as u32
}

fn available_height_below_y(monitor_y: i32, monitor_height: u32, popup_y: i32) -> u32 {
    let monitor_bottom = monitor_y + monitor_height as i32;
    monitor_bottom
        .saturating_sub(popup_y)
        .max(EDGE_PADDING_PHYSICAL) as u32
}

/// In-memory copy of the persisted popup size. The file is read at most once (first
/// show) and every resize updates the copy, so show/resize on the UI thread never
/// wait for disk after that. `None` inside means "no persisted size".
static PERSISTED_SIZE: PersistedSizeCache = PersistedSizeCache::new();

/// The cache behind `PERSISTED_SIZE`, separated so its rules are testable.
struct PersistedSizeCache(Mutex<Option<Option<StackPopupLogicalSize>>>);

impl PersistedSizeCache {
    const fn new() -> Self {
        Self(Mutex::new(None))
    }

    /// The cached value, loading it with `load` only on the first call. A save
    /// that raced the load wins: `get_or_insert` never overwrites it.
    fn get_or_load(
        &self,
        load: impl FnOnce() -> Option<StackPopupLogicalSize>,
    ) -> Option<StackPopupLogicalSize> {
        if let Ok(cached) = self.0.lock() {
            if let Some(cached) = *cached {
                return cached;
            }
        }
        let loaded = load();
        match self.0.lock() {
            Ok(mut cached) => *cached.get_or_insert(loaded),
            Err(_) => loaded,
        }
    }

    fn set(&self, size: StackPopupLogicalSize) {
        if let Ok(mut cached) = self.0.lock() {
            *cached = Some(Some(size));
        }
    }
}

fn load_stack_popup_size(app_handle: &AppHandle) -> Option<StackPopupLogicalSize> {
    PERSISTED_SIZE.get_or_load(|| {
        let path = stack_popup_geometry_path(app_handle)?;
        load_stack_popup_size_from_path(&path).ok()
    })
}

/// Latest-wins background persistence: resize streams update the in-memory copy at
/// once and one worker writes only the newest size, so the UI thread never waits on
/// disk (the command-panel size saver follows the same contract).
static PENDING_SIZE_SAVE: Mutex<Option<(PathBuf, StackPopupLogicalSize)>> = Mutex::new(None);
static SIZE_SAVE_WORKER_ACTIVE: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

fn save_stack_popup_size(
    app_handle: &AppHandle,
    size: StackPopupLogicalSize,
) -> Result<(), String> {
    PERSISTED_SIZE.set(size);
    let Some(path) = stack_popup_geometry_path(app_handle) else {
        return Ok(());
    };
    if let Ok(mut pending) = PENDING_SIZE_SAVE.lock() {
        *pending = Some((path, size));
    }
    use std::sync::atomic::Ordering;
    if SIZE_SAVE_WORKER_ACTIVE
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_ok()
    {
        tauri::async_runtime::spawn_blocking(|| {
            loop {
                let next = PENDING_SIZE_SAVE
                    .lock()
                    .ok()
                    .and_then(|mut slot| slot.take());
                let Some((path, size)) = next else {
                    SIZE_SAVE_WORKER_ACTIVE.store(false, Ordering::Release);
                    // A save queued between take() and the flag reset must not be lost.
                    let raced = PENDING_SIZE_SAVE
                        .lock()
                        .map(|slot| slot.is_some())
                        .unwrap_or(false);
                    if raced
                        && SIZE_SAVE_WORKER_ACTIVE
                            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                            .is_ok()
                    {
                        continue;
                    }
                    break;
                };
                if let Err(error) = save_stack_popup_size_to_path(&path, size) {
                    tracing::warn!(error = %crate::observability::one_line(&error), "stack popup size was not persisted");
                }
            }
        });
    }
    Ok(())
}

fn load_stack_popup_size_from_path(path: &Path) -> Result<StackPopupLogicalSize, String> {
    if !path.exists() {
        return Err("stack popup geometry is not persisted".to_string());
    }
    let bytes =
        fs::read(path).map_err(|error| format!("Failed to read stack popup geometry: {error}"))?;
    let file = match serde_json::from_slice::<StackPopupGeometryFile>(&bytes) {
        Ok(file) => file,
        Err(error) => {
            backup_corrupt_stack_popup_geometry(path)?;
            return Err(format!("Failed to parse stack popup geometry: {error}"));
        }
    };
    if file.schema != STACK_POPUP_GEOMETRY_SCHEMA || file.version != STACK_POPUP_GEOMETRY_VERSION {
        return Err("Unsupported stack popup geometry version".to_string());
    }
    Ok(file.size)
}

fn save_stack_popup_size_to_path(path: &Path, size: StackPopupLogicalSize) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("Failed to create stack popup geometry directory: {error}"))?;
    }
    let file = StackPopupGeometryFile {
        schema: STACK_POPUP_GEOMETRY_SCHEMA.to_string(),
        version: STACK_POPUP_GEOMETRY_VERSION,
        size,
    };
    let bytes = serde_json::to_vec_pretty(&file)
        .map_err(|error| format!("Failed to serialize stack popup geometry: {error}"))?;
    write_file_atomic(path, &bytes)
        .map_err(|error| format!("Failed to write stack popup geometry: {error}"))
}

fn backup_corrupt_stack_popup_geometry(path: &Path) -> Result<(), String> {
    let timestamp = UNIX_EPOCH
        .elapsed()
        .map(|duration| duration.as_millis())
        .unwrap_or_default();
    let backup = path.with_extension(format!("json.corrupt-{timestamp}"));
    fs::rename(path, backup)
        .map_err(|error| format!("Failed to back up corrupt stack popup geometry: {error}"))
}

fn write_file_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let temp_path = path.with_extension("json.tmp");
    fs::write(&temp_path, bytes)?;
    atomic_rename(&temp_path, path)
}

#[cfg(windows)]
fn atomic_rename(source: &Path, destination: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::{
        MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
    };

    let source = source
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect::<Vec<_>>();
    let destination = destination
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect::<Vec<_>>();
    // SAFETY: `source` and `destination` are NUL-terminated UTF-16 path buffers
    // that remain alive for the duration of the MoveFileExW call.
    unsafe {
        MoveFileExW(
            PCWSTR(source.as_ptr()),
            PCWSTR(destination.as_ptr()),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
        .map_err(io::Error::other)
    }
}

#[cfg(not(windows))]
fn atomic_rename(source: &Path, destination: &Path) -> io::Result<()> {
    fs::rename(source, destination)
}

fn stack_popup_geometry_path(app_handle: &AppHandle) -> Option<PathBuf> {
    app_handle
        .path()
        .app_local_data_dir()
        .ok()
        .map(|dir| dir.join(STACK_POPUP_GEOMETRY_FILE))
}

#[cfg(test)]
mod tests {
    use super::{
        clamp_stack_popup_size, clear_stack_popup_focus_loss_suppression_for_runtime_state,
        clear_stack_popup_topmost_restore_suppression_for_runtime_state,
        load_stack_popup_size_from_path, save_stack_popup_size_to_path,
        suppress_next_stack_popup_focus_loss_for_runtime_state,
        suppress_next_stack_popup_topmost_restore_for_runtime_state,
        suppress_stack_popup_focus_loss_for_runtime_state,
        suppress_stack_popup_topmost_restore_for_runtime_state, PersistedSizeCache,
        StackPopupLogicalSize, STACK_POPUP_FOCUS_LOSS_SUPPRESSION_TTL_MS,
        STACK_POPUP_TOPMOST_RESTORE_SUPPRESSION_TTL_MS,
    };
    use crate::stack_popup::models::StackPopupRuntimeState;
    use std::fs;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn persisted_size_cache_reads_the_file_once_and_saves_win_over_a_racing_load() {
        let cache = PersistedSizeCache::new();
        let first = StackPopupLogicalSize {
            width: 640.0,
            height: 480.0,
        };
        let calls = std::cell::Cell::new(0);
        let load = || {
            calls.set(calls.get() + 1);
            Some(first)
        };
        assert_eq!(cache.get_or_load(load), Some(first));
        assert_eq!(cache.get_or_load(|| panic!("loaded twice")), Some(first));
        assert_eq!(calls.get(), 1);
        // A resize updates the copy; the next show sees it without touching disk.
        let resized = StackPopupLogicalSize {
            width: 700.0,
            height: 500.0,
        };
        cache.set(resized);
        assert_eq!(cache.get_or_load(|| panic!("no disk read")), Some(resized));

        // "No persisted size" is cached too, so a missing file is not re-probed.
        let empty = PersistedSizeCache::new();
        assert_eq!(empty.get_or_load(|| None), None);
        assert_eq!(empty.get_or_load(|| panic!("re-probed")), None);

        // A save that lands while the first load is running is not overwritten.
        let racing = PersistedSizeCache::new();
        let loaded = racing.get_or_load(|| {
            racing.set(resized);
            Some(first)
        });
        assert_eq!(loaded, Some(resized));
        assert_eq!(racing.get_or_load(|| None), Some(resized));
    }

    fn test_path(name: &str) -> PathBuf {
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_millis())
            .unwrap_or_default();
        std::env::temp_dir().join(format!("jasonshell-stack-popup-{name}-{timestamp}.json"))
    }

    #[test]
    fn stack_popup_size_clamps_to_sane_monitor_bounds() {
        assert_eq!(
            clamp_stack_popup_size(
                StackPopupLogicalSize {
                    width: 100.0,
                    height: 100.0,
                },
                1.0,
                1920,
                1080,
            ),
            StackPopupLogicalSize {
                width: 560.0,
                height: 280.0,
            }
        );
        assert_eq!(
            clamp_stack_popup_size(
                StackPopupLogicalSize {
                    width: 4000.0,
                    height: 3000.0,
                },
                1.0,
                1000,
                700,
            ),
            StackPopupLogicalSize {
                width: 984.0,
                height: 692.0,
            }
        );
    }

    #[test]
    fn stack_popup_size_roundtrips_through_geometry_file() {
        let path = test_path("geometry");
        let size = StackPopupLogicalSize {
            width: 1234.0,
            height: 567.0,
        };

        save_stack_popup_size_to_path(&path, size).unwrap();

        assert_eq!(load_stack_popup_size_from_path(&path).unwrap(), size);
        let _ = fs::remove_file(path);
    }

    #[test]
    fn one_shot_focus_loss_suppression_is_consumed_without_focus_restore_hold() {
        let state = std::sync::Mutex::new(StackPopupRuntimeState::default());

        suppress_next_stack_popup_focus_loss_for_runtime_state(&state);

        assert!(suppress_stack_popup_focus_loss_for_runtime_state(&state));
        assert!(!suppress_stack_popup_focus_loss_for_runtime_state(&state));
        let guard = state.lock().unwrap();
        assert_eq!(guard.focus_loss_suppression_expires_at_ms, None);
        assert!(!guard.restore_focus_after_hold);
    }

    #[test]
    fn cleared_one_shot_focus_loss_suppression_is_not_consumed_later() {
        let state = std::sync::Mutex::new(StackPopupRuntimeState::default());

        suppress_next_stack_popup_focus_loss_for_runtime_state(&state);
        clear_stack_popup_focus_loss_suppression_for_runtime_state(&state);

        assert!(!suppress_stack_popup_focus_loss_for_runtime_state(&state));
        assert_eq!(
            state.lock().unwrap().focus_loss_suppression_expires_at_ms,
            None
        );
    }

    #[test]
    fn repeated_focus_loss_suppression_calls_do_not_stack() {
        let state = std::sync::Mutex::new(StackPopupRuntimeState::default());

        suppress_next_stack_popup_focus_loss_for_runtime_state(&state);
        suppress_next_stack_popup_focus_loss_for_runtime_state(&state);

        assert!(suppress_stack_popup_focus_loss_for_runtime_state(&state));
        assert!(!suppress_stack_popup_focus_loss_for_runtime_state(&state));
        assert_eq!(
            state.lock().unwrap().focus_loss_suppression_expires_at_ms,
            None
        );
    }

    #[test]
    fn expired_focus_loss_suppression_does_not_hide_future_focus_loss() {
        let state = std::sync::Mutex::new(StackPopupRuntimeState::default());
        state.lock().unwrap().focus_loss_suppression_expires_at_ms = Some(1);

        assert!(!suppress_stack_popup_focus_loss_for_runtime_state(&state));
        assert_eq!(
            state.lock().unwrap().focus_loss_suppression_expires_at_ms,
            None
        );
    }

    #[test]
    fn topmost_restore_suppression_ttl_is_longer_than_focus_loss_ttl() {
        assert_eq!(STACK_POPUP_FOCUS_LOSS_SUPPRESSION_TTL_MS, 1_000);
        assert_eq!(STACK_POPUP_TOPMOST_RESTORE_SUPPRESSION_TTL_MS, 3_000);
        assert!(
            STACK_POPUP_TOPMOST_RESTORE_SUPPRESSION_TTL_MS
                > STACK_POPUP_FOCUS_LOSS_SUPPRESSION_TTL_MS
        );
    }

    #[test]
    fn active_topmost_restore_suppression_blocks_restore_without_consuming() {
        let state = std::sync::Mutex::new(StackPopupRuntimeState::default());

        suppress_next_stack_popup_topmost_restore_for_runtime_state(&state);

        assert!(suppress_stack_popup_topmost_restore_for_runtime_state(
            &state
        ));
        assert!(suppress_stack_popup_topmost_restore_for_runtime_state(
            &state
        ));
        assert!(state
            .lock()
            .unwrap()
            .topmost_restore_suppression_expires_at_ms
            .is_some());
    }

    #[test]
    fn expired_topmost_restore_suppression_allows_restore_and_clears() {
        let state = std::sync::Mutex::new(StackPopupRuntimeState::default());
        state
            .lock()
            .unwrap()
            .topmost_restore_suppression_expires_at_ms = Some(1);

        assert!(!suppress_stack_popup_topmost_restore_for_runtime_state(
            &state
        ));
        assert_eq!(
            state
                .lock()
                .unwrap()
                .topmost_restore_suppression_expires_at_ms,
            None
        );
    }

    #[test]
    fn cleared_topmost_restore_suppression_allows_restore() {
        let state = std::sync::Mutex::new(StackPopupRuntimeState::default());

        suppress_next_stack_popup_topmost_restore_for_runtime_state(&state);
        clear_stack_popup_topmost_restore_suppression_for_runtime_state(&state);

        assert!(!suppress_stack_popup_topmost_restore_for_runtime_state(
            &state
        ));
        assert_eq!(
            state
                .lock()
                .unwrap()
                .topmost_restore_suppression_expires_at_ms,
            None
        );
    }

    #[test]
    fn repeated_topmost_restore_suppression_calls_do_not_stack() {
        let state = std::sync::Mutex::new(StackPopupRuntimeState::default());

        suppress_next_stack_popup_topmost_restore_for_runtime_state(&state);
        suppress_next_stack_popup_topmost_restore_for_runtime_state(&state);
        clear_stack_popup_topmost_restore_suppression_for_runtime_state(&state);

        assert!(!suppress_stack_popup_topmost_restore_for_runtime_state(
            &state
        ));
        assert_eq!(
            state
                .lock()
                .unwrap()
                .topmost_restore_suppression_expires_at_ms,
            None
        );
    }
}
