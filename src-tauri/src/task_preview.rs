use crate::ipc::IpcError;
use crate::shell_windows::{
    BOTTOM_BAR_LABEL, TASK_PREVIEW_HEIGHT_LOGICAL, TASK_PREVIEW_LABEL, TASK_PREVIEW_WIDTH_LOGICAL,
};
use crate::sync_ext::LockExt;
use crate::task_windows;
#[cfg(target_os = "windows")]
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use serde::{Deserialize, Serialize};
use std::sync::Mutex;
#[cfg(target_os = "windows")]
use tauri::WebviewWindow;
use tauri::{AppHandle, Manager, PhysicalPosition};
#[cfg(target_os = "windows")]
use windows::Win32::Foundation::{HWND, RECT, SIZE};
#[cfg(target_os = "windows")]
use windows::Win32::Graphics::Dwm::{
    DwmQueryThumbnailSourceSize, DwmRegisterThumbnail, DwmUnregisterThumbnail,
    DwmUpdateThumbnailProperties, DWM_THUMBNAIL_PROPERTIES, DWM_TNP_OPACITY,
    DWM_TNP_RECTDESTINATION, DWM_TNP_SOURCECLIENTAREAONLY, DWM_TNP_VISIBLE,
};

mod request_ids;
mod switch_plan;

use request_ids::{Claim, RequestIds};
use switch_plan::{plan_preview_switch, SwitchStep};

const TASK_PREVIEW_UPDATE_EVENT: &str = "task-preview:update";
const TASK_PREVIEW_HIDE_EVENT: &str = "task-preview:hide";
const TASK_PREVIEW_MARGIN_LOGICAL: f64 = 8.0;
const TASK_PREVIEW_EDGE_PADDING_PHYSICAL: i32 = 8;
// Frontend interior: 1px outer border + 10px padding + 1px frame border;
// top also includes the 36px header with no gap.
const LIVE_PREVIEW_FRAME_TOP_LOGICAL: f64 = 48.0;
const LIVE_PREVIEW_FRAME_SIDE_LOGICAL: f64 = 12.0;
const LIVE_PREVIEW_FRAME_BOTTOM_LOGICAL: f64 = 12.0;

#[derive(Default)]
pub struct TaskPreviewRuntimeState {
    ids: RequestIds,
    live_thumbnail: Option<LiveTaskThumbnail>,
}

#[derive(Clone, Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ShowTaskPreviewRequest {
    /// Optional (H4): when omitted Rust allocates the next id at command entry.
    #[serde(default)]
    #[specta(type = Option<specta_typescript::Number>)]
    pub request_id: Option<u64>,
    pub hwnd: String,
    pub title: String,
    pub process_name: String,
    pub icon_url: String,
    pub is_minimized: bool,
    pub anchor_left: f64,
    pub anchor_width: f64,
    #[serde(default)]
    pub gallery_nonce: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct TaskPreviewPayload {
    hwnd: String,
    title: String,
    process_name: String,
    icon_url: String,
    is_minimized: bool,
    gallery_nonce: Option<String>,
    preview_source: TaskPreviewSource,
    native_live_thumbnail_active: bool,
    image_url: Option<String>,
    width: Option<u32>,
    height: Option<u32>,
    error: Option<String>,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "kebab-case")]
enum TaskPreviewSource {
    NativeDwmThumbnail,
    CapturedImage,
    Unavailable,
}

struct LiveTaskThumbnail {
    #[cfg(target_os = "windows")]
    handle: isize,
}

#[cfg(target_os = "windows")]
impl Drop for LiveTaskThumbnail {
    fn drop(&mut self) {
        if self.handle != 0 {
            unsafe {
                let _ = DwmUnregisterThumbnail(self.handle);
            }
        }
    }
}

/// Async because the GDI/PNG capture fallback blocks. The flow is split by thread:
///
/// * the request claim and the capture run off the UI thread;
/// * everything that touches the preview window (initial hide, geometry reads,
///   DWM registration, emit, position, show) runs on the UI thread, in one
///   closure per phase. The final closure re-checks the request id once at its
///   start; because hide commands also run on the UI thread, a hide cannot land
///   between that check and the show.
///
/// A late-finishing show therefore cannot resurrect a newer hide: stale ids are
/// dropped under the state mutex, which is never held across a window call.
#[tauri::command]
#[specta::specta]
pub async fn show_task_window_preview(
    window: tauri::WebviewWindow,
    app_handle: AppHandle,
    request: ShowTaskPreviewRequest,
) -> Result<crate::ipc::wire::SafeU64, IpcError> {
    crate::ipc::policy::authorize(&window, "show_task_window_preview")?;
    let bottom_bar = app_handle
        .get_webview_window(BOTTOM_BAR_LABEL)
        .ok_or_else(|| "Bottom bar window is unavailable".to_string())?;
    // The id is claimed synchronously at the top of `show_task_window_preview_with_host`, before
    // its first await, so ids follow arrival order.
    (show_task_window_preview_with_host(app_handle, bottom_bar, request).await)
        .map(crate::ipc::wire::SafeU64)
        .map_err(IpcError::from)
}

#[derive(Clone, Copy)]
struct PreviewPlacement {
    x: i32,
    y: i32,
}

enum PreviewStep {
    /// Shown, superseded, or nothing left to do.
    Done,
    /// The live DWM thumbnail is unavailable: capture an image off the UI thread.
    NeedsCapture {
        placement: PreviewPlacement,
        live_error: String,
    },
}

pub(crate) async fn show_task_window_preview_with_host(
    app_handle: AppHandle,
    host_window: tauri::WebviewWindow,
    mut request: ShowTaskPreviewRequest,
) -> Result<u64, IpcError> {
    // Claim the request at dispatch (no await yet): this is what makes older ids stale, and an
    // omitted id is allocated here so it follows arrival order.
    let Claim {
        id: request_id,
        accepted,
    } = {
        let state = app_handle.state::<Mutex<TaskPreviewRuntimeState>>();
        let mut state = state.lock_or_recover();
        claim_show(&mut state, request.request_id)
    };
    request.request_id = Some(request_id);
    if !accepted {
        return Ok(request_id);
    }
    // The preview window is created on first use; the prepare turn runs once its renderer is
    // ready (its `update` listener is live), or not at all if a hide overtook it.
    let prepare_request = request.clone();
    let step = crate::lazy_windows::open(&app_handle, TASK_PREVIEW_LABEL, move |preview_window| {
        prepare_preview_on_main(preview_window, &host_window, prepare_request.clone())
            .map_err(IpcError::from)
    })
    .await?
    .unwrap_or(PreviewStep::Done);
    let PreviewStep::NeedsCapture {
        placement,
        live_error,
    } = step
    else {
        return Ok(request_id);
    };
    {
        let state = app_handle.state::<Mutex<TaskPreviewRuntimeState>>();
        if !ensure_preview_request_is_current(&state, request_id)? {
            return Ok(request_id);
        }
    }
    // Blocking GDI capture: no lock held, no window call.
    let capture_hwnd = request.hwnd.clone();
    let preview_image =
        crate::ipc::blocking::run_blocking_value("task_preview_capture", move || {
            task_windows::capture_task_window_preview(capture_hwnd)
        })
        .await?;
    let payload = captured_preview_payload(request, live_error, preview_image);
    let final_app = app_handle.clone();
    crate::ipc::main_thread::run_on_main(&app_handle, "show_task_window_preview", move || {
        let preview_window = final_app
            .get_webview_window(TASK_PREVIEW_LABEL)
            .ok_or_else(|| "Task preview window is unavailable".to_string())?;
        let state = final_app.state::<Mutex<TaskPreviewRuntimeState>>();
        publish_if_current(
            &preview_window,
            &state,
            request_id,
            payload,
            placement.x,
            placement.y,
        )
    })
    .await?;
    Ok(request_id)
}

/// UI thread, on the live preview window. Initial currency check + hide + geometry + live
/// thumbnail; when the live thumbnail works the whole publish happens in this same turn.
fn prepare_preview_on_main(
    preview_window: &tauri::WebviewWindow,
    host_window: &tauri::WebviewWindow,
    request: ShowTaskPreviewRequest,
) -> Result<PreviewStep, String> {
    let app_handle = preview_window.app_handle();
    let state = app_handle.state::<Mutex<TaskPreviewRuntimeState>>();
    let request_id = request
        .request_id
        .ok_or_else(|| "Task preview request id was not claimed".to_string())?;
    if !ensure_preview_request_is_current(&state, request_id)? {
        return Ok(PreviewStep::Done);
    }
    let scale_factor = host_window
        .scale_factor()
        .map_err(|error| format!("Failed to read the host scale factor: {error}"))?;
    let host_position = host_window
        .outer_position()
        .map_err(|error| format!("Failed to read the host position: {error}"))?;
    let host_size = host_window
        .outer_size()
        .map_err(|error| format!("Failed to read the host size: {error}"))?;
    let monitor = host_window
        .current_monitor()
        .map_err(|error| format!("Failed to inspect the host monitor: {error}"))?
        .or_else(|| app_handle.primary_monitor().ok().flatten())
        .ok_or_else(|| "Host monitor is unavailable".to_string())?;
    let monitor_position = *monitor.position();
    let monitor_size = *monitor.size();
    let (preview_x, preview_y, preview_width, preview_height) = preview_position_from_host(
        host_position,
        host_size,
        monitor_position,
        monitor_size,
        scale_factor,
        request.anchor_left,
        request.anchor_width,
    );
    // H2: the switch plan decides the order; a visible window is never hidden, the new thumbnail is
    // registered and updated before the old one is dropped.
    let (window_visible, has_old) = (
        preview_window.is_visible().unwrap_or(false),
        state.lock_or_recover().live_thumbnail.is_some(),
    );
    let plan = plan_preview_switch(window_visible, has_old);
    let mut new_thumbnail: Option<LiveTaskThumbnail> = None;
    let mut payload = Some(TaskPreviewPayload {
        hwnd: request.hwnd.clone(),
        title: request.title,
        process_name: request.process_name,
        icon_url: request.icon_url,
        is_minimized: request.is_minimized,
        gallery_nonce: request.gallery_nonce,
        preview_source: TaskPreviewSource::NativeDwmThumbnail,
        native_live_thumbnail_active: true,
        image_url: crate::icon_store::preview::placeholder_url(),
        width: Some((preview_width.max(0)) as u32),
        height: Some((preview_height.max(0)) as u32),
        error: None,
    });
    for step in plan {
        match step {
            SwitchStep::HideWindow => {
                let _ = preview_window.hide();
            }
            SwitchStep::RegisterNewThumbnail => {
                match register_live_task_thumbnail(preview_window, &request.hwnd) {
                    Ok(thumbnail) => new_thumbnail = Some(thumbnail),
                    Err(live_error) => {
                        return live_unavailable(&state, live_error, preview_x, preview_y)
                    }
                }
            }
            SwitchStep::UpdateNewThumbnail => {
                let updated = match new_thumbnail.as_ref() {
                    Some(thumbnail) => update_live_task_thumbnail(thumbnail, scale_factor),
                    None => Err("Live task thumbnail was not registered".to_string()),
                };
                if let Err(live_error) = updated {
                    drop(new_thumbnail.take());
                    return live_unavailable(&state, live_error, preview_x, preview_y);
                }
            }
            SwitchStep::DropOldThumbnail => {
                // Installing the new handle retires the old one only after the new one is live.
                let Some(thumbnail) = new_thumbnail.take() else {
                    continue;
                };
                let old = {
                    let mut guard = state.lock_or_recover();
                    if !preview_request_is_current(&guard, request_id) {
                        return Ok(PreviewStep::Done);
                    }
                    guard.live_thumbnail.replace(thumbnail)
                };
                drop(old);
            }
            SwitchStep::EmitPayload => {
                if let Some(thumbnail) = new_thumbnail.take() {
                    let mut guard = state.lock_or_recover();
                    if !preview_request_is_current(&guard, request_id) {
                        return Ok(PreviewStep::Done);
                    }
                    guard.live_thumbnail = Some(thumbnail);
                }
                // The currency check lives here: nothing past this point can be interleaved with a
                // hide (hide commands run on this same thread).
                if !ensure_preview_request_is_current(&state, request_id)? {
                    return Ok(PreviewStep::Done);
                }
                let Some(payload) = payload.take() else {
                    continue;
                };
                if let Err(error) = PreviewSurface::publish(preview_window, payload) {
                    clear_live_thumbnail_if_current(&state, request_id);
                    return Err(error);
                }
            }
            SwitchStep::Reposition { activate: _ } => {
                // `set_position` never activates; there is no activating variant.
                if let Err(error) = PreviewSurface::place(preview_window, preview_x, preview_y) {
                    clear_live_thumbnail_if_current(&state, request_id);
                    return Err(error);
                }
            }
            SwitchStep::ShowWindow => {
                if let Err(error) = PreviewSurface::reveal(preview_window) {
                    clear_live_thumbnail_if_current(&state, request_id);
                    return Err(error);
                }
            }
            // `lazy_windows::open` already waited for the renderer's `surface_ready`.
            SwitchStep::AwaitRendererAck => {}
        }
    }
    Ok(PreviewStep::Done)
}

/// Live DWM registration failed: the stale thumbnail of the previous tile must not keep painting
/// over the captured image that follows.
fn live_unavailable(
    state: &Mutex<TaskPreviewRuntimeState>,
    live_error: String,
    x: i32,
    y: i32,
) -> Result<PreviewStep, String> {
    let old = state.lock_or_recover().live_thumbnail.take();
    drop(old);
    Ok(PreviewStep::NeedsCapture {
        placement: PreviewPlacement { x, y },
        live_error,
    })
}

fn clear_live_thumbnail_if_current(state: &Mutex<TaskPreviewRuntimeState>, request_id: u64) {
    let mut guard = state.lock_or_recover();
    clear_active_live_thumbnail_if_current_locked(&mut guard, request_id);
}

fn preview_position_from_host(
    host_position: tauri::PhysicalPosition<i32>,
    host_size: tauri::PhysicalSize<u32>,
    monitor_position: tauri::PhysicalPosition<i32>,
    monitor_size: tauri::PhysicalSize<u32>,
    scale_factor: f64,
    anchor_left: f64,
    anchor_width: f64,
) -> (i32, i32, u32, u32) {
    let preview_width = (TASK_PREVIEW_WIDTH_LOGICAL * scale_factor).round() as i32;
    let preview_height = (TASK_PREVIEW_HEIGHT_LOGICAL * scale_factor).round() as i32;
    let anchor_midpoint = anchor_left + (anchor_width / 2.0);
    let anchor_midpoint_physical =
        host_position.x + (anchor_midpoint * scale_factor).round() as i32;
    let min_x = monitor_position.x + TASK_PREVIEW_EDGE_PADDING_PHYSICAL;
    let max_x = monitor_position.x + monitor_size.width as i32
        - preview_width
        - TASK_PREVIEW_EDGE_PADDING_PHYSICAL;
    let preview_x = (anchor_midpoint_physical - (preview_width / 2)).clamp(min_x, max_x.max(min_x));
    let margin = (TASK_PREVIEW_MARGIN_LOGICAL * scale_factor).round() as i32;
    let above_y = host_position.y - preview_height - margin;
    let below_y = host_position.y + host_size.height as i32 + margin;
    let min_y = monitor_position.y + TASK_PREVIEW_EDGE_PADDING_PHYSICAL;
    let max_y = monitor_position.y + monitor_size.height as i32
        - preview_height
        - TASK_PREVIEW_EDGE_PADDING_PHYSICAL;
    let preview_y = if above_y >= min_y {
        above_y.clamp(min_y, max_y.max(min_y))
    } else if below_y <= max_y {
        below_y.clamp(min_y, max_y.max(min_y))
    } else {
        above_y.clamp(min_y, max_y.max(min_y))
    };
    (
        preview_x,
        preview_y,
        preview_width.max(0) as u32,
        preview_height.max(0) as u32,
    )
}

fn captured_preview_payload(
    request: ShowTaskPreviewRequest,
    live_error: String,
    preview_image: Result<task_windows::TaskWindowPreviewImage, String>,
) -> TaskPreviewPayload {
    match preview_image {
        Ok(preview_image) => TaskPreviewPayload {
            hwnd: request.hwnd,
            title: request.title,
            process_name: request.process_name,
            icon_url: request.icon_url,
            is_minimized: request.is_minimized,
            gallery_nonce: request.gallery_nonce.clone(),
            preview_source: TaskPreviewSource::CapturedImage,
            native_live_thumbnail_active: false,
            image_url: Some(preview_image.image_url),
            width: Some(preview_image.width),
            height: Some(preview_image.height),
            error: None,
        },
        Err(error) => TaskPreviewPayload {
            hwnd: request.hwnd,
            title: request.title,
            process_name: request.process_name,
            icon_url: request.icon_url,
            is_minimized: request.is_minimized,
            gallery_nonce: request.gallery_nonce,
            preview_source: TaskPreviewSource::Unavailable,
            native_live_thumbnail_active: false,
            image_url: None,
            width: None,
            height: None,
            error: Some(format!("{live_error}; GDI fallback failed: {error}")),
        },
    }
}

#[tauri::command]
#[specta::specta]
pub fn hide_task_window_preview(
    app_handle: AppHandle,
    state: tauri::State<'_, Mutex<TaskPreviewRuntimeState>>,
    request_id: Option<crate::ipc::wire::SafeU64>,
) -> Result<(), IpcError> {
    // Allocated at entry when omitted: an omitted id hides unconditionally (it is the newest).
    let Claim {
        id: request_id,
        accepted: should_hide,
    } = {
        let mut state = state.lock_or_recover();
        claim_hide(&mut state, request_id.map(|id| id.0))
    };
    if !should_hide {
        return Ok(());
    }
    // An absent preview (never created, or torn down while idle) has nothing to clear or hide.
    let preview_window = app_handle.get_webview_window(TASK_PREVIEW_LABEL);
    if !ensure_preview_request_is_current(&state, request_id)? {
        return Ok(());
    }
    if let Some(preview_window) = &preview_window {
        crate::ipc::emit::to_label(
            preview_window,
            preview_window.label(),
            TASK_PREVIEW_HIDE_EVENT,
            (),
        )
        .map_err(|error| format!("Failed to clear task preview data: {error}"))?;
        if !ensure_preview_request_is_current(&state, request_id)? {
            return Ok(());
        }
    }
    // Retires the open intent too: a show still waiting for the window never appears.
    let hidden = crate::lazy_windows::hide_window(&app_handle, TASK_PREVIEW_LABEL)
        .map_err(|error| format!("Failed to hide the task preview window: {error}"));
    // Window contents must not outlive the preview. The gallery owns its own thumbnails and
    // releases them when it hides; while it is open the shared store is left alone.
    if !crate::task_gallery::is_open() {
        crate::icon_store::preview::global().clear();
    }
    hidden.map_err(IpcError::from)
}

/// The window operations a preview publish needs, so the ordering rule can be
/// tested without a window.
trait PreviewSurface {
    fn publish(&self, payload: TaskPreviewPayload) -> Result<(), String>;
    fn place(&self, x: i32, y: i32) -> Result<(), String>;
    fn reveal(&self) -> Result<(), String>;
}

impl PreviewSurface for tauri::WebviewWindow {
    fn publish(&self, payload: TaskPreviewPayload) -> Result<(), String> {
        crate::ipc::emit::to_label(self, self.label(), TASK_PREVIEW_UPDATE_EVENT, payload)
            .map_err(|error| format!("Failed to publish task preview data: {error}"))
    }
    fn place(&self, x: i32, y: i32) -> Result<(), String> {
        self.set_position(PhysicalPosition::new(x, y))
            .map_err(|error| format!("Failed to position the task preview window: {error}"))
    }
    fn reveal(&self) -> Result<(), String> {
        self.show()
            .map_err(|error| format!("Failed to show the task preview window: {error}"))
    }
}

/// UI thread only. Checks that `request_id` is still the latest ONCE, then emits,
/// positions and shows without re-checking: hide commands are UI-thread commands
/// too, so none can run between the check and the show, and any request that
/// supersedes this one afterwards hides/replaces the window itself.
fn publish_if_current(
    surface: &dyn PreviewSurface,
    state: &Mutex<TaskPreviewRuntimeState>,
    request_id: u64,
    payload: TaskPreviewPayload,
    preview_x: i32,
    preview_y: i32,
) -> Result<(), String> {
    {
        let guard = state.lock_or_recover();
        if !preview_request_is_current(&guard, request_id) {
            return Ok(());
        }
    }
    let result = surface
        .publish(payload)
        .and_then(|()| surface.place(preview_x, preview_y))
        .and_then(|()| surface.reveal());
    if result.is_err() {
        if let Ok(mut guard) = state.lock() {
            clear_active_live_thumbnail_if_current_locked(&mut guard, request_id);
        }
    }
    result
}

fn ensure_preview_request_is_current(
    state: &tauri::State<'_, Mutex<TaskPreviewRuntimeState>>,
    request_id: u64,
) -> Result<bool, String> {
    let state = state.lock_or_recover();
    Ok(preview_request_is_current(&state, request_id))
}

pub(crate) fn next_task_preview_request_id(
    state: &tauri::State<'_, Mutex<TaskPreviewRuntimeState>>,
) -> Result<u64, String> {
    let mut state = state.lock_or_recover();
    Ok(allocate_next_task_preview_request_id(&mut state))
}

fn allocate_next_task_preview_request_id(state: &mut TaskPreviewRuntimeState) -> u64 {
    state.ids.allocate()
}

#[tauri::command]
#[specta::specta]
pub fn allocate_task_preview_request_id(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, Mutex<TaskPreviewRuntimeState>>,
) -> Result<crate::ipc::wire::SafeU64, IpcError> {
    crate::ipc::policy::authorize(&window, "allocate_task_preview_request_id")?;
    next_task_preview_request_id(&state)
        .map(crate::ipc::wire::SafeU64)
        .map_err(IpcError::from)
}

/// A show never clears the live thumbnail at claim time (H2): the previous tile's thumbnail keeps
/// painting until the new one is registered and updated, then it is swapped out.
fn claim_show(state: &mut TaskPreviewRuntimeState, supplied: Option<u64>) -> Claim {
    state.ids.begin_show(supplied)
}

fn preview_request_is_current(state: &TaskPreviewRuntimeState, request_id: u64) -> bool {
    state.ids.is_current(request_id)
}

fn claim_hide(state: &mut TaskPreviewRuntimeState, supplied: Option<u64>) -> Claim {
    let claim = state.ids.begin_hide(supplied);
    if claim.accepted {
        clear_active_live_thumbnail(state);
    }
    claim
}

/// A live DWM thumbnail is registered against the preview window: it must not be torn down.
pub(crate) fn has_live_thumbnail(app_handle: &AppHandle) -> bool {
    app_handle
        .state::<Mutex<TaskPreviewRuntimeState>>()
        .lock()
        .map_or(true, |state| state.live_thumbnail.is_some())
}

fn clear_active_live_thumbnail(state: &mut TaskPreviewRuntimeState) {
    state.live_thumbnail = None;
}

fn clear_active_live_thumbnail_if_current_locked(
    state: &mut TaskPreviewRuntimeState,
    request_id: u64,
) {
    if preview_request_is_current(state, request_id) {
        clear_active_live_thumbnail(state);
    }
}

#[cfg(target_os = "windows")]
fn register_live_task_thumbnail(
    preview_window: &WebviewWindow,
    source_hwnd: &str,
) -> Result<LiveTaskThumbnail, String> {
    let source = task_windows::validate_task_window_preview_source(source_hwnd)?;
    let destination = hwnd_from_tauri_window(preview_window)?;
    Ok(LiveTaskThumbnail {
        handle: unsafe { DwmRegisterThumbnail(destination, source) }
            .map_err(|error| format!("DWM thumbnail registration failed: {error}"))?,
    })
}
#[cfg(target_os = "windows")]
fn update_live_task_thumbnail(
    thumbnail: &LiveTaskThumbnail,
    scale_factor: f64,
) -> Result<(), String> {
    let source_size = unsafe { DwmQueryThumbnailSourceSize(thumbnail.handle) }
        .map_err(|error| format!("DWM thumbnail source size query failed: {error}"))?;
    let frame = live_thumbnail_frame_rect(
        TASK_PREVIEW_WIDTH_LOGICAL,
        TASK_PREVIEW_HEIGHT_LOGICAL,
        scale_factor,
    );
    let destination = fit_source_in_destination_frame(frame, source_size);
    let properties = live_thumbnail_properties(destination);
    unsafe { DwmUpdateThumbnailProperties(thumbnail.handle, &properties) }
        .map_err(|error| format!("DWM thumbnail update failed: {error}"))
}
#[cfg(not(target_os = "windows"))]
fn register_live_task_thumbnail(
    _preview_window: &tauri::WebviewWindow,
    _source_hwnd: &str,
) -> Result<LiveTaskThumbnail, String> {
    Err("DWM live task previews are only supported on Windows".to_string())
}
#[cfg(not(target_os = "windows"))]
fn update_live_task_thumbnail(
    _thumbnail: &LiveTaskThumbnail,
    _scale_factor: f64,
) -> Result<(), String> {
    Ok(())
}
#[cfg(target_os = "windows")]
fn hwnd_from_tauri_window(window: &WebviewWindow) -> Result<HWND, String> {
    let handle = window
        .window_handle()
        .map_err(|error| format!("Failed to read task preview HWND: {error}"))?;
    match handle.as_raw() {
        RawWindowHandle::Win32(handle) => Ok(HWND(handle.hwnd.get() as *mut _)),
        other => Err(format!("Unsupported task preview window handle: {other:?}")),
    }
}
#[cfg(target_os = "windows")]
fn live_thumbnail_properties(destination: RECT) -> DWM_THUMBNAIL_PROPERTIES {
    DWM_THUMBNAIL_PROPERTIES {
        dwFlags: DWM_TNP_RECTDESTINATION
            | DWM_TNP_VISIBLE
            | DWM_TNP_OPACITY
            | DWM_TNP_SOURCECLIENTAREAONLY,
        rcDestination: destination,
        opacity: u8::MAX,
        fVisible: true.into(),
        fSourceClientAreaOnly: false.into(),
        ..Default::default()
    }
}
#[cfg(target_os = "windows")]
fn live_thumbnail_frame_rect(width_logical: f64, height_logical: f64, scale_factor: f64) -> RECT {
    let width = (width_logical * scale_factor).round() as i32;
    let height = (height_logical * scale_factor).round() as i32;
    let side = (LIVE_PREVIEW_FRAME_SIDE_LOGICAL * scale_factor).round() as i32;
    let top = (LIVE_PREVIEW_FRAME_TOP_LOGICAL * scale_factor).round() as i32;
    let bottom = (LIVE_PREVIEW_FRAME_BOTTOM_LOGICAL * scale_factor).round() as i32;
    let frame = RECT {
        left: side,
        top,
        right: width - side,
        bottom: height - bottom,
    };
    if frame.right > frame.left && frame.bottom > frame.top {
        frame
    } else {
        RECT {
            left: 0,
            top: 0,
            right: width.max(0),
            bottom: height.max(0),
        }
    }
}
#[cfg(target_os = "windows")]
fn fit_source_in_destination_frame(frame: RECT, source_size: SIZE) -> RECT {
    let frame_width = (frame.right - frame.left).max(1);
    let frame_height = (frame.bottom - frame.top).max(1);
    let source_width = source_size.cx.max(1);
    let source_height = source_size.cy.max(1);
    let scale = f64::min(
        frame_width as f64 / source_width as f64,
        frame_height as f64 / source_height as f64,
    );
    let width = ((source_width as f64 * scale).round() as i32).clamp(1, frame_width);
    let height = ((source_height as f64 * scale).round() as i32).clamp(1, frame_height);
    let left = frame.left + ((frame_width - width) / 2);
    let top = frame.top + ((frame_height - height) / 2);
    RECT {
        left,
        top,
        right: left + width,
        bottom: top + height,
    }
}

#[cfg(all(test, target_os = "windows"))]
mod tests {
    use super::{
        allocate_next_task_preview_request_id, claim_hide, claim_show, clear_active_live_thumbnail,
        fit_source_in_destination_frame, live_thumbnail_frame_rect, live_thumbnail_properties,
        preview_position_from_host, preview_request_is_current, DWM_TNP_OPACITY,
        DWM_TNP_RECTDESTINATION, DWM_TNP_SOURCECLIENTAREAONLY, DWM_TNP_VISIBLE,
    };
    use tauri::{PhysicalPosition, PhysicalSize};
    use windows::Win32::Foundation::{RECT, SIZE};

    #[test]
    fn stale_preview_request_does_not_match_latest_request_id() {
        let state = super::TaskPreviewRuntimeState {
            ids: super::RequestIds::new(42),
            live_thumbnail: None,
        };
        assert!(preview_request_is_current(&state, 42));
        assert!(!preview_request_is_current(&state, 41));
    }
    #[test]
    fn request_hide_request_sequence_rejects_stale_hover_and_hide_generations() {
        let mut state = super::TaskPreviewRuntimeState::default();
        assert!(claim_show(&mut state, Some(10)).accepted);
        assert!(preview_request_is_current(&state, 10));
        assert!(claim_hide(&mut state, Some(11)).accepted);
        assert!(!preview_request_is_current(&state, 10));
        assert!(preview_request_is_current(&state, 11));
        assert!(claim_show(&mut state, Some(12)).accepted);
        assert!(!preview_request_is_current(&state, 10));
        assert!(!preview_request_is_current(&state, 11));
        assert!(preview_request_is_current(&state, 12));
        assert!(!claim_show(&mut state, Some(11)).accepted);
        assert!(preview_request_is_current(&state, 12));
    }
    #[test]
    fn clear_active_live_thumbnail_drops_stale_handle_from_state() {
        let mut state = super::TaskPreviewRuntimeState {
            ids: super::RequestIds::new(42),
            live_thumbnail: Some(super::LiveTaskThumbnail { handle: 0 }),
            ..Default::default()
        };
        clear_active_live_thumbnail(&mut state);
        assert!(state.live_thumbnail.is_none());
    }
    #[test]
    fn shared_allocator_advances_past_latest_and_prior_allocations() {
        let mut state = super::TaskPreviewRuntimeState {
            ids: super::RequestIds::new(42),
            ..Default::default()
        };
        assert_eq!(allocate_next_task_preview_request_id(&mut state), 43);
        assert_eq!(allocate_next_task_preview_request_id(&mut state), 44);
        assert!(claim_show(&mut state, Some(80)).accepted);
        assert_eq!(allocate_next_task_preview_request_id(&mut state), 81);
    }
    #[test]
    fn live_thumbnail_frame_scales_with_preview_window() {
        let frame = live_thumbnail_frame_rect(332.0, 228.0, 1.5);
        assert_eq!(
            frame,
            RECT {
                left: 18,
                top: 72,
                right: 480,
                bottom: 324
            }
        );
    }
    #[test]
    fn inset_lens_frame_matches_renderer_content_at_supported_scales() {
        for (scale, expected) in [
            (
                1.0,
                RECT {
                    left: 12,
                    top: 48,
                    right: 320,
                    bottom: 216,
                },
            ),
            (
                1.25,
                RECT {
                    left: 15,
                    top: 60,
                    right: 400,
                    bottom: 270,
                },
            ),
            (
                1.5,
                RECT {
                    left: 18,
                    top: 72,
                    right: 480,
                    bottom: 324,
                },
            ),
            (
                2.0,
                RECT {
                    left: 24,
                    top: 96,
                    right: 640,
                    bottom: 432,
                },
            ),
        ] {
            assert_eq!(
                live_thumbnail_frame_rect(332.0, 228.0, scale),
                expected,
                "scale {scale}"
            );
        }
    }

    #[test]
    fn inset_lens_aspect_fit_is_centered_and_bounded_for_portrait_wide_and_square() {
        for scale in [1.0, 1.25, 1.5, 2.0] {
            let frame = live_thumbnail_frame_rect(332.0, 228.0, scale);
            for source in [
                SIZE { cx: 1080, cy: 1920 },
                SIZE { cx: 3440, cy: 1440 },
                SIZE { cx: 1000, cy: 1000 },
            ] {
                let fitted = fit_source_in_destination_frame(frame, source);
                let width = fitted.right - fitted.left;
                let height = fitted.bottom - fitted.top;
                assert!(width > 0 && height > 0);
                assert!(fitted.left >= frame.left && fitted.top >= frame.top);
                assert!(fitted.right <= frame.right && fitted.bottom <= frame.bottom);
                assert!(((fitted.left - frame.left) - (frame.right - fitted.right)).abs() <= 1);
                assert!(((fitted.top - frame.top) - (frame.bottom - fitted.bottom)).abs() <= 1);
                assert!(width == frame.right - frame.left || height == frame.bottom - frame.top);
                assert!(
                    (width as f64 - height as f64 * source.cx as f64 / source.cy as f64).abs()
                        <= 2.0
                );
            }
        }
    }

    #[test]
    fn live_thumbnail_destination_preserves_source_aspect_ratio() {
        let frame = RECT {
            left: 4,
            top: 48,
            right: 324,
            bottom: 224,
        };
        let destination = fit_source_in_destination_frame(frame, SIZE { cx: 1920, cy: 1080 });
        assert_eq!(
            destination,
            RECT {
                left: 7,
                top: 48,
                right: 320,
                bottom: 224
            }
        );
    }
    #[test]
    fn preview_position_anchors_to_host_and_clamps_to_screen() {
        let (x, y, width, height) = preview_position_from_host(
            PhysicalPosition::new(0, 50),
            PhysicalSize::new(420, 32),
            PhysicalPosition::new(0, 0),
            PhysicalSize::new(1920, 1080),
            1.0,
            0.0,
            0.0,
        );

        // Host ends at 50 + 32; floating preview adds eight logical pixels.
        assert_eq!((x, y), (8, 90));
        assert_eq!((width, height), (332, 228));

        let (_, above_y, _, above_height) = preview_position_from_host(
            PhysicalPosition::new(0, 400),
            PhysicalSize::new(420, 32),
            PhysicalPosition::new(0, 0),
            PhysicalSize::new(1920, 1080),
            1.0,
            0.0,
            0.0,
        );
        assert_eq!(
            above_y + above_height as i32,
            392,
            "above preview floats eight pixels from host"
        );

        let (edge_x, edge_y, edge_width, edge_height) = preview_position_from_host(
            PhysicalPosition::new(1800, 50),
            PhysicalSize::new(420, 32),
            PhysicalPosition::new(0, 0),
            PhysicalSize::new(1920, 250),
            1.0,
            0.0,
            420.0,
        );
        assert_eq!(
            edge_x + edge_width as i32,
            1920 - 8,
            "right edge retains monitor padding"
        );
        assert_eq!(edge_y, 8, "short monitor clamps vertically to top padding");
        assert_eq!(edge_height, 228);
    }
    #[test]
    fn floating_preview_gap_scales_above_and_below_without_changing_monitor_clamp() {
        for scale in [1.0_f64, 1.1, 1.25, 1.3, 1.5, 2.0] {
            let gap = (8.0 * scale).round() as i32;
            let (_, above_y, _, height) = preview_position_from_host(
                PhysicalPosition::new(100, 800),
                PhysicalSize::new(840, 64),
                PhysicalPosition::new(0, 0),
                PhysicalSize::new(3840, 2160),
                scale,
                0.0,
                0.0,
            );
            assert_eq!(800 - above_y - height as i32, gap, "above scale {scale}");
            let (_, below_y, _, _) = preview_position_from_host(
                PhysicalPosition::new(100, 50),
                PhysicalSize::new(840, 64),
                PhysicalPosition::new(0, 0),
                PhysicalSize::new(3840, 2160),
                scale,
                0.0,
                0.0,
            );
            assert_eq!(below_y - 114, gap, "below scale {scale}");
            let (x, y, width, _) = preview_position_from_host(
                PhysicalPosition::new(3800, 50),
                PhysicalSize::new(840, 64),
                PhysicalPosition::new(0, 0),
                PhysicalSize::new(3840, 250),
                scale,
                0.0,
                420.0,
            );
            assert_eq!(x + width as i32, 3840 - 8, "right clamp scale {scale}");
            assert_eq!(y, 8, "short monitor top clamp scale {scale}");
        }
    }

    #[test]
    fn live_thumbnail_properties_make_destination_visible() {
        let rect = RECT {
            left: 1,
            top: 2,
            right: 3,
            bottom: 4,
        };
        let properties = live_thumbnail_properties(rect);
        let flags = properties.dwFlags;
        let opacity = properties.opacity;
        let destination = unsafe { std::ptr::addr_of!(properties.rcDestination).read_unaligned() };
        let visible = unsafe { std::ptr::addr_of!(properties.fVisible).read_unaligned() };
        let source_client_only =
            unsafe { std::ptr::addr_of!(properties.fSourceClientAreaOnly).read_unaligned() };
        assert_eq!(
            flags,
            DWM_TNP_RECTDESTINATION
                | DWM_TNP_VISIBLE
                | DWM_TNP_OPACITY
                | DWM_TNP_SOURCECLIENTAREAONLY
        );
        assert_eq!(destination.left, 1);
        assert_eq!(destination.top, 2);
        assert_eq!(destination.right, 3);
        assert_eq!(destination.bottom, 4);
        assert_eq!(opacity, u8::MAX);
        assert!(visible.as_bool());
        assert!(!source_client_only.as_bool());
    }
}

#[cfg(test)]
mod ordering_tests {
    use super::*;
    use std::cell::RefCell;

    #[derive(Default)]
    struct FakeSurface {
        calls: RefCell<Vec<String>>,
        fail_at: Option<&'static str>,
    }

    impl FakeSurface {
        fn record(&self, call: &str) -> Result<(), String> {
            self.calls.borrow_mut().push(call.to_string());
            if self.fail_at == Some(call) {
                Err(format!("{call} failed"))
            } else {
                Ok(())
            }
        }
    }

    impl PreviewSurface for FakeSurface {
        fn publish(&self, _payload: TaskPreviewPayload) -> Result<(), String> {
            self.record("publish")
        }
        fn place(&self, x: i32, y: i32) -> Result<(), String> {
            self.record(&format!("place:{x},{y}"))
        }
        fn reveal(&self) -> Result<(), String> {
            self.record("reveal")
        }
    }

    /// Takes the state lock from inside each window call: if `publish_if_current`
    /// held the runtime mutex across a window operation this would deadlock on
    /// `try_lock` (reported as a failed call).
    struct LockProbeSurface<'a> {
        state: &'a Mutex<TaskPreviewRuntimeState>,
        lock_free_during_calls: RefCell<Vec<bool>>,
    }

    impl PreviewSurface for LockProbeSurface<'_> {
        fn publish(&self, _payload: TaskPreviewPayload) -> Result<(), String> {
            self.lock_free_during_calls
                .borrow_mut()
                .push(self.state.try_lock().is_ok());
            Ok(())
        }
        fn place(&self, _x: i32, _y: i32) -> Result<(), String> {
            self.lock_free_during_calls
                .borrow_mut()
                .push(self.state.try_lock().is_ok());
            Ok(())
        }
        fn reveal(&self) -> Result<(), String> {
            self.lock_free_during_calls
                .borrow_mut()
                .push(self.state.try_lock().is_ok());
            Ok(())
        }
    }

    #[test]
    fn the_runtime_state_lock_is_never_held_across_a_window_call() {
        let state = state_with(4);
        let surface = LockProbeSurface {
            state: &state,
            lock_free_during_calls: RefCell::new(Vec::new()),
        };
        publish_if_current(&surface, &state, 4, payload(), 0, 0).unwrap();
        assert_eq!(*surface.lock_free_during_calls.borrow(), [true, true, true]);
    }

    fn payload() -> TaskPreviewPayload {
        TaskPreviewPayload {
            hwnd: "1".into(),
            title: "t".into(),
            process_name: "p".into(),
            icon_url: String::new(),
            is_minimized: false,
            gallery_nonce: None,
            preview_source: TaskPreviewSource::Unavailable,
            native_live_thumbnail_active: false,
            image_url: None,
            width: None,
            height: None,
            error: None,
        }
    }

    fn state_with(latest: u64) -> Mutex<TaskPreviewRuntimeState> {
        Mutex::new(TaskPreviewRuntimeState {
            ids: RequestIds::new(latest),
            ..Default::default()
        })
    }

    #[test]
    fn current_request_publishes_places_then_reveals_in_order() {
        let surface = FakeSurface::default();
        let state = state_with(5);
        publish_if_current(&surface, &state, 5, payload(), 10, 20).unwrap();
        assert_eq!(
            *surface.calls.borrow(),
            ["publish", "place:10,20", "reveal"]
        );
    }

    #[test]
    fn superseded_request_touches_no_window() {
        let surface = FakeSurface::default();
        let state = state_with(6);
        publish_if_current(&surface, &state, 5, payload(), 10, 20).unwrap();
        assert!(surface.calls.borrow().is_empty());
    }

    #[test]
    fn a_hide_queued_before_the_final_closure_wins_over_a_slow_capture() {
        // The capture is slow; the hover ends (hide id 8 claims the latest slot)
        // before the final UI-thread closure of show 7 gets its turn.
        let state = state_with(7);
        let surface = FakeSurface::default();
        let mut queue: Vec<Box<dyn FnOnce() + '_>> = Vec::new();
        queue.push(Box::new(|| {
            publish_if_current(&surface, &state, 7, payload(), 1, 2).unwrap();
        }));
        {
            let mut guard = state.lock().unwrap();
            assert!(claim_hide(&mut guard, Some(8)).accepted);
        }
        for job in queue {
            job();
        }
        assert!(
            surface.calls.borrow().is_empty(),
            "a late show must never resurrect the preview after a newer hide"
        );
    }

    #[test]
    fn a_hide_after_the_final_closure_is_ordered_after_the_show() {
        let state = state_with(7);
        let surface = FakeSurface::default();
        publish_if_current(&surface, &state, 7, payload(), 1, 2).unwrap();
        {
            let mut guard = state.lock().unwrap();
            assert!(claim_hide(&mut guard, Some(8)).accepted);
            assert!(!preview_request_is_current(&guard, 7));
        }
        assert_eq!(surface.calls.borrow().len(), 3, "show completed first");
    }

    #[test]
    fn publish_failure_releases_the_live_thumbnail_of_the_current_request() {
        for failing in ["publish", "place:1,2", "reveal"] {
            let surface = FakeSurface {
                fail_at: Some(failing),
                ..Default::default()
            };
            let state = state_with(3);
            state.lock().unwrap().live_thumbnail = Some(LiveTaskThumbnail {
                #[cfg(target_os = "windows")]
                handle: 0,
            });
            let error = publish_if_current(&surface, &state, 3, payload(), 1, 2).unwrap_err();
            assert!(error.contains(failing));
            assert!(state.lock().unwrap().live_thumbnail.is_none());
        }
    }
}
