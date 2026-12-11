//! Mutual exclusion of the transient top-bar flyouts (audio, calendar, tray, notification center, island,
//! speech history, quick commands): opening one closes the others that are on screen. The persistent windows
//! (terminal, Settings, Process Manager, the Stack popup) are independent and never touched here.

use crate::surface_hide::Reason;
use tauri::{AppHandle, Manager};

fn is_open(app_handle: &AppHandle, label: &str) -> bool {
    app_handle
        .get_webview_window(label)
        .is_some_and(|window| window.is_visible().unwrap_or(false))
}

/// Closes every transient flyout except `label` (the one about to open) that is currently visible.
///
/// `Reason::CloseButton` matches the renderer's own sibling close (`hide_*_panel` commands default to it): an
/// animated dismissal whose closed event reaches the top bar, and it never counts as a blur dismissal, so the
/// reopen refusal is not armed for a flyout the user did not blur. A flyout already hiding for an earlier
/// reason is joined by the policy machine rather than closed twice.
pub(crate) fn close_other_flyouts(app_handle: &AppHandle, label: &str) {
    use crate::shell_windows::{
        AUDIO_PANEL_LABEL, CALENDAR_PANEL_LABEL, COMMAND_PANEL_LABEL, ISLAND_PANEL_LABEL,
        NOTIFICATION_CENTER_LABEL, SPEECH_HISTORY_PANEL_LABEL, TRAY_PANEL_LABEL,
    };
    let other_is_open = |other: &str| other != label && is_open(app_handle, other);
    if other_is_open(AUDIO_PANEL_LABEL) {
        let _ = crate::audio_panel::hide_audio_panel_for(app_handle, Reason::CloseButton);
    }
    if other_is_open(CALENDAR_PANEL_LABEL) {
        let _ = crate::calendar_panel::hide_calendar_panel_for(app_handle, Reason::CloseButton);
    }
    if other_is_open(TRAY_PANEL_LABEL) {
        let _ = crate::tray_panel::hide_tray_panel_for(app_handle, Reason::CloseButton);
    }
    if other_is_open(NOTIFICATION_CENTER_LABEL) {
        let _ = crate::notification_center::hide_notification_center_for(
            app_handle,
            Reason::CloseButton,
        );
    }
    if other_is_open(ISLAND_PANEL_LABEL) {
        let _ = crate::island_panel::hide_island_panel_for(app_handle, Reason::CloseButton);
    }
    if other_is_open(SPEECH_HISTORY_PANEL_LABEL) {
        let _ = crate::speech_history_panel::hide_speech_history_panel_for(
            app_handle,
            Reason::CloseButton,
        );
    }
    if other_is_open(COMMAND_PANEL_LABEL) {
        let _ = crate::command_panel::hide_command_panel_for(app_handle, Reason::CloseButton);
    }
}
