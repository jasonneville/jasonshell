use crate::notification_center::{AccessState, NotificationEntry, NotificationSource};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};
use windows::ApplicationModel::AppInfo;
use windows::UI::Notifications::Management::{
    UserNotificationListener, UserNotificationListenerAccessStatus,
};
use windows::UI::Notifications::{KnownNotificationBindings, NotificationKinds, UserNotification};

/// Milliseconds between the Windows epoch (1601) and the Unix epoch.
const WINDOWS_TO_UNIX_EPOCH_MS: i64 = 11_644_473_600_000;

/// The center entry of one toast: display name, then the first two `ToastGeneric` text elements (title, body). Any
/// part Windows will not give is left empty; the pure model sanitizes and caps every field.
fn center_entry(
    notification: &UserNotification,
    app_info: &AppInfo,
    app_id: &str,
    toast_id: u32,
    initial: bool,
) -> NotificationEntry {
    let name = app_info
        .DisplayInfo()
        .and_then(|info| info.DisplayName())
        .map(|name| name.to_string_lossy())
        .unwrap_or_default();
    let (first, second) = toast_texts(notification);
    // Startup toasts keep their real age for display. Later toasts arrive "now" (observed at most one poll after
    // creation), so the read marker, which compares arrival times, is never fooled by an old creation time.
    let created_ms = initial
        .then(|| notification.CreationTime().ok())
        .flatten()
        .and_then(|time| {
            u64::try_from(time.UniversalTime / 10_000 - WINDOWS_TO_UNIX_EPOCH_MS).ok()
        });
    NotificationEntry::sanitized(
        &crate::notification_center::windows_id(app_id, toast_id),
        NotificationSource::Windows,
        &name,
        &first,
        &second,
        created_ms.unwrap_or_else(unix_now_ms),
    )
    .with_icon_url(&app_icon_url(app_info, app_id))
}

/// Logo requested from Windows; the flyout draws it at 16 to 20 px.
const LOGO_SIZE: f32 = 64.0;

/// Icon store URL of the toast app's logo, `""` when it has none. Cached per app id in the icon store (including a
/// negative result), so the 1 s poller extracts each app once; no lock is held while Windows reads the logo.
fn app_icon_url(app_info: &AppInfo, app_id: &str) -> String {
    let store = crate::icon_store::global();
    // Prefixed so a toast app id can never collide with another key in the Notification namespace.
    let key = format!("aumid:{app_id}");
    let resolved = store.resolve(crate::icon_store::IconSource::Notification, &key, || {
        // The shell icon of the app's AUMID is primary: it works for packaged and Start-menu registered Win32 apps
        // alike and gives one consistent size. The packaged logo stream is the fallback.
        app_shell_icon_png(app_id).or_else(|| app_logo_png(app_info))
    });
    crate::icon_store::url_or_empty(resolved.icon.as_ref())
}

/// Shell icon PNG (48 px source) of `shell:AppsFolder\<AUMID>`. An id failing the shared `is_safe_aumid` rule is
/// refused (spaces are allowed: unpackaged AUMIDs can contain them), and any failure is `None`.
pub(super) fn app_shell_icon_png(app_id: &str) -> Option<Vec<u8>> {
    if !crate::icon_store::hicon::is_safe_aumid(app_id) {
        return None;
    }
    crate::icon_store::hicon::shell_item_icon_png(&format!("shell:AppsFolder\\{app_id}"), 48)
        .ok()
        .filter(|png| png.len() <= crate::icon_store::MAX_BLOB_BYTES)
}

/// The packaged app's logo bytes when they are a PNG within `MAX_BLOB_BYTES` (other formats and failures: `None`).
fn app_logo_png(app_info: &AppInfo) -> Option<Vec<u8>> {
    use windows::Foundation::Size;
    use windows::Storage::Streams::DataReader;
    let logo = app_info
        .DisplayInfo()
        .and_then(|info| {
            info.GetLogo(Size {
                Width: LOGO_SIZE,
                Height: LOGO_SIZE,
            })
        })
        .ok()?;
    let stream = logo.OpenReadAsync().and_then(|op| op.get()).ok()?;
    let len = usize::try_from(stream.Size().ok()?).ok()?;
    if len == 0 || len > crate::icon_store::MAX_BLOB_BYTES {
        return None;
    }
    let reader = DataReader::CreateDataReader(&stream.GetInputStreamAt(0).ok()?).ok()?;
    let loaded = reader
        .LoadAsync(u32::try_from(len).ok()?)
        .and_then(|op| op.get())
        .ok()?;
    let mut bytes = vec![0u8; usize::try_from(loaded).ok()?.min(len)];
    reader.ReadBytes(&mut bytes).ok()?;
    bytes.starts_with(b"\x89PNG\r\n\x1a\n").then_some(bytes)
}

fn unix_now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| {
            u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
        })
}

/// The first two text elements of the toast's `ToastGeneric` binding.
fn toast_texts(notification: &UserNotification) -> (String, String) {
    let elements = notification
        .Notification()
        .and_then(|toast| toast.Visual())
        .and_then(|visual| {
            KnownNotificationBindings::ToastGeneric().and_then(|name| visual.GetBinding(&name))
        })
        .and_then(|binding| binding.GetTextElements());
    let Ok(elements) = elements else {
        return (String::new(), String::new());
    };
    let mut lines = elements
        .into_iter()
        .filter_map(|element| element.Text().ok())
        .map(|line| line.to_string_lossy());
    (
        lines.next().unwrap_or_default(),
        lines.next().unwrap_or_default(),
    )
}

const NOTIFICATION_POLL_INTERVAL: Duration = Duration::from_secs(1);

/// Without listener access there are no toasts to read, but the bell still shows Focus Assist: one cheap shell query
/// per tick, republished only on a change. Returns when the shell stops.
fn watch_focus_assist_only() {
    while !STOPPED.load(std::sync::atomic::Ordering::Acquire) {
        if !crate::shell_lifecycle::pollers::paused() {
            crate::notification_center::refresh_focus();
        }
        thread::sleep(NOTIFICATION_POLL_INTERVAL);
    }
}
const MAX_RETAINED_NOTIFICATION_IDS: usize = 4_096;
const APP_INSTALL_PATH_TTL: Duration = Duration::from_secs(60);
const APP_INSTALL_PATH_NEGATIVE_TTL: Duration = Duration::from_secs(10);
const MAX_APP_INSTALL_PATH_CACHE_ENTRIES: usize = 256;

#[derive(Default)]
struct NotificationState {
    // Retain delivered toast IDs across Action Center dismissal so the count is
    // notifications received since this app was last focused, not current history.
    counted_notification_ids: HashSet<(String, u32)>,
    counted_notification_order: VecDeque<(String, u32)>,
    counts_by_app_id: HashMap<String, u32>,
    install_path_cache: HashMap<String, (Option<PathBuf>, Instant)>,
    install_path_cache_order: VecDeque<String>,
}

static NOTIFICATION_STATE: OnceLock<Mutex<NotificationState>> = OnceLock::new();
static STOPPED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static WORKERS: OnceLock<crate::shutdown_workers::WorkerGroup> = OnceLock::new();

fn state() -> &'static Mutex<NotificationState> {
    NOTIFICATION_STATE.get_or_init(|| Mutex::new(NotificationState::default()))
}

pub(super) fn start_notification_tracking() {
    if STOPPED.load(std::sync::atomic::Ordering::Acquire) {
        return;
    }
    super::diagnostics::initialize_package_identity_diagnostics();
    super::diagnostics::note_listener_start();
    let _ = WORKERS.get_or_init(Default::default).spawn(|| {
        let Ok(listener) = UserNotificationListener::Current() else {
            super::diagnostics::note_listener_status(super::ToastListenerStatus::Unavailable);
            crate::notification_center::note_access(AccessState::Unavailable);
            watch_focus_assist_only();
            return;
        };
        let Ok(access) = listener
            .RequestAccessAsync()
            .and_then(|operation| operation.get())
        else {
            super::diagnostics::note_listener_status(super::ToastListenerStatus::Error);
            crate::notification_center::note_access(AccessState::Unavailable);
            watch_focus_assist_only();
            return;
        };
        if access == UserNotificationListenerAccessStatus::Denied {
            super::diagnostics::note_denied_request();
            crate::notification_center::note_access(AccessState::Denied);
            watch_focus_assist_only();
            return;
        }
        if access != UserNotificationListenerAccessStatus::Allowed {
            super::diagnostics::note_listener_status(super::ToastListenerStatus::Unavailable);
            crate::notification_center::note_access(AccessState::Unavailable);
            watch_focus_assist_only();
            return;
        }
        super::diagnostics::note_listener_status(super::ToastListenerStatus::Allowed);
        // Text is read from here on, and only because Windows granted access.
        crate::notification_center::note_access(AccessState::Granted);

        let mut initial = true;
        loop {
            if STOPPED.load(std::sync::atomic::Ordering::Acquire) {
                return;
            }
            // No toast polling while the session is locked, disconnected or suspended.
            if crate::shell_lifecycle::pollers::paused() {
                thread::sleep(NOTIFICATION_POLL_INTERVAL);
                continue;
            }
            let Ok(notifications) = listener
                .GetNotificationsAsync(NotificationKinds::Toast)
                .and_then(|operation| operation.get())
            else {
                super::diagnostics::note_listener_poll_failure("GetNotificationsAsync failed");
                thread::sleep(NOTIFICATION_POLL_INTERVAL);
                continue;
            };
            super::diagnostics::note_listener_poll_success();

            let mut present = HashSet::new();
            let mut fresh = Vec::new();
            for notification in notifications {
                let (Ok(id), Ok(app_info)) = (notification.Id(), notification.AppInfo()) else {
                    continue;
                };
                let Ok(app_id) = app_info.AppUserModelId() else {
                    super::diagnostics::note_unresolved_app_id("<missing-app-id>");
                    continue;
                };
                let app_id = app_id.to_string_lossy();
                super::diagnostics::note_resolved_app_id(&app_id);
                record_notification(&app_id, id);
                present.insert(crate::notification_center::windows_id(&app_id, id));
                // A toast already listed is not read again: its text is only extracted once.
                if !crate::notification_center::has_windows_entry(&app_id, id) {
                    fresh.push(center_entry(&notification, &app_info, &app_id, id, initial));
                }
            }
            // Adds the new toasts and reconciles away the ones Windows no longer lists. Toasts the Action Center
            // already held at startup are listed as read.
            crate::notification_center::apply_windows_poll(fresh, &present, initial);
            initial = false;
            thread::sleep(NOTIFICATION_POLL_INTERVAL);
        }
    });
}

pub(super) fn stop_and_drain() -> Result<(), String> {
    STOPPED.store(true, std::sync::atomic::Ordering::Release);
    WORKERS.get_or_init(Default::default).drain()
}

pub(super) fn notification_count_for_process_path(
    process_path: Option<&Path>,
    _app: Option<&tauri::AppHandle>,
) -> u32 {
    let Some(process_path) = process_path else {
        return 0;
    };
    let app_ids = match state().lock() {
        Ok(state) => state.counts_by_app_id.clone(),
        Err(_) => return 0,
    };
    app_ids
        .into_iter()
        .filter_map(|(app_id, count)| app_install_path_cached(&app_id).map(|path| (path, count)))
        .filter(|(install_path, _)| process_path.starts_with(install_path))
        .map(|(_, count)| count)
        .max()
        .unwrap_or(0)
}

pub(super) fn clear_notifications_for_process_path(process_path: &Path) {
    let app_ids = match state().lock() {
        Ok(state) => state.counts_by_app_id.keys().cloned().collect::<Vec<_>>(),
        Err(_) => return,
    };
    let matching_ids = app_ids
        .into_iter()
        .filter(|app_id| {
            app_install_path_cached(app_id).is_some_and(|path| process_path.starts_with(path))
        })
        .collect::<Vec<_>>();
    if let Ok(mut state) = state().lock() {
        for app_id in matching_ids {
            state.counts_by_app_id.remove(&app_id);
        }
    }
}

fn app_install_path_cached(app_id: &str) -> Option<PathBuf> {
    if let Ok(state) = state().lock() {
        if let Some((cached, at)) = state.install_path_cache.get(app_id) {
            let ttl = if cached.is_some() {
                APP_INSTALL_PATH_TTL
            } else {
                APP_INSTALL_PATH_NEGATIVE_TTL
            };
            if at.elapsed() < ttl {
                return cached.clone();
            }
        }
    }
    let app_id = windows::core::HSTRING::from(app_id);
    let resolved = windows::ApplicationModel::AppInfo::GetFromAppUserModelId(&app_id)
        .ok()
        .and_then(|app_info| app_info.Package().ok())
        .and_then(|package| package.InstalledPath().ok())
        .map(|path| PathBuf::from(path.to_string_lossy()));
    if let Ok(mut state) = state().lock() {
        let app_id = app_id.to_string_lossy().to_owned();
        state
            .install_path_cache
            .insert(app_id.clone(), (resolved.clone(), Instant::now()));
        state
            .install_path_cache_order
            .retain(|cached_id| cached_id != &app_id);
        state.install_path_cache_order.push_back(app_id);
        while state.install_path_cache_order.len() > MAX_APP_INSTALL_PATH_CACHE_ENTRIES {
            if let Some(expired_app_id) = state.install_path_cache_order.pop_front() {
                state.install_path_cache.remove(&expired_app_id);
            }
        }
    }
    if resolved.is_some() {
        super::diagnostics::note_resolved_app_id(&app_id.to_string_lossy());
    } else {
        super::diagnostics::note_unresolved_app_id(&app_id.to_string_lossy());
    }
    resolved
}

fn record_notification(app_id: &str, notification_id: u32) {
    let Ok(mut state) = state().lock() else {
        return;
    };
    let notification_key = (app_id.to_string(), notification_id);
    if !state
        .counted_notification_ids
        .insert(notification_key.clone())
    {
        return;
    }
    state.counted_notification_order.push_back(notification_key);
    if state.counted_notification_order.len() > MAX_RETAINED_NOTIFICATION_IDS {
        if let Some(expired_key) = state.counted_notification_order.pop_front() {
            state.counted_notification_ids.remove(&expired_key);
        }
    }
    let count = state
        .counts_by_app_id
        .entry(app_id.to_string())
        .or_default();
    *count = count.saturating_add(1);
}

#[cfg(test)]
pub(super) fn clear_all_notification_state() {
    if let Ok(mut state) = state().lock() {
        *state = NotificationState::default();
    }
}

#[cfg(test)]
pub(super) fn notification_count_for_app_id(app_id: &str) -> u32 {
    state()
        .lock()
        .ok()
        .and_then(|state| state.counts_by_app_id.get(app_id).copied())
        .unwrap_or(0)
}

#[cfg(test)]
pub(super) fn clear_notifications_for_app_id(app_id: &str) {
    if let Ok(mut state) = state().lock() {
        state.counts_by_app_id.remove(app_id);
    }
}

#[cfg(test)]
pub(super) fn record_notification_for_test(app_id: &str, notification_id: u32) {
    record_notification(app_id, notification_id);
}

#[cfg(all(test, windows))]
mod icon_tests {
    use super::app_shell_icon_png;

    #[test]
    fn unsafe_app_ids_never_reach_the_shell() {
        for bad in [
            String::new(),
            "a".repeat(257),
            "a\u{0}b".to_string(),
            "a\"b".to_string(),
            "a|b".to_string(),
            "a<b".to_string(),
            "a>b".to_string(),
        ] {
            assert!(app_shell_icon_png(&bad).is_none(), "{bad:?}");
        }
    }

    #[test]
    fn an_unknown_but_safe_app_id_yields_no_icon() {
        assert!(app_shell_icon_png("No.Such.App_zzzzzzzzzzzzz!App").is_none());
    }

    #[test]
    #[ignore = "needs the Calculator app installed and an interactive shell"]
    fn a_real_packaged_app_resolves_to_a_png() {
        let png = app_shell_icon_png("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App").expect("icon");
        assert_eq!(&png[..8], &[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]);
    }
}
