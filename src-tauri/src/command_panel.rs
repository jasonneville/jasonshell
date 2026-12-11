use crate::ipc::IpcError;
use crate::panel_geometry::{self, Anchor};
use crate::surface_hide::{request_hide, Outcome, Reason};
use crate::sync_ext::LockExt;
use serde::Deserialize;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager, WebviewWindow};

use crate::settings;
use crate::shell_windows::{COMMAND_PANEL_LABEL, TOP_BAR_LABEL};
use crate::stack_popup::{authorize_stack_command, StackCommandAuth};

pub const COMMAND_PANEL_CLOSED_EVENT: &str = "command-panel:closed";
static COMMAND_PANEL_FOCUS_LOSS_NONCE: AtomicU64 = AtomicU64::new(1);
static COMMAND_PANEL_FOCUS_LOSS_HOLD_COUNT: AtomicU32 = AtomicU32::new(0);
const QUICK_COMMAND_ARTIFACT_PICKER_AUTH: StackCommandAuth = StackCommandAuth::AllowedCallers {
    command: crate::contracts::commands::PICK_QUICK_COMMAND_ARTIFACT_LOCATION,
    callers: &[COMMAND_PANEL_LABEL],
};

struct FocusHoldGuard;

impl Drop for FocusHoldGuard {
    fn drop(&mut self) {
        COMMAND_PANEL_FOCUS_LOSS_HOLD_COUNT.fetch_sub(1, Ordering::SeqCst);
    }
}

#[derive(Clone, Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ShowCommandPanelRequest {
    pub anchor_left: f64,
    pub anchor_width: f64,
    #[serde(default)]
    pub notification_id: Option<String>,
    /// Shows this saved command without opening or starting a run.
    #[serde(default)]
    pub command_id: Option<String>,
    /// With `command_id`: the panel opens that command's inputs form (declared inputs need a value).
    #[serde(default)]
    pub focus_inputs: bool,
    /// A notification-center entry (its `QuickCommandRun` key) the flyout activated: claims the run Rust parked for it.
    #[serde(default)]
    pub center_notification_id: Option<String>,
}

/// An empty run ID means "open the command"; a notification always names a run.
#[cfg(windows)]
fn saved_command_target(
    shell_settings: &settings::ShellSettings,
    command_id: &str,
    focus_inputs: bool,
) -> Result<crate::quick_command_notification_queue::RunTarget, String> {
    shell_settings
        .quick_commands
        .entries
        .iter()
        .find(|entry| entry.id == command_id)
        .map(|entry| crate::quick_command_notification_queue::RunTarget {
            command_id: entry.id.clone(),
            run_id: String::new(),
            focus_inputs,
        })
        .ok_or_else(|| format!("quick command '{command_id}' is not configured"))
}

/// Creates the panel on first use. The notification or saved-command claim is made first, at
/// dispatch, so a refused claim never creates a window. Resolves once the panel is shown, or
/// when a hide overtook the open (the banner queue is then released again).
#[tauri::command]
#[specta::specta]
pub async fn show_command_panel(
    window: WebviewWindow,
    app_handle: AppHandle,
    request: ShowCommandPanelRequest,
) -> Result<(), IpcError> {
    // The press that blurred this panel a moment ago is completing as a click: show nothing, settle the top bar.
    // Only a plain launcher open is refused; a notification or saved-command reveal is never a launcher click.
    if request.notification_id.is_none()
        && request.center_notification_id.is_none()
        && request.command_id.is_none()
        && crate::surface_hide::refuse_show(&app_handle, COMMAND_PANEL_LABEL)
    {
        let _ = app_handle.emit_to(TOP_BAR_LABEL, COMMAND_PANEL_CLOSED_EVENT, ());
        return Ok(());
    }
    // A hide that arrived after this show (IPC order) means it must not claim or open anything.
    let Some(intent) = crate::lazy_windows::begin_intent(&app_handle, COMMAND_PANEL_LABEL) else {
        return Ok(());
    };
    crate::flyouts::close_other_flyouts(&app_handle, COMMAND_PANEL_LABEL);
    #[cfg(windows)]
    let target = match (
        request.center_notification_id.as_deref(),
        request.notification_id.as_deref(),
        request.command_id.as_deref(),
    ) {
        // A flyout click: the run Rust parked when `activate_notification` told the top bar to open the panel.
        (Some(key), _, _) => Some(crate::notification_center::claim_panel_open(&window, key)?),
        (None, Some(id), _) => Some(crate::quick_command_notification::claim_open(&window, id)?),
        (None, None, Some(id)) => {
            crate::ipc::policy::authorize(&window, "show_command_panel")?;
            // Main thread: serve the primed in-memory settings, never the file.
            Some(saved_command_target(
                &*settings::cached_shell_settings(&app_handle)?,
                id,
                request.focus_inputs,
            )?)
        }
        (None, None, None) => None,
    };
    #[cfg(not(windows))]
    let _ = window;
    #[cfg(windows)]
    let target = Mutex::new(target);
    let shown = crate::lazy_windows::open_for(&app_handle, intent, {
        let request = request.clone();
        move |panel| {
            show_command_panel_window(panel, &request)?;
            let focus = panel.set_focus();
            #[cfg(windows)]
            crate::quick_command_notification::panel_shown(
                panel.app_handle(),
                panel,
                if focus.is_ok() {
                    target.lock_or_recover().take()
                } else {
                    None
                },
            );
            (focus.map_err(|error| format!("Failed to focus the command panel: {error}")))
                .map_err(IpcError::from)
        }
    })
    .await;
    #[cfg(windows)]
    if request.notification_id.is_some() && !matches!(shown, Ok(Some(()))) {
        // The panel did not open for this claim: let the banner queue move on.
        crate::quick_command_notification::panel_show_failed(&app_handle);
    }
    shown.map(|_| ())
}

fn show_command_panel_window(
    panel: &WebviewWindow,
    request: &ShowCommandPanelRequest,
) -> Result<(), IpcError> {
    invalidate_command_panel_focus_loss_nonce();
    let app_handle = panel.app_handle();
    let geometry = panel_geometry::place(
        panel,
        Anchor::BarItem {
            left: request.anchor_left,
            width: request.anchor_width,
        },
    )?;
    let was_visible = panel.is_visible().unwrap_or(false);
    panel
        .show()
        .map_err(|error| format!("Failed to show the command panel: {error}"))?;
    crate::surface_hide::announce_shown(app_handle, COMMAND_PANEL_LABEL, was_visible);
    panel_geometry::emit_placed(panel, &geometry)
}

#[tauri::command]
#[specta::specta]
pub fn hide_command_panel(app_handle: AppHandle) -> Result<(), IpcError> {
    hide_command_panel_for(&app_handle, Reason::CloseButton)
}

/// Hides the panel for `reason`: a dismissal plays the exit first, anything else hides at once. The
/// notification target is cleared and the top bar told `closed` after the native hide either way.
pub(crate) fn hide_command_panel_for(
    app_handle: &AppHandle,
    reason: Reason,
) -> Result<(), IpcError> {
    invalidate_command_panel_focus_loss_nonce();
    // A panel that was never created is already hidden; this also cancels an open in flight.
    match request_hide(
        app_handle,
        COMMAND_PANEL_LABEL,
        reason,
        |app| {
            let _ = command_panel_closed(app);
        },
        |_| {},
    ) {
        Outcome::Failed(error) => Err(format!("Failed to hide the command panel: {error}").into()),
        Outcome::Absent | Outcome::Done | Outcome::Closing => Ok(()),
    }
}

/// What a dismissal does for the rest of the shell at the request: the notification target clears and
/// the top bar hears `closed`.
pub(crate) fn command_panel_closed(app_handle: &AppHandle) -> Result<(), String> {
    #[cfg(windows)]
    crate::quick_command_notification::panel_hidden_clear_target(app_handle);
    app_handle
        .emit_to(TOP_BAR_LABEL, COMMAND_PANEL_CLOSED_EVENT, ())
        .map_err(|error| format!("Failed to publish command panel closed event: {error}"))
}

fn begin_command_panel_focus_loss_hold() -> (FocusHoldGuard, u64) {
    let lifecycle_nonce = invalidate_command_panel_focus_loss_nonce();
    COMMAND_PANEL_FOCUS_LOSS_HOLD_COUNT.fetch_add(1, Ordering::SeqCst);
    (FocusHoldGuard, lifecycle_nonce)
}

pub fn command_panel_focus_loss_held() -> bool {
    COMMAND_PANEL_FOCUS_LOSS_HOLD_COUNT.load(Ordering::SeqCst) > 0
}

#[tauri::command]
#[specta::specta]
pub async fn pick_quick_command_artifact_location(
    window: WebviewWindow,
) -> Result<Option<String>, IpcError> {
    authorize_stack_command(&window, QUICK_COMMAND_ARTIFACT_PICKER_AUTH)?;
    let (hold, picker_lifecycle_nonce) = begin_command_panel_focus_loss_hold();
    #[cfg(target_os = "windows")]
    let result: Result<Option<String>, String> = {
        let window_for_picker = window.clone();
        async move {
            let owner = window_for_picker
                .hwnd()
                .map_err(|error| format!("Failed to read command panel HWND: {error}"))?
                .0 as isize;
            tauri::async_runtime::spawn_blocking(move || pick_artifact_folder_native(owner))
                .await
                .map_err(|error| format!("Artifact folder picker failed: {error}"))?
        }
        .await
    };
    #[cfg(not(target_os = "windows"))]
    let result = Err("Artifact folder picker is only supported on Windows".to_string());
    drop(hold);
    if artifact_picker_restore_requires_current_open_lifecycle(picker_lifecycle_nonce) {
        let _ = window.show();
        if command_panel_focus_loss_nonce_is_current(picker_lifecycle_nonce) {
            let _ = window.set_focus();
        }
    }
    (result).map_err(IpcError::from)
}

#[cfg(target_os = "windows")]
fn pick_artifact_folder_native(owner: isize) -> Result<Option<String>, String> {
    use windows::core::{HRESULT, PWSTR};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER,
        COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::UI::Shell::{
        FileOpenDialog, IFileOpenDialog, FOS_FORCEFILESYSTEM, FOS_NOCHANGEDIR, FOS_PATHMUSTEXIST,
        FOS_PICKFOLDERS, SIGDN_FILESYSPATH,
    };

    struct ComGuard(bool);
    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() }
            }
        }
    }
    unsafe fn take_pwstr(value: PWSTR) -> String {
        if value.is_null() {
            return String::new();
        }
        let mut len = 0;
        while unsafe { *value.0.add(len) } != 0 {
            len += 1
        }
        let text = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(value.0, len) });
        unsafe { CoTaskMemFree(Some(value.0.cast())) };
        text
    }

    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }
        .ok()
        .map_err(|error| format!("Failed to initialize artifact folder picker: {error}"))?;
    let _com = ComGuard(true);
    let dialog: IFileOpenDialog =
        unsafe { CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER) }
            .map_err(|error| format!("Failed to create artifact folder picker: {error}"))?;
    let options = unsafe { dialog.GetOptions() }
        .map_err(|error| format!("Failed to read artifact folder picker options: {error}"))?;
    unsafe {
        dialog.SetOptions(
            options | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST | FOS_NOCHANGEDIR,
        )
    }
    .map_err(|error| format!("Failed to configure artifact folder picker: {error}"))?;
    if let Err(error) = unsafe { dialog.Show(Some(HWND(owner as *mut _))) } {
        const CANCELLED: HRESULT = HRESULT(0x800704C7_u32 as i32);
        return if error.code() == CANCELLED {
            Ok(None)
        } else {
            Err(format!("Artifact folder picker failed: {error}"))
        };
    }
    let item = unsafe { dialog.GetResult() }
        .map_err(|error| format!("Failed to read artifact folder selection: {error}"))?;
    let path = unsafe {
        take_pwstr(
            item.GetDisplayName(SIGDN_FILESYSPATH)
                .map_err(|error| format!("Failed to read artifact folder path: {error}"))?,
        )
    };
    validate_artifact_picker_selection(&path)
}

fn validate_artifact_picker_selection(path: &str) -> Result<Option<String>, String> {
    let path = crate::settings::normalize_optional_absolute_windows_path(Some(path), "picker")?
        .ok_or_else(|| "Artifact folder picker returned an empty path".to_string())?;
    if !std::path::Path::new(&path).is_dir() {
        return Err("Selected artifact location is not an available folder".into());
    }
    Ok(Some(path))
}

pub fn invalidate_command_panel_focus_loss_nonce() -> u64 {
    COMMAND_PANEL_FOCUS_LOSS_NONCE.fetch_add(1, Ordering::SeqCst) + 1
}

pub fn current_command_panel_focus_loss_nonce() -> u64 {
    COMMAND_PANEL_FOCUS_LOSS_NONCE.load(Ordering::SeqCst)
}

pub fn command_panel_focus_loss_nonce_is_current(nonce: u64) -> bool {
    current_command_panel_focus_loss_nonce() == nonce
}

fn artifact_picker_restore_requires_current_open_lifecycle(picker_lifecycle_nonce: u64) -> bool {
    command_panel_focus_loss_nonce_is_current(picker_lifecycle_nonce)
}

#[cfg(all(test, windows))]
mod focus_inputs_tests;

#[cfg(test)]
mod tests {
    use super::{
        artifact_picker_restore_requires_current_open_lifecycle,
        begin_command_panel_focus_loss_hold, command_panel_focus_loss_held,
        command_panel_focus_loss_nonce_is_current, current_command_panel_focus_loss_nonce,
        invalidate_command_panel_focus_loss_nonce, validate_artifact_picker_selection,
        QUICK_COMMAND_ARTIFACT_PICKER_AUTH,
    };
    use crate::stack_popup::authorize_stack_command_caller;

    #[test]
    fn invalidate_command_panel_focus_loss_nonce_returns_current_nonce_until_next_invalidation() {
        let first = invalidate_command_panel_focus_loss_nonce();
        assert_eq!(current_command_panel_focus_loss_nonce(), first);
        assert!(command_panel_focus_loss_nonce_is_current(first));

        let second = invalidate_command_panel_focus_loss_nonce();
        assert_eq!(current_command_panel_focus_loss_nonce(), second);
        assert_ne!(first, second);
        assert!(!command_panel_focus_loss_nonce_is_current(first));
        assert!(command_panel_focus_loss_nonce_is_current(second));
    }

    #[test]
    fn artifact_picker_completion_does_not_restore_after_explicit_hide() {
        let picker_lifecycle_nonce = invalidate_command_panel_focus_loss_nonce();
        assert!(artifact_picker_restore_requires_current_open_lifecycle(
            picker_lifecycle_nonce
        ));

        invalidate_command_panel_focus_loss_nonce();

        assert!(!artifact_picker_restore_requires_current_open_lifecycle(
            picker_lifecycle_nonce
        ));
    }

    #[test]
    fn command_panel_focus_hold_covers_full_guard_lifetime() {
        assert!(!command_panel_focus_loss_held());
        let (hold, _) = begin_command_panel_focus_loss_hold();
        assert!(command_panel_focus_loss_held());
        drop(hold);
        assert!(!command_panel_focus_loss_held());
    }

    #[test]
    fn artifact_picker_authorization_is_command_panel_only() {
        assert!(authorize_stack_command_caller(
            crate::shell_windows::COMMAND_PANEL_LABEL,
            QUICK_COMMAND_ARTIFACT_PICKER_AUTH,
        )
        .is_ok());
        assert_eq!(
            authorize_stack_command_caller(
                crate::shell_windows::TOP_BAR_LABEL,
                QUICK_COMMAND_ARTIFACT_PICKER_AUTH,
            )
            .unwrap_err()
            .into_string(),
            "Unauthorized caller for command pick_quick_command_artifact_location"
        );
    }

    #[test]
    fn artifact_picker_rejects_empty_relative_and_unavailable_selections() {
        assert!(validate_artifact_picker_selection("").is_err());
        assert!(validate_artifact_picker_selection("relative\\artifacts").is_err());
        let executable = std::env::current_exe().unwrap();
        assert!(validate_artifact_picker_selection(executable.to_str().unwrap()).is_err());
        assert!(
            validate_artifact_picker_selection("C:\\definitely-missing-jasonshell-artifacts")
                .is_err()
        );
    }
}
