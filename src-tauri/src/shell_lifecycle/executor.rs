//! Production [`Executor`]: maps planner actions onto the existing AppBar,
//! Explorer, tray, hook and panel code. Every mutating action first checks the
//! graceful-exit admission, so nothing is re-hidden or re-reserved once exit has
//! been accepted.

use super::planner::{Action, ActionResult};
use super::window::EndSessionLatch;
use super::worker::Executor;
use crate::appbar::lifecycle_ops as ops;
use crate::shell_windows::{
    AUDIO_PANEL_LABEL, CALENDAR_PANEL_LABEL, ISLAND_PANEL_LABEL, NETWORK_CARD_LABEL,
    NOTIFICATION_CENTER_LABEL, SEARCH_PANEL_LABEL, SPEECH_HISTORY_PANEL_LABEL, STACK_POPUP_LABEL,
    TRAY_PANEL_LABEL,
};
use crate::surface_hide::Reason;
use std::sync::Arc;
use std::time::Duration;
use tauri::{AppHandle, Manager};

/// ABM_ACTIVATE / ABM_WINDOWPOSCHANGED message numbers (`shellapi.h`).
const ABM_ACTIVATE: u32 = 0x0000_0006;
const ABM_WINDOWPOSCHANGED: u32 = 0x0000_0009;

/// Best-effort restore budget for `WM_ENDSESSION(TRUE)`; the window procedure
/// waits slightly longer than this.
const END_SESSION_RESTORE_BUDGET: Duration = Duration::from_millis(1800);

pub struct AppExecutor {
    pub app: AppHandle,
    pub latch: Arc<EndSessionLatch>,
}

impl Executor for AppExecutor {
    fn execute(&mut self, action: Action) -> ActionResult {
        if matches!(action, Action::RestoreForEndSession) {
            if !crate::graceful_exit::is_exit_accepted(&self.app) {
                restore_for_end_session(&self.app);
            }
            // Release the window procedure whether or not there was work to do.
            self.latch.signal();
            return ActionResult::Done;
        }
        if crate::graceful_exit::is_exit_accepted(&self.app) {
            return ActionResult::Unchanged;
        }
        match action {
            Action::PausePollers => {
                super::pollers::set_paused(true);
                // Lock, disconnect and suspend: clipboard history data goes, its setting stays.
                crate::clipboard_history::clear_on_pause(&self.app);
                // A listening or processing voice command session is discarded too.
                crate::speech_runtime::cancel_voice_command(&self.app);
                ActionResult::Done
            }
            Action::ResumePollers => {
                super::pollers::set_paused(false);
                super::pollers::wake_fullscreen();
                crate::explorer::request_taskbar_reconcile();
                ActionResult::Done
            }
            Action::FullscreenHint(_) => {
                // A hint only wakes the guard; the guard's own foreground check
                // remains the single decision-maker.
                super::pollers::wake_fullscreen();
                ActionResult::Done
            }
            Action::ForwardBarActivate { hwnd, active } => {
                ops::forward_appbar_message(hwnd, ABM_ACTIVATE, isize::from(active));
                ActionResult::Done
            }
            Action::ForwardBarWindowPosChanged { hwnd } => {
                ops::forward_appbar_message(hwnd, ABM_WINDOWPOSCHANGED, 0);
                ActionResult::Done
            }
            Action::RehideTaskbar => ops::rehide_taskbars(&self.app).into_result(),
            Action::ReregisterAppBars => {
                // Explorer restarted: no command may reach a stale strip registration.
                crate::secondary_bars::note_explorer_restarted();
                let result = ops::apply(&self.app, true).into_result();
                // The primary bars first. Any later reconcile (this one once Explorer accepts AppBars again, or the
                // next relayout or settings save) re-registers every strip that lost its registration; the strips
                // keep their windows and their feed meanwhile.
                if result != ActionResult::Retry {
                    crate::secondary_bars::reconcile(&self.app);
                }
                result
            }
            Action::Relayout => {
                let outcome = ops::apply(&self.app, false);
                if outcome == ops::Outcome::Changed {
                    hide_open_panels(&self.app);
                }
                // After the primary relayout (display, DPI, work area, resume, any bar's ABN_POSCHANGED).
                // Idempotent: matching geometry performs no OS work, so our own ABM echo cannot loop.
                crate::secondary_bars::reconcile(&self.app);
                outcome.into_result()
            }
            Action::ReconcileSecondaryBars => {
                crate::secondary_bars::reconcile(&self.app);
                ActionResult::Done
            }
            Action::RediscoverTray => rediscover_tray(&self.app),
            Action::ReregisterShellHook => reregister_shell_hook(&self.app),
            Action::RestoreForEndSession => ActionResult::Done, // handled above
        }
    }

    fn session_is_interactive(&mut self) -> bool {
        session_is_interactive()
    }
}

/// Backstop for a lost resume/unlock/connect event: the session is connected
/// (`WTSActive`) and the input desktop is the default one (not the lock screen).
fn session_is_interactive() -> bool {
    use windows::Win32::System::RemoteDesktop::{
        WTSActive, WTSFreeMemory, WTSQuerySessionInformationW, WTSSessionInfoEx, WTSINFOEXW,
        WTS_CURRENT_SESSION,
    };

    let mut buffer = windows::core::PWSTR::null();
    let mut bytes = 0_u32;
    // SAFETY: the out-pointers reference live stack values; the buffer is freed below.
    let queried = unsafe {
        WTSQuerySessionInformationW(
            None,
            WTS_CURRENT_SESSION,
            WTSSessionInfoEx,
            &mut buffer,
            &mut bytes,
        )
    }
    .is_ok()
        && !buffer.is_null()
        && bytes as usize >= std::mem::size_of::<WTSINFOEXW>();
    let mut interactive = false;
    if queried {
        // SAFETY: the buffer holds a WTSINFOEXW of at least the size checked above.
        let info = unsafe { std::ptr::read_unaligned(buffer.0 as *const WTSINFOEXW) };
        if info.Level == 1 {
            // SAFETY: Level 1 means the WTSInfoExLevel1 union member is valid.
            let level1 = unsafe { info.Data.WTSInfoExLevel1 };
            interactive =
                level1.SessionState == WTSActive && session_flags_say_unlocked(level1.SessionFlags);
        }
    }
    if !buffer.is_null() {
        // SAFETY: allocated by WTSQuerySessionInformationW.
        unsafe { WTSFreeMemory(buffer.0.cast()) };
    }
    interactive
}

/// `WTSINFOEX_LEVEL1.SessionFlags` is the authority for the lock state
/// (`WTS_SESSIONSTATE_UNLOCK` = 1, `WTS_SESSIONSTATE_LOCK` = 0 on Windows 10 and
/// later). Windows 7 reports these inverted; this build targets Windows 10+.
/// `OpenInputDesktop` is deliberately not used: it is not a lock signal.
pub(crate) fn session_flags_say_unlocked(flags: i32) -> bool {
    flags == 1
}

fn restore_for_end_session(app: &AppHandle) {
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    let restore_app = app.clone();
    let spawned = std::thread::Builder::new()
        .name("jasonshell-endsession-restore".into())
        .spawn(move || {
            crate::appbar::restore_on_shell_exit(&restore_app);
            let _ = done_tx.send(());
        });
    if spawned.is_ok() && done_rx.recv_timeout(END_SESSION_RESTORE_BUDGET).is_err() {
        tracing::warn!("end-session restore exceeded its budget; the OS will end the process");
    }
}

/// Explorer's tray toolbars are rediscovered on every enumeration (the `tray-icons` feed source and
/// this probe), but an open tray panel still carries ids from the old Explorer. Close
/// it, then probe that the new tray is reachable (retry while it is not).
fn rediscover_tray(app: &AppHandle) -> ActionResult {
    hide_if_visible(app, TRAY_PANEL_LABEL, |app| {
        // The tray panel is stale, not dismissed: no exit motion.
        let _ = crate::tray_panel::hide_tray_panel_for(app, Reason::Relayout);
    });
    match crate::system_tray::list_system_tray_icons_blocking() {
        Ok(_) => ActionResult::Done,
        Err(_) => ActionResult::Retry,
    }
}

/// Re-creates the shell hook window. A no-op unless the optional native hooks
/// are enabled (they are opt-in).
fn reregister_shell_hook(app: &AppHandle) -> ActionResult {
    crate::task_windows::stop_taskbar_hooks();
    match crate::task_windows::start_taskbar_hooks(app.clone()) {
        Ok(()) => ActionResult::Done,
        Err(_) => ActionResult::Retry,
    }
}

fn hide_if_visible(app: &AppHandle, label: &str, hide: impl FnOnce(&AppHandle)) {
    let visible = app
        .get_webview_window(label)
        .and_then(|window| window.is_visible().ok())
        .unwrap_or(false);
    // A lazy panel whose open is still pending (created or being created, not shown yet) has no
    // visible window but must be closed too, or it would appear at its stale anchor afterwards.
    if visible || crate::lazy_windows::is_opening(app, label) {
        hide(app);
    }
}

/// Popups are anchored to the bars; after the bars moved they would sit in the
/// wrong place, so close them through their normal paths (which also tell the
/// top bar). The Stack Browser goes through its dirty-editor guard.
fn hide_open_panels(app: &AppHandle) {
    // The bars moved: these popups are stale at once, so none of them plays an exit motion.
    hide_if_visible(app, SEARCH_PANEL_LABEL, |app| {
        let _ = crate::search_panel::hide_search_panel_for(app, Reason::Relayout);
    });
    hide_if_visible(app, AUDIO_PANEL_LABEL, |app| {
        let _ = crate::audio_panel::hide_audio_panel_for(app, Reason::Relayout);
    });
    hide_if_visible(app, CALENDAR_PANEL_LABEL, |app| {
        let _ = crate::calendar_panel::hide_calendar_panel_for(app, Reason::Relayout);
    });
    hide_if_visible(app, NOTIFICATION_CENTER_LABEL, |app| {
        let _ = crate::notification_center::hide_notification_center_for(app, Reason::Relayout);
    });
    hide_if_visible(app, ISLAND_PANEL_LABEL, |app| {
        let _ = crate::island_panel::hide_island_panel_for(app, Reason::Relayout);
    });
    hide_if_visible(app, NETWORK_CARD_LABEL, |app| {
        let _ = crate::network_card::hide_network_card_for(app, Reason::Relayout);
    });
    hide_if_visible(app, SPEECH_HISTORY_PANEL_LABEL, |app| {
        let _ = crate::speech_history_panel::hide_speech_history_panel_for(app, Reason::Relayout);
    });
    hide_if_visible(app, TRAY_PANEL_LABEL, |app| {
        let _ = crate::tray_panel::hide_tray_panel_for(app, Reason::Relayout);
    });
    if let Some(stack) = app.get_webview_window(STACK_POPUP_LABEL) {
        if stack.is_visible().unwrap_or(false) {
            let _ = crate::ipc::emit::to_label(
                &stack,
                stack.label(),
                crate::contracts::events::STACK_POPUP_CLOSE_REQUESTED,
                (),
            );
            return;
        }
    }
    // Pending, unshown open: nothing to guard (no editor exists yet), so cancel it outright.
    if crate::lazy_windows::is_opening(app, STACK_POPUP_LABEL) {
        let _ = crate::stack_popup::hide_stack_popup(app.clone());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn abm_message_numbers_match_shellapi() {
        use windows::Win32::UI::Shell::{
            ABM_ACTIVATE as SDK_ACTIVATE, ABM_WINDOWPOSCHANGED as SDK_POS,
        };
        assert_eq!(ABM_ACTIVATE, SDK_ACTIVATE);
        assert_eq!(ABM_WINDOWPOSCHANGED, SDK_POS);
    }

    #[test]
    fn session_flags_follow_the_windows_10_semantics() {
        use windows::Win32::System::RemoteDesktop::{
            WTS_SESSIONSTATE_LOCK, WTS_SESSIONSTATE_UNLOCK,
        };
        assert!(session_flags_say_unlocked(WTS_SESSIONSTATE_UNLOCK as i32));
        assert!(!session_flags_say_unlocked(WTS_SESSIONSTATE_LOCK as i32));
        assert!(
            !session_flags_say_unlocked(-1),
            "unknown values are not 'unlocked'"
        );
    }

    #[test]
    fn the_real_session_probe_runs_without_panicking() {
        // Read-only query of this session; the value depends on the machine state.
        let _ = session_is_interactive();
    }

    #[test]
    fn end_session_restore_budget_fits_inside_the_window_procedure_wait() {
        assert!(END_SESSION_RESTORE_BUDGET < super::super::window::END_SESSION_BUDGET);
    }
}
