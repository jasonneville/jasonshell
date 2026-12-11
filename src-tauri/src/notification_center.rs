//! Notification center and Do Not Disturb (PRD-32 / BB-09 / WIN-25).
//!
//! A bounded, in-memory, newest-first list of notifications: the Windows toasts the user-notification listener can
//! read (only when Windows granted access, fed by the existing poller in `task_windows::notifications`) and
//! JasonShell's own Quick Command completions. Notification text is untrusted app content: it lives in memory only, is
//! sanitized and capped by the pure model, reaches only the top bar and the flyout through the `notification-center`
//! feed topic, and is never persisted or logged.
//!
//! Do Not Disturb is a shell setting (`notifications.doNotDisturb`). It suppresses JasonShell's own banner and chime
//! only; Windows Focus Assist is read (never set) and may also suppress them when `followFocusAssist` is on.

mod model;

use model::{
    focus_assist_from_quns, jasonshell_entry_id, sanitize_text, windows_entry_id, ActivationPlan,
    ActivationTarget, InFlightIds, NotificationStore, PendingOpens, MAX_TITLE_CHARS,
};
pub use model::{
    should_suppress_banner, AccessState, FocusAssist, NotificationCenterSnapshot,
    NotificationEntry, NotificationSource,
};

use crate::ipc::IpcError;
use crate::quick_command_notification_queue::RunTarget;
use crate::surface_hide::{request_hide, Outcome, Reason};
use crate::sync_ext::LockExt;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter, EventTarget, Manager, PhysicalPosition, WebviewWindow};

use crate::shell_windows::{
    NOTIFICATION_CENTER_LABEL, NOTIFICATION_CENTER_WIDTH_LOGICAL, TOP_BAR_LABEL,
};

pub const NOTIFICATION_CENTER_OPEN_EVENT: &str = "notification-center:open";
pub const NOTIFICATION_CENTER_CLOSED_EVENT: &str = "notification-center:closed";
const NOTIFICATION_CENTER_MARGIN_PHYSICAL: i32 = 0;
/// Activated Quick Command runs waiting for the top bar's `show_command_panel` claim. A claim normally follows within
/// milliseconds; the bound only keeps a never-claimed one from growing the list.
const MAX_PENDING_PANEL_OPENS: usize = 8;
/// Shown for JasonShell's own entries.
const JASONSHELL_APP_NAME: &str = "JasonShell";
/// Room kept for the " finished" / " failed" suffix of a Quick Command title.
const COMPLETION_SUFFIX_CHARS: usize = 10;

struct Center {
    store: NotificationStore,
    access: AccessState,
    focus: FocusAssist,
    next_seq: u64,
    /// Run targets of the listed Quick Command completions, keyed by the store's `QuickCommandRun` key. Kept out of
    /// the pure model (it is not `std`-only) and out of the feed; pruned to the listed entries.
    run_targets: HashMap<String, RunTarget>,
    /// Activated runs the top bar has been told to open, claimed once by `claim_panel_open`.
    pending_opens: PendingOpens<RunTarget>,
    /// Entry ids whose activation is running (a repeat click is a no-op).
    in_flight: InFlightIds,
}

static CENTER: OnceLock<Mutex<Center>> = OnceLock::new();
static APP: OnceLock<AppHandle> = OnceLock::new();
/// Last Do Not Disturb value the feed was told about, so a settings save republishes only on a change.
static LAST_DND: AtomicBool = AtomicBool::new(false);

fn center() -> &'static Mutex<Center> {
    CENTER.get_or_init(|| {
        Mutex::new(Center {
            store: NotificationStore::new(),
            access: AccessState::Unknown,
            focus: FocusAssist::Unknown,
            next_seq: 1,
            run_targets: HashMap::new(),
            pending_opens: PendingOpens::new(MAX_PENDING_PANEL_OPENS),
            in_flight: InFlightIds::default(),
        })
    })
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
        })
}

/// Hands the center the app handle the poller needs to republish the topic. Idempotent.
pub(crate) fn install(app: &AppHandle) {
    let _ = APP.set(app.clone());
    LAST_DND.store(
        crate::settings::cached_shell_settings(app)
            .is_ok_and(|settings| settings.notifications.do_not_disturb),
        Ordering::Release,
    );
}

fn publish() {
    if let Some(app) = APP.get() {
        crate::state_feed::notify(app, crate::state_feed::StateTopic::NotificationCenter);
    }
}

/// Called from the settings write path (lock held): a Do Not Disturb change republishes the topic.
pub(crate) fn note_settings_saved(app: &AppHandle, do_not_disturb: bool) {
    if LAST_DND.swap(do_not_disturb, Ordering::AcqRel) != do_not_disturb {
        crate::state_feed::notify(app, crate::state_feed::StateTopic::NotificationCenter);
    }
}

/// The raw `QUERY_USER_NOTIFICATION_STATE`, or -1 when Windows cannot answer (never suppresses on its own).
#[cfg(windows)]
pub(crate) fn query_user_notification_state() -> i32 {
    use windows::Win32::UI::Shell::SHQueryUserNotificationState;
    // SAFETY: no arguments; the call only reads the shell's notification state.
    unsafe { SHQueryUserNotificationState() }.map_or(-1, |state| state.0)
}

#[cfg(not(windows))]
pub(crate) fn query_user_notification_state() -> i32 {
    -1
}

/// `(doNotDisturb, followFocusAssist)` from the cached settings (no I/O). Unreadable settings use the defaults.
pub(crate) fn banner_preferences(app: &AppHandle) -> (bool, bool) {
    crate::settings::cached_shell_settings(app).map_or((false, true), |settings| {
        (
            settings.notifications.do_not_disturb,
            settings.notifications.follow_focus_assist,
        )
    })
}

/// The feed snapshot. Does one cheap shell query for Focus Assist; no other I/O.
pub(crate) fn snapshot(app: &AppHandle) -> NotificationCenterSnapshot {
    let (do_not_disturb, _) = banner_preferences(app);
    let focus = focus_assist_from_quns(query_user_notification_state());
    let center = center().lock_or_recover();
    center.store.snapshot(center.access, do_not_disturb, focus)
}

// ------------------------------------------------------------------ poller glue

/// Records the listener's access outcome; republishes when it changed.
pub(crate) fn note_access(access: AccessState) {
    let changed = {
        let mut center = center().lock_or_recover();
        let changed = center.access != access;
        center.access = access;
        changed
    };
    if changed {
        publish();
    }
}

/// Whether the Windows toast is already listed, or remembered as evicted, dismissed or cleared while Windows still
/// holds it (so the poller neither re-reads its text every second nor lists it again).
pub(crate) fn has_windows_entry(app_id: &str, toast_id: u32) -> bool {
    center()
        .lock_or_recover()
        .store
        .knows(&windows_entry_id(app_id, toast_id))
}

/// Reads Focus Assist and republishes only when it changed. Runs from the poller tick even without listener access.
pub(crate) fn refresh_focus() {
    let focus = focus_assist_from_quns(query_user_notification_state());
    let changed = {
        let mut center = center().lock_or_recover();
        let changed = center.focus != focus;
        center.focus = focus;
        changed
    };
    if changed {
        publish();
    }
}

/// The id a Windows toast is listed under.
pub(crate) fn windows_id(app_id: &str, toast_id: u32) -> String {
    windows_entry_id(app_id, toast_id)
}

/// One poll's worth of Windows toasts: adds the new entries, drops the Windows entries no longer present, tracks the
/// Focus Assist state, and republishes the topic only when something changed. The first poll after startup lists what
/// the Action Center already held as read: only toasts that arrive afterwards raise the unread badge.
pub(crate) fn apply_windows_poll(
    new_entries: Vec<(NotificationEntry, String)>,
    present: &HashSet<String>,
    initial: bool,
) {
    let focus = focus_assist_from_quns(query_user_notification_state());
    let changed = {
        let mut center = center().lock_or_recover();
        let mut changed = false;
        // Each toast remembers the full app id (never hashed, never in the feed) so a click can bring the app forward.
        for (entry, app_id) in new_entries {
            changed |= center
                .store
                .push_with_target(entry, ActivationTarget::WindowsApp { app_id });
        }
        if initial {
            center.store.mark_read(now_ms());
        }
        changed |= !center.store.reconcile(present).is_empty();
        if center.focus != focus {
            center.focus = focus;
            changed = true;
        }
        changed
    };
    if changed {
        publish();
    }
}

/// A Quick Command finished: lists "<label> finished" or "<label> failed" whether or not its banner is suppressed.
/// The run target stays in Rust; clicking the entry opens the command panel on that run.
pub(crate) fn record_quick_command_completion(
    app: &AppHandle,
    label: &str,
    succeeded: bool,
    target: RunTarget,
) {
    let _ = app;
    record_completion_with(label, succeeded, Some(target));
    publish();
}

/// Adds the completion entry (no click target) and returns its title.
#[cfg(test)]
fn record_completion(label: &str, succeeded: bool) -> String {
    record_completion_with(label, succeeded, None)
}

/// Adds the completion entry and returns its title.
fn record_completion_with(label: &str, succeeded: bool, target: Option<RunTarget>) -> String {
    let suffix = if succeeded { "finished" } else { "failed" };
    let label = sanitize_text(label, MAX_TITLE_CHARS - COMPLETION_SUFFIX_CHARS);
    let title = format!("{label} {suffix}");
    // Resolved before the center lock: the first call extracts the exe icon.
    let icon_url = jasonshell_icon_url();
    let mut center = center().lock_or_recover();
    let seq = center.next_seq;
    center.next_seq = seq.saturating_add(1);
    let id = jasonshell_entry_id(seq);
    let entry = NotificationEntry::sanitized(
        &id,
        NotificationSource::Jasonshell,
        JASONSHELL_APP_NAME,
        &title,
        "",
        now_ms(),
    )
    .with_icon_url(&icon_url);
    match target {
        Some(target) => {
            center.run_targets.insert(id.clone(), target);
            center
                .store
                .push_with_target(entry, ActivationTarget::QuickCommandRun { key: id });
        }
        None => {
            center.store.push(entry);
        }
    }
    prune_run_targets(&mut center);
    title
}

/// Drops the run targets whose entry is no longer listed (dismissed, cleared or evicted).
fn prune_run_targets(center: &mut Center) {
    let Center {
        store, run_targets, ..
    } = center;
    run_targets.retain(|key, _| store.get(key).is_some());
}

/// Claimed once by `show_command_panel { centerNotificationId }`: the run an activated Quick Command entry opens.
/// Authorized like the saved-command branch (top bar only); an unknown or already claimed id is `notFound`. A
/// successful claim removes the entry (its id is the key) and republishes: the row leaves when the panel opens.
pub(crate) fn claim_panel_open(window: &WebviewWindow, key: &str) -> Result<RunTarget, IpcError> {
    crate::ipc::policy::authorize(window, "show_command_panel")?;
    let target = {
        let mut center = center().lock_or_recover();
        let target = center
            .pending_opens
            .claim(key)
            .ok_or_else(|| IpcError::not_found("Notification no longer available"))?;
        center.store.remove(key);
        prune_run_targets(&mut center);
        target
    };
    publish();
    Ok(target)
}

/// Key of the shell's own icon in the `Notification` namespace; toast keys are `aumid:<id>`, so it cannot collide.
#[cfg(windows)]
const SELF_ICON_KEY: &str = "self|jasonshell";

/// Icon store URL of JasonShell's own icon (the running exe's shell icon), `""` when unavailable. Cached in the icon
/// store under one key, so it is extracted once.
#[cfg(windows)]
pub(crate) fn jasonshell_icon_url() -> String {
    use crate::icon_store::{self, IconSource};
    let resolved = icon_store::global().resolve(IconSource::Notification, SELF_ICON_KEY, || {
        let exe = std::env::current_exe().ok()?;
        // 64 px source so the row's 18 px icon stays sharp at high DPI; falls back to the small shell icon
        // (also for a path that is not valid UTF-8).
        exe.to_str()
            .and_then(|path| icon_store::hicon::shell_item_icon_png(path, 64).ok())
            .or_else(|| icon_store::hicon::file_icon_png(&exe).ok())
    });
    icon_store::url_or_empty(resolved.icon.as_ref())
}

#[cfg(not(windows))]
pub(crate) fn jasonshell_icon_url() -> String {
    String::new()
}

// ------------------------------------------------------------------ commands

#[derive(Clone, Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ShowNotificationCenterRequest {
    pub anchor_left: f64,
    pub anchor_width: f64,
    /// A second click on the bell closes an open flyout instead of reopening it.
    pub toggle: bool,
}

/// Opens (or, with `toggle`, closes) the flyout under the bell.
#[tauri::command]
#[specta::specta]
pub async fn show_notification_center(
    window: WebviewWindow,
    app_handle: AppHandle,
    request: ShowNotificationCenterRequest,
) -> Result<(), IpcError> {
    crate::ipc::policy::authorize(&window, "show_notification_center")?;
    let open = app_handle
        .get_webview_window(NOTIFICATION_CENTER_LABEL)
        .is_some_and(|panel| panel.is_visible().unwrap_or(false));
    if request.toggle && open {
        return hide_notification_center_for(&app_handle, Reason::ToggleOff);
    }
    // The press that blurred this flyout a moment ago is completing as a click: show nothing, settle the top bar.
    if crate::surface_hide::refuse_show(&app_handle, NOTIFICATION_CENTER_LABEL) {
        let _ = app_handle.emit_to(TOP_BAR_LABEL, NOTIFICATION_CENTER_CLOSED_EVENT, ());
        return Ok(());
    }
    // A hide that arrived after this show (IPC order) means it must not open anything.
    let Some(intent) = crate::lazy_windows::begin_intent(&app_handle, NOTIFICATION_CENTER_LABEL)
    else {
        return Ok(());
    };
    crate::flyouts::close_other_flyouts(&app_handle, NOTIFICATION_CENTER_LABEL);
    crate::lazy_windows::open_for(&app_handle, intent, move |panel| {
        place_and_show(panel, &request)
    })
    .await
    .map(|_| ())
}

/// UI thread, on the live window.
fn place_and_show(
    panel: &WebviewWindow,
    request: &ShowNotificationCenterRequest,
) -> Result<(), IpcError> {
    let app_handle = panel.app_handle();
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
    let panel_width = (NOTIFICATION_CENTER_WIDTH_LOGICAL * scale_factor).round() as i32;
    let panel_x = crate::calendar_panel::anchored_panel_x(
        top_position.x,
        top_size.width as i32,
        request.anchor_left,
        request.anchor_width,
        panel_width,
        scale_factor,
    );
    let panel_y = top_position.y + top_size.height as i32 + NOTIFICATION_CENTER_MARGIN_PHYSICAL;
    panel
        .set_position(PhysicalPosition::new(panel_x, panel_y))
        .map_err(|error| format!("Failed to position the notification center: {error}"))?;
    let was_visible = panel.is_visible().unwrap_or(false);
    panel
        .show()
        .map_err(|error| format!("Failed to show the notification center: {error}"))?;
    crate::surface_hide::announce_shown(app_handle, NOTIFICATION_CENTER_LABEL, was_visible);
    panel
        .set_focus()
        .map_err(|error| format!("Failed to focus the notification center: {error}"))?;
    crate::ipc::emit::to_label(panel, panel.label(), NOTIFICATION_CENTER_OPEN_EVENT, ()).map_err(
        |error| {
            IpcError::unavailable(format!(
                "Failed to publish notification center open event: {error}"
            ))
        },
    )
}

/// A flyout that was never created is already hidden: still tells the top bar it is closed.
#[tauri::command]
#[specta::specta]
pub async fn hide_notification_center(
    window: WebviewWindow,
    app_handle: AppHandle,
) -> Result<(), IpcError> {
    crate::ipc::policy::authorize(&window, "hide_notification_center")?;
    // Window hiding waits on the UI thread, so it runs on the blocking pool, never on the IPC runtime thread.
    crate::ipc::blocking::run_blocking_ipc("hide_notification_center", move || {
        hide_notification_center_for(&app_handle, Reason::CloseButton)
    })
    .await
}

/// Hides the flyout for `reason`: a dismissal plays the exit first, anything else hides at once. The closed events go
/// out after the native hide either way.
pub(crate) fn hide_notification_center_for(
    app_handle: &AppHandle,
    reason: Reason,
) -> Result<(), IpcError> {
    match request_hide(
        app_handle,
        NOTIFICATION_CENTER_LABEL,
        reason,
        |app| {
            let _ = app.emit_to(TOP_BAR_LABEL, NOTIFICATION_CENTER_CLOSED_EVENT, ());
        },
        |app| {
            let _ = app.emit_to(
                NOTIFICATION_CENTER_LABEL,
                NOTIFICATION_CENTER_CLOSED_EVENT,
                (),
            );
        },
    ) {
        Outcome::Failed(error) => {
            Err(format!("Failed to hide the notification center: {error}").into())
        }
        Outcome::Absent | Outcome::Done | Outcome::Closing => Ok(()),
    }
}

/// Removes one notification; a Windows toast is also removed from the Action Center through the listener.
#[tauri::command]
#[specta::specta]
pub async fn dismiss_notification(window: WebviewWindow, id: String) -> Result<(), IpcError> {
    crate::ipc::policy::authorize(&window, "dismiss_notification")?;
    let (source, access) = {
        let center = center().lock_or_recover();
        let Some(entry) = center.store.get(&id) else {
            return Err(IpcError::not_found("Notification not found"));
        };
        (entry.source, center.access)
    };
    if source == NotificationSource::Windows && access == AccessState::Granted {
        if let Some(toast_id) = parse_windows_toast_id(&id) {
            tauri::async_runtime::spawn_blocking(move || remove_windows_toast(toast_id))
                .await
                .map_err(|error| IpcError::internal(format!("Toast removal failed: {error}")))?
                .map_err(IpcError::unavailable)?;
        }
    }
    let removed = {
        let mut center = center().lock_or_recover();
        let removed = center.store.remove(&id);
        prune_run_targets(&mut center);
        removed
    };
    if !removed {
        return Err(IpcError::not_found("Notification not found"));
    }
    publish();
    Ok(())
}

/// Payload of `notification-center:open-command-panel`: the key the top bar hands back to `show_command_panel`.
#[derive(Clone, Serialize)]
struct OpenCommandPanel<'a> {
    id: &'a str,
}

/// Clicking a row: opens the source and removes the entry. A Windows toast brings its app forward (an existing
/// window first, else a launch through `shell:AppsFolder`); a Quick Command completion opens the command panel on
/// its run through the top bar. A failed open keeps the entry and the flyout.
#[tauri::command]
#[specta::specta]
pub async fn activate_notification(
    window: WebviewWindow,
    app_handle: AppHandle,
    id: String,
) -> Result<(), IpcError> {
    crate::ipc::policy::authorize(&window, "activate_notification")?;
    // A second click while this one is still opening the source does nothing.
    if !center().lock_or_recover().in_flight.try_begin(&id) {
        return Ok(());
    }
    let _in_flight = InFlightGuard(id.clone());
    let (plan, source, access) = {
        let center = center().lock_or_recover();
        let plan = center.store.activation_plan(&id);
        let source = center.store.get(&id).map(|entry| entry.source);
        (plan, source, center.access)
    };
    match plan {
        ActivationPlan::NotFound => return Err(IpcError::not_found("Notification not found")),
        ActivationPlan::NoTarget => {}
        ActivationPlan::WindowsApp { app_id } => {
            // Window enumeration and ShellExecute never run on the IPC runtime thread.
            crate::ipc::blocking::run_blocking_ipc("activate_notification", move || {
                open_windows_app(&app_id).map_err(IpcError::unavailable)
            })
            .await?;
        }
        ActivationPlan::QuickCommandRun { key } => {
            // The entry stays until the top bar's claim succeeds (`claim_panel_open`): a panel that never opens
            // keeps the row. Only the flyout hides now.
            request_command_panel_open(&app_handle, &key)?;
            return hide_after_activation(app_handle).await;
        }
    }
    if source == Some(NotificationSource::Windows) && access == AccessState::Granted {
        if let Some(toast_id) = parse_windows_toast_id(&id) {
            // Best effort: the app is already in front, so a toast Windows will not drop is not a failed click.
            let _ =
                tauri::async_runtime::spawn_blocking(move || remove_windows_toast(toast_id)).await;
        }
    }
    {
        let mut center = center().lock_or_recover();
        center.store.remove(&id);
        prune_run_targets(&mut center);
    }
    publish();
    hide_after_activation(app_handle).await
}

/// Hides the flyout after a successful open. The source is already open, so a hide failure is logged (never the
/// notification) and the click still succeeds.
async fn hide_after_activation(app_handle: AppHandle) -> Result<(), IpcError> {
    let hidden = crate::ipc::blocking::run_blocking_ipc("activate_notification_hide", move || {
        hide_notification_center_for(&app_handle, Reason::Activation)
    })
    .await;
    if hidden.is_err() {
        tracing::warn!("the notification flyout did not hide after an activation");
    }
    Ok(())
}

/// Clears an id from the in-flight set on every exit path.
struct InFlightGuard(String);

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        center().lock_or_recover().in_flight.finish(&self.0);
    }
}

/// Parks the run for the top bar's claim, then tells the top bar to open the command panel on it.
fn request_command_panel_open(app: &AppHandle, key: &str) -> Result<(), IpcError> {
    {
        let mut center = center().lock_or_recover();
        let Some(target) = center.run_targets.get(key).cloned() else {
            return Err(IpcError::not_found("Notification not found"));
        };
        center.pending_opens.park(key, target);
    }
    if let Err(error) = app.emit_to(
        EventTarget::webview_window(TOP_BAR_LABEL),
        crate::contracts::events::NOTIFICATION_CENTER_OPEN_COMMAND_PANEL,
        OpenCommandPanel { id: key },
    ) {
        center().lock_or_recover().pending_opens.claim(key);
        return Err(IpcError::unavailable(format!(
            "Failed to ask the top bar to open the command panel: {error}"
        )));
    }
    Ok(())
}

/// Brings the app that raised a toast forward: a visible window of the app when there is one, else a launch of its
/// `shell:AppsFolder` entry (only for an id the shell-safety rule accepts). Blocking.
fn open_windows_app(app_id: &str) -> Result<(), String> {
    if focus_existing_app_window(app_id) {
        return Ok(());
    }
    if !crate::icon_store::hicon::is_safe_aumid(app_id) {
        return Err("The app cannot be opened".to_string());
    }
    launch_apps_folder_entry(app_id)
}

#[cfg(windows)]
fn focus_existing_app_window(app_id: &str) -> bool {
    crate::task_windows::focus_notification_app_window(app_id).unwrap_or(false)
}

#[cfg(not(windows))]
fn focus_existing_app_window(_app_id: &str) -> bool {
    false
}

#[cfg(windows)]
fn launch_apps_folder_entry(app_id: &str) -> Result<(), String> {
    let target = format!("shell:AppsFolder\\{app_id}");
    // ShellExecute may show a prompt: it gets its own bounded interactive STA thread.
    crate::ipc::workers::run_interactive_blocking("open_notification_app", move || {
        use std::os::windows::ffi::OsStrExt;
        use windows::core::PCWSTR;
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

        let wide: Vec<u16> = std::ffi::OsStr::new(&target)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        // SAFETY: `wide` is NUL-terminated and outlives the call; ShellExecuteW does not retain it.
        let result = unsafe {
            ShellExecuteW(
                Some(HWND::default()),
                None,
                PCWSTR(wide.as_ptr()),
                None,
                None,
                SW_SHOWNORMAL,
            )
        };
        let code = result.0 as isize;
        if code <= 32 {
            return Err(format!(
                "ShellExecuteW failed to open the app with code {code}"
            ));
        }
        Ok(())
    })
}

#[cfg(not(windows))]
fn launch_apps_folder_entry(_app_id: &str) -> Result<(), String> {
    Err("Opening apps is only supported on Windows".to_string())
}

/// Clears the list. With listener access exactly the Windows toasts listed here are removed from the Action Center one
/// by one (best effort; never anything the user cannot see in the list). Every cleared Windows id is also remembered,
/// so a toast whose removal failed is not listed again.
#[tauri::command]
#[specta::specta]
pub async fn clear_notifications(window: WebviewWindow) -> Result<(), IpcError> {
    crate::ipc::policy::authorize(&window, "clear_notifications")?;
    crate::ipc::blocking::run_blocking_value("clear_notifications", || {
        // Snapshot under the lock, remove from Windows unlocked, then drop only the snapshotted ids so an entry that
        // arrives meanwhile survives.
        let (ids, toasts): (HashSet<String>, Vec<u32>) = {
            let center = center().lock_or_recover();
            let ids = center
                .store
                .entries()
                .iter()
                .map(|entry| entry.id.clone())
                .collect();
            let toasts = if center.access == AccessState::Granted {
                center
                    .store
                    .entries()
                    .iter()
                    .filter(|entry| entry.source == NotificationSource::Windows)
                    .filter_map(|entry| parse_windows_toast_id(&entry.id))
                    .collect()
            } else {
                Vec::new()
            };
            (ids, toasts)
        };
        for toast_id in toasts {
            let _ = remove_windows_toast(toast_id);
        }
        {
            let mut center = center().lock_or_recover();
            center.store.remove_many(&ids);
            prune_run_targets(&mut center);
        }
        publish();
    })
    .await
    .map_err(IpcError::from)
}

/// Marks everything that arrived so far as read (the bell badge clears).
#[tauri::command]
#[specta::specta]
pub async fn mark_notifications_read(window: WebviewWindow) -> Result<(), IpcError> {
    crate::ipc::policy::authorize(&window, "mark_notifications_read")?;
    crate::ipc::blocking::run_blocking_value("mark_notifications_read", || {
        let changed = {
            let mut center = center().lock_or_recover();
            let before = center.store.unread_count();
            center.store.mark_read(now_ms());
            before != 0
        };
        if changed {
            publish();
        }
    })
    .await
    .map_err(IpcError::from)?;
    Ok(())
}

/// Turns Do Not Disturb on or off. Persists `notifications.doNotDisturb` through the settings store (the same atomic
/// save path as every settings writer) and republishes the topic.
#[tauri::command]
#[specta::specta]
pub async fn set_do_not_disturb(
    window: WebviewWindow,
    app_handle: AppHandle,
    enabled: bool,
) -> Result<(), IpcError> {
    crate::ipc::policy::authorize(&window, "set_do_not_disturb")?;
    let admission = crate::graceful_exit::admit_mutation(&app_handle)?;
    let saved_for = app_handle.clone();
    crate::settings::SETTINGS_LANE
        .run(
            crate::settings::SETTINGS_LANE_KEY,
            "set_do_not_disturb",
            move || {
                let _admission = admission;
                crate::settings::set_do_not_disturb_for_app(&saved_for, enabled).map(|_| ())
            },
        )
        .await
        .map_err(IpcError::from)?;
    // The write already republished through the settings hook; this covers a value that did not change.
    publish();
    Ok(())
}

/// `win:<appId>:<toastId>` -> the toast id.
fn parse_windows_toast_id(entry_id: &str) -> Option<u32> {
    entry_id
        .strip_prefix("win:")?
        .rsplit_once(':')?
        .1
        .parse()
        .ok()
}

#[cfg(windows)]
fn remove_windows_toast(toast_id: u32) -> Result<(), String> {
    use windows::UI::Notifications::Management::UserNotificationListener;
    UserNotificationListener::Current()
        .and_then(|listener| listener.RemoveNotification(toast_id))
        .map_err(|error| format!("Failed to remove the Windows notification: {error}"))
}

#[cfg(not(windows))]
fn remove_windows_toast(_toast_id: u32) -> Result<(), String> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toast_ids_parse_from_the_entry_id_even_when_the_app_id_has_colons() {
        assert_eq!(parse_windows_toast_id("win:Microsoft.Teams:42"), Some(42));
        assert_eq!(parse_windows_toast_id("win:C:\\app!id:7"), Some(7));
        assert_eq!(parse_windows_toast_id("win:App:notanumber"), None);
        assert_eq!(parse_windows_toast_id("js:3"), None);
        assert_eq!(parse_windows_toast_id("win:App"), None);
    }

    #[test]
    fn a_completion_is_listed_whether_or_not_its_banner_is_suppressed() {
        #[cfg(windows)]
        let _shell = crate::icon_store::real_shell_icon_test_guard();
        // Recording never consults the suppression decision: Do Not Disturb on, quiet hours, anything.
        assert!(should_suppress_banner(true, true, 6));
        let ok = record_completion("Build unit-ok", true);
        let bad = record_completion("Build unit-bad", false);
        assert_eq!(ok, "Build unit-ok finished");
        assert_eq!(bad, "Build unit-bad failed");
        let center = center().lock_or_recover();
        let titles: Vec<&str> = center
            .store
            .entries()
            .iter()
            .map(|e| e.title.as_str())
            .collect();
        assert!(
            titles.contains(&"Build unit-ok finished") && titles.contains(&"Build unit-bad failed")
        );
        assert!(center
            .store
            .entries()
            .iter()
            .filter(|e| e.title.starts_with("Build unit-"))
            .all(|e| e.source == NotificationSource::Jasonshell && e.body.is_empty()));
    }

    #[test]
    fn jasonshell_icon_url_is_empty_or_an_icon_store_url_and_stamps_completions() {
        #[cfg(windows)]
        let _shell = crate::icon_store::real_shell_icon_test_guard();
        let url = jasonshell_icon_url();
        let valid = url.is_empty()
            || url
                .strip_prefix(crate::icon_store::ICON_ORIGIN)
                .and_then(|rest| rest.strip_prefix('/'))
                .is_some_and(|hash| {
                    hash.len() == 32 && hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
                });
        assert!(valid, "unexpected icon url {url:?}");
        assert_eq!(
            url,
            jasonshell_icon_url(),
            "cached: the same url every time"
        );
        record_completion("Icon stamp unit", true);
        let center = center().lock_or_recover();
        let entry = center
            .store
            .entries()
            .iter()
            .find(|e| e.title == "Icon stamp unit finished")
            .expect("entry");
        assert_eq!(entry.icon_url, url);
    }

    #[cfg(windows)]
    #[test]
    fn on_windows_the_shell_icon_resolves_for_the_running_exe() {
        let _shell = crate::icon_store::real_shell_icon_test_guard();
        let url = jasonshell_icon_url();
        assert!(url.starts_with("http://icon.localhost/"), "{url:?}");
    }

    #[test]
    fn suppression_matches_the_pure_decision() {
        assert!(should_suppress_banner(true, false, 5));
        assert!(!should_suppress_banner(false, true, 5));
        assert!(should_suppress_banner(false, true, 6));
    }
}
