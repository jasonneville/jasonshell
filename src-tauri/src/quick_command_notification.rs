//! Completion admission, notification-window lifecycle, and scoped IPC.

use crate::completion_sound::completion_sound_resource;
use crate::ipc::IpcError;
use crate::sync_ext::LockExt;
use crate::{
    contracts::{commands, events},
    graceful_exit,
    quick_command_notification_queue::{Banner, BannerAction, BannerStatus, Queue, RunTarget},
    shell_windows::{COMMAND_PANEL_LABEL, QUICK_COMMAND_NOTIFICATION_LABEL, TOP_BAR_LABEL},
    stack_popup::{authorize_stack_command, CallerAuthError, StackCommandAuth},
};
use serde::Serialize;
use std::{
    sync::{
        atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering},
        mpsc, Arc, Mutex,
    },
    time::{Duration, Instant},
};
use tauri::{
    ipc::{Channel, JavaScriptChannelId},
    AppHandle, Emitter, EventTarget, Manager, Webview, WebviewWindow,
};
use windows::Win32::{
    Foundation::{HWND, RECT},
    UI::WindowsAndMessaging::{
        GetWindowRect, IsIconic, IsWindow, IsWindowVisible, SetWindowPos, ShowWindow, HWND_TOPMOST,
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SW_HIDE,
    },
};

const DISPLAY_RECHECK: Duration = Duration::from_millis(250);

#[derive(Default)]
pub(crate) struct Runtime {
    queue: Mutex<Queue>,
    target: Mutex<Option<RunTarget>>,
    renderer: Mutex<Option<Renderer>>,
    timer: Mutex<Option<WakeTimer>>,
    audio: Mutex<Option<AudioWorker>>,
    drive_pending: AtomicBool,
    overlay_available: AtomicBool,
    panel_hwnd: AtomicIsize,
    panel_epoch: AtomicU64,
}

struct Renderer {
    channel: Channel<()>,
    last_pull: Option<String>,
    wake_pending: bool,
}

struct AudioWorker {
    send: mpsc::SyncSender<String>,
    cancelled: Arc<AtomicBool>,
}

impl Drop for AudioWorker {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Release);
    }
}

struct WakeTimer {
    deadline: Instant,
    _cancel_on_drop: mpsc::Sender<()>,
}

#[derive(Serialize, Clone)]
struct Wake<'a> {
    id: &'a str,
}

pub(crate) struct CompletionSample {
    status: BannerStatus,
    panel_epoch: u64,
}

/// The notification window is lazy: nothing is built here. It is created (`prepare`) when the first
/// completion is admitted and torn down again after it has been idle, so admission is always
/// available and only the completion cue worker starts at startup.
pub(crate) fn install(app: &AppHandle) {
    let runtime = app.state::<Runtime>();
    runtime.overlay_available.store(true, Ordering::Release);
    *runtime.audio.lock_or_recover() = start_audio_worker(app);
}

/// A banner is queued, offered or on screen: the window that presents it must not be torn down.
pub(crate) fn has_pending_banner(app: &AppHandle) -> bool {
    app.try_state::<Runtime>()
        .is_some_and(|runtime| runtime.queue.lock_or_recover().has_work())
}

/// The command panel is lazy: it is created on first open, so its HWND is recorded here at
/// creation instead of at startup. Until then there is no panel and nothing covers a banner.
pub(crate) fn panel_created(panel: &WebviewWindow) {
    if let Ok(hwnd) = panel.hwnd() {
        panel
            .app_handle()
            .state::<Runtime>()
            .panel_hwnd
            .store(hwnd.0 as isize, Ordering::Release);
    }
}

pub(crate) fn retire_window(app: &AppHandle, label: &str) {
    let runtime = app.state::<Runtime>();
    if label == QUICK_COMMAND_NOTIFICATION_LABEL {
        // The banner window is lazy and idle-torn-down: its destruction is routine and the next
        // admitted completion builds a new one. Only the dead document's registration goes, never the
        // queue (a completion admitted while the teardown ran is still presented by the new window)
        // and never the cue worker.
        let previous = runtime.renderer.lock_or_recover().take();
        drop(previous);
        return;
    }
    runtime.panel_hwnd.store(PANEL_RETIRED, Ordering::Release);
    shutdown(app);
}

/// `panel_hwnd` before the lazy panel exists: nothing is covering a banner.
const PANEL_ABSENT: isize = 0;
/// `panel_hwnd` after the panel's window was destroyed: not a window, so never "hidden".
const PANEL_RETIRED: isize = -1;

fn panel_hidden(runtime: &Runtime) -> bool {
    let raw = runtime.panel_hwnd.load(Ordering::Acquire);
    if raw == PANEL_ABSENT {
        return true;
    }
    let hwnd = HWND(raw as *mut _);
    // SAFETY: these are read-only Win32 queries on the panel's own HWND (re-checked with IsWindow).
    unsafe {
        IsWindow(Some(hwnd)).as_bool()
            && (!IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool())
    }
}

pub(crate) fn sample_completion(
    app: &AppHandle,
    exit_code: Option<i32>,
    stopped: bool,
) -> Option<CompletionSample> {
    let runtime = app.try_state::<Runtime>()?;
    if !runtime.overlay_available.load(Ordering::Acquire) {
        return None;
    }
    let panel_epoch = runtime.panel_epoch.load(Ordering::Acquire);
    let status = BannerStatus::eligible(
        exit_code,
        stopped,
        panel_hidden(&runtime),
        graceful_exit::is_exit_accepted(app),
    )?;
    Some(CompletionSample {
        status,
        panel_epoch,
    })
}

pub fn complete(
    app: &AppHandle,
    sample: CompletionSample,
    target: RunTarget,
    label: String,
    saved: bool,
) {
    // Listed in the notification center whether or not the banner below is later suppressed.
    crate::notification_center::record_quick_command_completion(
        app,
        &label,
        sample.status == BannerStatus::Success,
        target.clone(),
    );
    let runtime = app.state::<Runtime>();
    let accepted = graceful_exit::while_running(app, || {
        let mut queue = runtime.queue.lock_or_recover();
        runtime.panel_epoch.load(Ordering::Acquire) == sample.panel_epoch
            && runtime.overlay_available.load(Ordering::Acquire)
            && queue.enqueue(target, label, sample.status, saved)
    })
    .unwrap_or(false);
    if accepted {
        present_when_window_ready(app);
    }
}

/// The notification window is lazy, so an admitted banner first needs one. Builds it (hidden) and
/// waits for its renderer, then drives the queue; the renderer's own registration drives it again.
/// A window that cannot be built (or exit began) drops the admitted banners: a missed banner is
/// not worth a stuck queue, and the completion is already listed in the notification center.
fn present_when_window_ready(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        match crate::lazy_windows::prepare(&app, QUICK_COMMAND_NOTIFICATION_LABEL).await {
            Ok(()) => schedule_drive(&app),
            Err(_) => clear_queue(&app.state::<Runtime>()),
        }
    });
}

fn schedule_drive(app: &AppHandle) {
    let runtime = app.state::<Runtime>();
    if runtime.drive_pending.swap(true, Ordering::AcqRel) {
        return;
    }
    let dispatch = app.clone();
    if app
        .run_on_main_thread(move || {
            dispatch
                .state::<Runtime>()
                .drive_pending
                .store(false, Ordering::Release);
            drive(&dispatch);
        })
        .is_err()
    {
        runtime.drive_pending.store(false, Ordering::Release);
        clear_queue(&runtime);
    }
}

fn sync_timer(app: &AppHandle, runtime: &Runtime, deadline: Option<Instant>) -> bool {
    let mut timer = runtime.timer.lock_or_recover();
    if timer.as_ref().map(|timer| timer.deadline) == deadline {
        return true;
    }
    *timer = None;
    let Some(deadline) = deadline else {
        return true;
    };
    let (tx, rx) = mpsc::channel();
    let app = app.clone();
    if std::thread::Builder::new()
        .name("jasonshell-command-banner-timer".into())
        .spawn(move || loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                schedule_drive(&app);
                return;
            }
            if !matches!(
                rx.recv_timeout(remaining.min(DISPLAY_RECHECK)),
                Err(mpsc::RecvTimeoutError::Timeout)
            ) {
                return;
            }
            schedule_drive(&app);
        })
        .is_err()
    {
        return false;
    }
    *timer = Some(WakeTimer {
        deadline,
        _cancel_on_drop: tx,
    });
    true
}

fn clear_queue(runtime: &Runtime) {
    runtime.queue.lock_or_recover().clear();
    *runtime.timer.lock_or_recover() = None;
}

fn notify_projection(runtime: &Runtime, id: Option<&str>) -> bool {
    let channel = runtime
        .renderer
        .lock_or_recover()
        .as_mut()
        .and_then(|renderer| {
            if renderer.wake_pending || renderer.last_pull.as_deref() == id {
                return None;
            }
            renderer.wake_pending = true;
            Some(renderer.channel.clone())
        });
    if let Some(channel) = channel {
        // No payload, no app-wide listener: the Channel is bound to the invoking webview.
        if channel.send(()).is_err() {
            forget_renderer(runtime);
            return false;
        }
    }
    true
}

fn forget_renderer(runtime: &Runtime) {
    // Dropping a Channel evaluates its end marker in the webview. Release the
    // state lock first, and never wait for the renderer's callback.
    let previous = runtime.renderer.lock_or_recover().take();
    clear_queue(runtime);
    drop(previous);
}

/// A lazy window's document started (re)loading. The first start of a fresh window has no registered
/// renderer yet: the banner admitted before the window was built must survive it. Only a reload after
/// a registration fences the old document and drops the queue.
pub(crate) fn renderer_navigating(app: &AppHandle) {
    forget_registered_renderer(&app.state::<Runtime>());
    hide(app);
}

/// Drops the queue only when a renderer had registered. Returns whether it did.
fn forget_registered_renderer(runtime: &Runtime) -> bool {
    let previous = runtime.renderer.lock_or_recover().take();
    let registered = previous.is_some();
    if registered {
        clear_queue(runtime);
    }
    drop(previous);
    registered
}

fn drive(app: &AppHandle) {
    let runtime = app.state::<Runtime>();
    if graceful_exit::is_exit_accepted(app) || !panel_hidden(&runtime) {
        clear_queue(&runtime);
        hide(app);
        let _ = notify_projection(&runtime, None);
        return;
    }
    let renderer_ready = runtime.renderer.lock_or_recover().is_some();
    // At most one current plus three waiting. Bound one UI turn even if new
    // completions arrive while failed presentations are being discarded.
    for _ in 0..4 {
        let mut queue = runtime.queue.lock_or_recover();
        let now = Instant::now();
        let projection = queue
            .offer(now, renderer_ready)
            .map(|banner| banner.id.clone());
        let candidate = queue.ready_to_show(now).map(|banner| banner.id.clone());
        let visible = queue.banner().is_some();
        let deadline = queue.wake_at();
        drop(queue);
        if let Some(id) = candidate {
            if show_candidate(app, &runtime, &id) {
                return;
            }
            continue;
        }
        if visible && !position_window(app, false) {
            clear_queue(&runtime);
            hide(app);
            let _ = notify_projection(&runtime, None);
            return;
        }
        if !visible {
            hide(app);
        }
        if !sync_timer(app, &runtime, deadline) {
            clear_queue(&runtime);
            hide(app);
            let _ = notify_projection(&runtime, None);
            return;
        }
        if !notify_projection(&runtime, projection.as_deref()) {
            hide(app);
        }
        return;
    }
    // A newer admission during the loop already requested another drive.
    let _ = sync_timer(app, &runtime, None);
    let _ = notify_projection(&runtime, None);
}

fn show_candidate(app: &AppHandle, runtime: &Runtime, id: &str) -> bool {
    if !panel_hidden(runtime) || graceful_exit::is_exit_accepted(app) {
        clear_queue(runtime);
        hide(app);
        return false;
    }
    if !runtime
        .queue
        .lock_or_recover()
        .ready_to_show(Instant::now())
        .is_some_and(|banner| banner.id == id)
    {
        return false;
    }
    // Do Not Disturb, or a Windows quiet state while following Focus Assist: the banner and its chime are dropped, not
    // queued for later. The completion is already listed in the notification center.
    let (do_not_disturb, follow_focus_assist) = crate::notification_center::banner_preferences(app);
    if crate::notification_center::should_suppress_banner(
        do_not_disturb,
        follow_focus_assist,
        crate::notification_center::query_user_notification_state(),
    ) {
        runtime
            .queue
            .lock_or_recover()
            .settle_show(id, false, Instant::now());
        return false;
    }
    let shown = position_window(app, true);
    let mut queue = runtime.queue.lock_or_recover();
    let confirmed = queue.settle_show(id, shown, Instant::now());
    let deadline = queue.wake_at();
    drop(queue);
    if !confirmed || !sync_timer(app, runtime, deadline) || graceful_exit::is_exit_accepted(app) {
        if confirmed {
            clear_queue(runtime);
        }
        hide(app);
        return false;
    }
    if graceful_exit::is_exit_accepted(app) {
        return true;
    }
    if let Some(audio) = runtime.audio.lock_or_recover().as_ref() {
        // Cached settings only: no disk I/O on the playback path. Missing cache plays the default.
        let selected = crate::settings::cached_shell_settings(app)
            .map(|settings| settings.quick_commands.completion_sound.clone())
            .unwrap_or_default();
        let _ = audio.send.try_send(selected);
    }
    true
}

fn hide(app: &AppHandle) {
    // Through the registry so the idle clock restarts; an absent window is already hidden.
    if let Some(hwnd) = crate::lazy_windows::hide(app, QUICK_COMMAND_NOTIFICATION_LABEL)
        .and_then(|window| window.hwnd().ok())
    {
        // SAFETY: HWND comes from the managed overlay; hiding never activates it.
        let _ = unsafe { ShowWindow(HWND(hwnd.0), SW_HIDE) };
    }
}

fn position_window(app: &AppHandle, initial: bool) -> bool {
    let placement = (|| {
        let window = app.get_webview_window(QUICK_COMMAND_NOTIFICATION_LABEL)?;
        let hwnd = HWND(window.hwnd().ok()?.0);
        let monitor = app.primary_monitor().ok()??;
        let work = monitor.work_area();
        let top = app.get_webview_window(TOP_BAR_LABEL)?;
        let top_position = top.outer_position().ok()?;
        let top_size = top.outer_size().ok()?;
        let top_bottom = top_position
            .y
            .checked_add(i32::try_from(top_size.height).ok()?)?;
        let scale = monitor.scale_factor();
        let width = (crate::shell_windows::QUICK_COMMAND_NOTIFICATION_WIDTH * scale).round() as i32;
        let height =
            (crate::shell_windows::QUICK_COMMAND_NOTIFICATION_HEIGHT * scale).round() as i32;
        let gap = (12.0 * scale).round() as i32;
        let top_inset =
            (crate::shell_windows::QUICK_COMMAND_NOTIFICATION_INSET * scale).round() as i32;
        let right = work
            .position
            .x
            .checked_add(i32::try_from(work.size.width).ok()?)?;
        let bottom = work
            .position
            .y
            .checked_add(i32::try_from(work.size.height).ok()?)?;
        let x = right
            .checked_sub(width)?
            .checked_sub(gap)?
            .max(work.position.x);
        // Keep the painted card at its original gap while the badge sits above it.
        let y = top_bottom
            .max(work.position.y)
            .checked_add(gap.checked_sub(top_inset)?.max(0))?;
        if width <= 0
            || height <= 0
            || x.checked_add(width)? > right
            || y.checked_add(height)? > bottom
        {
            return None;
        }
        Some((hwnd, x, y, width, height))
    })();
    let Some((hwnd, x, y, width, height)) = placement else {
        return false;
    };
    // SAFETY: local RECT and live managed overlay; only nonactivating window moves.
    unsafe {
        if initial {
            // Move the hidden HWND onto the target monitor before final sizing,
            // so synchronous DPI handling cannot override the authoritative rect.
            let _ = ShowWindow(hwnd, SW_HIDE);
            if SetWindowPos(hwnd, Some(HWND_TOPMOST), x, y, 1, 1, SWP_NOACTIVATE).is_err() {
                return false;
            }
        }
        let mut rect = RECT::default();
        let matches = |rect: &RECT| {
            (
                rect.left,
                rect.top,
                rect.right - rect.left,
                rect.bottom - rect.top,
            ) == (x, y, width, height)
        };
        if (GetWindowRect(hwnd, &mut rect).is_err() || !matches(&rect))
            && (SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                x,
                y,
                width,
                height,
                SWP_NOACTIVATE,
            )
            .is_err()
                || GetWindowRect(hwnd, &mut rect).is_err()
                || !matches(&rect))
        {
            return false;
        }
        if initial {
            // Unlike ShowWindow, this does not inherit startup activation flags.
            if SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
            )
            .is_err()
            {
                return false;
            }
        }
        IsWindowVisible(hwnd).as_bool()
    }
}

fn start_audio_worker(app: &AppHandle) -> Option<AudioWorker> {
    // One worker serializes accepted cues; slow/missing audio never blocks UI.
    let (send, receive) = mpsc::sync_channel::<String>(4);
    let cancelled = Arc::new(AtomicBool::new(false));
    let stop = cancelled.clone();
    // Resolve the bundled resource base once; the thread must not keep the app handle alive.
    let base = app
        .path()
        .resolve("resources", tauri::path::BaseDirectory::Resource)
        .ok()?;
    std::thread::Builder::new()
        .name("jasonshell-command-banner-audio".into())
        .spawn(move || {
            use std::os::windows::ffi::OsStrExt;
            use windows::{
                core::PCWSTR,
                Win32::Media::Audio::{PlaySoundW, SND_FILENAME, SND_NODEFAULT, SND_SYNC},
            };
            let mut selected = String::new();
            while receive.recv().map(|id| selected = id).is_ok() && !stop.load(Ordering::Acquire) {
                let resource = completion_sound_resource(&selected);
                let path = base.join(resource.strip_prefix("resources/").unwrap_or(resource));
                let path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
                // SAFETY: the terminated filename buffer stays valid for synchronous playback.
                let _ = unsafe {
                    PlaySoundW(
                        PCWSTR(path.as_ptr()),
                        None,
                        SND_SYNC | SND_FILENAME | SND_NODEFAULT,
                    )
                };
            }
        })
        .ok()?;
    Some(AudioWorker { send, cancelled })
}

fn authorize(
    window: &WebviewWindow,
    command: &'static str,
    callers: &'static [&'static str],
) -> Result<(), String> {
    authorize_stack_command(
        window,
        StackCommandAuth::AllowedCallers { command, callers },
    )
    .map_err(CallerAuthError::into_string)
}

/// The renderer's registration channel. Deserializes through tauri's raw
/// `JavaScriptChannelId` and presents itself to the bindings as its wire string (`Channel.toJSON()`).
pub(crate) struct NotificationChannel(JavaScriptChannelId);

impl<'de> serde::Deserialize<'de> for NotificationChannel {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        JavaScriptChannelId::deserialize(deserializer).map(Self)
    }
}

impl specta::Type for NotificationChannel {
    fn definition(types: &mut specta::Types) -> specta::datatype::DataType {
        // On the wire a JS `Channel` serializes to its `__CHANNEL__:<id>` string.
        <String as specta::Type>::definition(types)
    }
}

#[tauri::command]
#[specta::specta]
pub(crate) fn get_quick_command_notification(
    window: WebviewWindow,
    webview: Webview,
    channel: Option<NotificationChannel>,
    rendered_id: Option<String>,
) -> Result<Option<Banner>, IpcError> {
    authorize(
        &window,
        commands::GET_QUICK_COMMAND_NOTIFICATION,
        &[QUICK_COMMAND_NOTIFICATION_LABEL],
    )?;
    if webview.label() != QUICK_COMMAND_NOTIFICATION_LABEL {
        return Err("notification unavailable".into());
    }
    let app = window.app_handle();
    if graceful_exit::is_exit_accepted(app) {
        return Ok(None);
    }
    let runtime = app.state::<Runtime>();
    let registering = channel.is_some();
    if let Some(channel) = channel {
        let next = Renderer {
            channel: channel.0.channel_on(webview),
            last_pull: None,
            wake_pending: false,
        };
        let previous = runtime.renderer.lock_or_recover().replace(next);
        if previous.is_some() {
            // Any previous document's offer/ACK is fenced by a new registration.
            clear_queue(&runtime);
            hide(app);
        }
        drop(previous);
    }
    let mut renderer_guard = runtime.renderer.lock_or_recover();
    let Some(renderer) = renderer_guard.as_mut() else {
        return Ok(None);
    };
    let mut queue = runtime.queue.lock_or_recover();
    let now = Instant::now();
    if !registering {
        if let Some(id) = rendered_id.filter(|id| renderer.last_pull.as_ref() == Some(id)) {
            let _ = queue.acknowledge(&id, now);
        }
    }
    let projection = queue.offer(now, true).cloned();
    renderer.wake_pending = false;
    renderer.last_pull = projection.as_ref().map(|banner| banner.id.clone());
    drop(queue);
    drop(renderer_guard);
    schedule_drive(app);
    Ok(projection)
}

#[tauri::command]
#[specta::specta]
pub(crate) fn act_on_quick_command_notification(
    window: WebviewWindow,
    id: String,
    action: BannerAction,
) -> Result<(), IpcError> {
    authorize(
        &window,
        commands::ACT_ON_QUICK_COMMAND_NOTIFICATION,
        &[QUICK_COMMAND_NOTIFICATION_LABEL],
    )?;
    let app = window.app_handle();
    if graceful_exit::is_exit_accepted(app) {
        return Ok(());
    }
    let runtime = app.state::<Runtime>();
    if !runtime
        .queue
        .lock_or_recover()
        .act(&id, action, Instant::now())
    {
        return Ok(());
    }
    if matches!(action, BannerAction::Open) {
        let _ = app.emit_to(
            EventTarget::webview_window(TOP_BAR_LABEL),
            events::QUICK_COMMAND_NOTIFICATION_OPEN_PANEL,
            Wake { id: &id },
        );
    }
    // Pause/Resume only re-sync the native timer; they never retire or open.
    schedule_drive(app);
    Ok(())
}

pub(crate) fn claim_open(window: &WebviewWindow, id: &str) -> Result<RunTarget, String> {
    authorize(window, commands::SHOW_COMMAND_PANEL, &[TOP_BAR_LABEL])?;
    let app = window.app_handle();
    let runtime = app.state::<Runtime>();
    graceful_exit::while_running(app, || {
        runtime
            .queue
            .lock_or_recover()
            .claim_open(id, Instant::now())
    })?
    .ok_or_else(|| "notification no longer available".into())
}

pub(crate) fn panel_shown(app: &AppHandle, panel: &WebviewWindow, target: Option<RunTarget>) {
    let runtime = app.state::<Runtime>();
    runtime.panel_epoch.fetch_add(1, Ordering::AcqRel);
    clear_queue(&runtime);
    hide(app);
    let _ = notify_projection(&runtime, None);
    {
        let mut pending = runtime.target.lock_or_recover();
        *pending = target;
        if pending.is_none() {
            return;
        }
    }
    let _ = panel.emit_to(
        EventTarget::webview_window(COMMAND_PANEL_LABEL),
        events::COMMAND_PANEL_NOTIFICATION_TARGET,
        (),
    );
}

pub(crate) fn panel_show_failed(app: &AppHandle) {
    schedule_drive(app);
}

pub(crate) fn panel_hidden_clear_target(app: &AppHandle) {
    let runtime = app.state::<Runtime>();
    *runtime.target.lock_or_recover() = None;
}

#[tauri::command]
#[specta::specta]
pub(crate) fn take_quick_command_notification_target(
    window: WebviewWindow,
) -> Result<Option<RunTarget>, IpcError> {
    authorize(
        &window,
        commands::TAKE_QUICK_COMMAND_NOTIFICATION_TARGET,
        &[COMMAND_PANEL_LABEL],
    )?;
    let app = window.app_handle();
    let runtime = app.state::<Runtime>();
    if graceful_exit::is_exit_accepted(app) || !window.is_visible().unwrap_or(false) {
        return Ok(None);
    }
    let mut pending = runtime.target.lock_or_recover();
    Ok(pending.take())
}

pub(crate) fn shutdown(app: &AppHandle) {
    let runtime = app.state::<Runtime>();
    *runtime.audio.lock_or_recover() = None;
    panel_hidden_clear_target(app);
    let dispatch = app.clone();
    // Shutdown always drops the queue, registered renderer or not.
    let _ = app.run_on_main_thread(move || {
        forget_renderer(&dispatch.state::<Runtime>());
        hide(&dispatch);
    });
}

#[cfg(test)]
mod navigation_tests {
    use super::*;

    fn admit(runtime: &Runtime) {
        assert!(runtime.queue.lock_or_recover().enqueue(
            RunTarget {
                command_id: "build".into(),
                run_id: "1".into(),
                focus_inputs: false,
            },
            "Build".into(),
            BannerStatus::Success,
            true,
        ));
    }

    fn register(runtime: &Runtime) {
        *runtime.renderer.lock_or_recover() = Some(Renderer {
            channel: Channel::new(|_| Ok(())),
            last_pull: None,
            wake_pending: false,
        });
    }

    #[test]
    fn the_first_page_start_of_a_fresh_window_keeps_the_admitted_banner() {
        let runtime = Runtime::default();
        admit(&runtime);
        assert!(!forget_registered_renderer(&runtime));
        assert!(runtime.queue.lock_or_recover().has_work());
    }

    #[test]
    fn a_reload_after_registration_fences_the_old_document_and_clears_the_queue() {
        let runtime = Runtime::default();
        admit(&runtime);
        register(&runtime);
        assert!(forget_registered_renderer(&runtime));
        assert!(!runtime.queue.lock_or_recover().has_work());
        assert!(runtime.renderer.lock_or_recover().is_none());
        // A second start finds nothing registered and nothing to clear.
        admit(&runtime);
        assert!(!forget_registered_renderer(&runtime));
        assert!(runtime.queue.lock_or_recover().has_work());
    }
}
