#![allow(dead_code)]

pub mod surfaces {
    pub const TOP_BAR: &str = "top-bar";
    pub const BOTTOM_BAR: &str = "bottom-bar";
    pub const TASK_PREVIEW: &str = "task-preview";
    pub const SEARCH_PANEL: &str = "search-panel";
    pub const STACK_POPUP: &str = "stack-popup";
    pub const PROCESS_MANAGER: &str = "process-manager";
    pub const QUICK_LAUNCH_PANEL: &str = "quick-launch-panel";
    pub const TASK_GALLERY: &str = "task-gallery";
    pub const SETTINGS_PANEL: &str = "settings-panel";
    pub const TRAY_PANEL: &str = "tray-panel";
    pub const TERMINAL_PANEL: &str = "terminal-panel";
    pub const COMMAND_PANEL: &str = "command-panel";
    pub const QUICK_COMMAND_NOTIFICATION: &str = "quick-command-notification";
    pub const AUDIO_PANEL: &str = "audio-panel";
    pub const SPEECH_HISTORY_PANEL: &str = "speech-history-panel";
    pub const CALENDAR_PANEL: &str = "calendar-panel";
    pub const NOTIFICATION_CENTER: &str = "notification-center";
    pub const ISLAND_PANEL: &str = "island-panel";
    pub const CONTEXT_MENU_OVERLAY: &str = "context-menu-overlay";
    pub const SPEECH_INDICATOR: &str = "speech-indicator";
    pub const NETWORK_CARD: &str = "network-card";

    pub const ALL: &[&str] = &[
        TOP_BAR,
        BOTTOM_BAR,
        TASK_PREVIEW,
        SEARCH_PANEL,
        STACK_POPUP,
        PROCESS_MANAGER,
        QUICK_LAUNCH_PANEL,
        TASK_GALLERY,
        SETTINGS_PANEL,
        TRAY_PANEL,
        TERMINAL_PANEL,
        COMMAND_PANEL,
        QUICK_COMMAND_NOTIFICATION,
        AUDIO_PANEL,
        SPEECH_HISTORY_PANEL,
        CALENDAR_PANEL,
        NOTIFICATION_CENTER,
        ISLAND_PANEL,
        CONTEXT_MENU_OVERLAY,
        SPEECH_INDICATOR,
        NETWORK_CARD,
    ];
}

/// Command names, generated from `ipc/commands.json` (the single inventory).
pub mod commands {
    include!(concat!(env!("OUT_DIR"), "/ipc_command_consts.rs"));
}

pub mod events {
    /// One list defines every event: the `&str` constants, `ALL`, and the `ENTRIES`
    /// table that `src/ipc/bindings.ts` is generated from.
    macro_rules! event_inventory {
        ($($ident:ident = $name:literal,)*) => {
            $(pub const $ident: &str = $name;)*
            pub const ALL: &[&str] = &[$($ident),*];
            /// `(constant identifier, event name)` in declaration order.
            pub const ENTRIES: &[(&str, &str)] = &[$((stringify!($ident), $name)),*];
        };
    }

    event_inventory! {
        CONTEXT_MENU_OVERLAY_OPEN = "context-menu-overlay:open",
        CONTEXT_MENU_OVERLAY_SELECT = "context-menu-overlay:select",
        TASK_PREVIEW_HIDE_REQUEST = "task-preview:hide-request",
        TERMINAL_PANEL_ACTIVITY = "terminal-panel:activity",
        AUDIO_PANEL_OPEN = "audio-panel:open",
        QUICK_COMMANDS_TOGGLE = "quick-commands:toggle",
        QUICK_COMMAND_NOTIFICATION_OPEN_PANEL = "quick-command-notification:open-panel",
        COMMAND_PANEL_NOTIFICATION_TARGET = "command-panel:notification-target",
        SNIP_CONTEXT = "snip:context",
        SNIP_ARMED = "snip:armed",
        SNIP_PREPARE_BAR = "snip:prepare_bar",
        SNIP_RELEASE_BAR = "snip:release_bar",
        SNIP_HOTKEY_FEEDBACK = "snip:hotkey_feedback",
        AUDIO_PANEL_CLOSED = "audio-panel:closed",
        SPEECH_HISTORY_PANEL_OPEN = "speech-history-panel:open",
        SPEECH_HISTORY_PANEL_CLOSED = "speech-history-panel:closed",
        CALENDAR_PANEL_CLOSED = "calendar-panel:closed",
        NOTIFICATION_CENTER_OPEN = "notification-center:open",
        NOTIFICATION_CENTER_CLOSED = "notification-center:closed",
        NOTIFICATION_CENTER_OPEN_COMMAND_PANEL = "notification-center:open-command-panel",
        ISLAND_PANEL_OPEN = "island-panel:open",
        ISLAND_PANEL_CLOSED = "island-panel:closed",
        PANEL_GEOMETRY_PLACED = "panel-geometry:placed",
        NETWORK_CARD_OPEN = "network-card:open",
        NETWORK_CARD_CLOSED = "network-card:closed",
        NETWORK_CARD_HOVER = "network-card:hover",
        COMMAND_PANEL_CLOSED = "command-panel:closed",
        TERMINAL_PANEL_OPEN = "terminal-panel:open",
        TERMINAL_PANEL_CLOSED = "terminal-panel:closed",
        PROCESS_MANAGER_OPEN = "process-manager:open",
        PROCESS_MANAGER_CLOSED = "process-manager:closed",
        SEARCH_TOGGLE_CENTERED = "search:toggle-centered",
        TERMINAL_TOGGLE_PANEL = "terminal:toggle-panel",
        STACK_BROWSER_TOGGLE = "stack-browser:toggle",
        SPEECH_TOGGLE = "speech:toggle",
        SEARCH_ENGINE_PROGRESS = "search-engine:progress",
        SEARCH_INDEX_REFRESHED = "search-index:refreshed",
        SEARCH_PANEL_ACTION = "search-panel:action",
        SEARCH_PANEL_ACTION_RESULT = "search-panel:action-result",
        SEARCH_PANEL_ACTIVATE = "search-panel:activate",
        SEARCH_PANEL_CLOSED = "search-panel:closed",
        SEARCH_PANEL_EXPAND_GROUP = "search-panel:expand-group",
        SEARCH_PANEL_INTERACTION = "search-panel:interaction",
        SEARCH_PANEL_KEY = "search-panel:key",
        SEARCH_PANEL_PIN_FOLDER = "search-panel:pin-folder",
        SEARCH_PANEL_QUERY = "search-panel:query",
        SEARCH_PANEL_SELECT = "search-panel:select",
        SEARCH_PANEL_SELECTION = "search-panel:selection",
        SEARCH_PANEL_UPDATE = "search-panel:update",
        STACK_POPUP_OPEN = "stack-popup:open",
        STACK_FOLDER_CHANGED = "stack-popup:folder-changed",
        STACK_FOLDER_WATCH_ERROR = "stack-popup:folder-watch-error",
        STACK_POPUP_CLOSE_REQUESTED = "stack-popup:close-requested",
        STACK_FILE_OPERATION_PROGRESS = "stack-operation:progress",
        STACK_POPUP_CLOSED = "stack-popup:closed",
        STACK_TERMINAL_CLOSED = "stack-terminal:closed",
        TASK_PREVIEW_HIDE = "task-preview:hide",
        TASK_PREVIEW_HOVER_ENTER = "task-preview:hover-enter",
        TASK_PREVIEW_UPDATE = "task-preview:update",
        TOP_BAR_PIN_MENU_ACTION = "top-bar:pin-menu-action",
        QUICK_COMMAND_RUN_UPDATED = "quick-command:run-updated",
        QUICK_LAUNCH_PANEL_OPEN = "quick-launch-panel:open",
        QUICK_LAUNCH_PANEL_CLOSED = "quick-launch-panel:closed",
        TASK_GALLERY_OPEN = "task-gallery:open",
        TASK_GALLERY_CLOSED = "task-gallery:closed",
        SPEECH_VOICE_LEVEL = "speech:voice-level",
        TRAY_PANEL_CLOSED = "tray-panel:closed",
        TRAY_PANEL_OPEN = "tray-panel:open",
        TRAY_PANEL_HOVER = "tray-panel:hover",
        PROCESS_MANAGER_OPEN_REQUESTED = "process-manager:open-requested",
        SETTINGS_OPEN_REQUESTED = "settings:open-requested",
        SEARCH_PREFILL_REQUESTED = "search:prefill-requested",
        THEME_SELECT_REQUESTED = "theme:select-requested",
        STACK_BROWSER_OPEN_PATH = "stack-browser:open-path",
        STANDARD_HOTKEYS_CAPTURE = "standard-hotkeys:capture",
        SURFACE_CLOSING = "surface:closing",
        SURFACE_CLOSING_CANCELLED = "surface:closing-cancelled",
        SURFACE_SHOWN = "surface:shown",
        BACKDROP_CHANGED = "backdrop:changed",
    }
}

#[cfg(test)]
mod tests {
    use super::{commands, events, surfaces};
    use crate::shell_windows;
    use std::collections::HashSet;

    #[test]
    fn shell_surface_contract_contains_current_windows() {
        assert_eq!(
            surfaces::ALL,
            &[
                "top-bar",
                "bottom-bar",
                "task-preview",
                "search-panel",
                "stack-popup",
                "process-manager",
                "quick-launch-panel",
                "task-gallery",
                "settings-panel",
                "tray-panel",
                "terminal-panel",
                "command-panel",
                "quick-command-notification",
                "audio-panel",
                "speech-history-panel",
                "calendar-panel",
                "notification-center",
                "island-panel",
                "context-menu-overlay",
                "speech-indicator",
                "network-card",
            ]
        );
    }

    #[test]
    fn shell_surface_contract_includes_all_shipped_shell_windows() {
        let contracted_labels = surfaces::ALL.iter().copied().collect::<HashSet<_>>();
        let missing_labels = shell_windows::ALL_LABELS
            .iter()
            .copied()
            .filter(|label| !contracted_labels.contains(label))
            .collect::<Vec<_>>();

        assert!(
            missing_labels.is_empty(),
            "contracts::surfaces::ALL is missing shipped shell window labels: {:?}",
            missing_labels
        );
    }

    #[test]
    fn new_command_contracts_are_unique_and_stable() {
        let unique = commands::ALL.iter().copied().collect::<HashSet<_>>();
        assert_eq!(unique.len(), commands::ALL.len());
        assert_eq!(
            commands::CLOSE_TASK_GALLERY_WINDOW,
            "close_task_gallery_window"
        );
        assert!(unique.contains(commands::CLOSE_TASK_GALLERY_WINDOW));
        assert!(unique.contains("load_shell_settings"));
        assert!(unique.contains("save_shell_settings"));
        assert!(unique.contains("get_taskbar_runtime_diagnostics"));
        assert!(unique.contains("request_taskbar_windows_refresh"));
        assert!(unique.contains("show_stack_popup"));
        assert!(unique.contains("toggle_stack_popup"));
        assert!(unique.contains("begin_stack_popup_focus_loss_hold"));
        assert!(unique.contains("end_stack_popup_focus_loss_hold"));
        assert!(unique.contains("resize_stack_popup"));
        assert!(unique.contains("read_stack_folder"));
        assert!(unique.contains("read_stack_basic_text_file"));
        assert!(unique.contains("save_stack_basic_text_file"));
        assert!(unique.contains("get_stack_git_status"));
        assert!(unique.contains("stack_git_add_paths"));
        assert!(unique.contains("stack_git_ignore_path"));
        assert!(unique.contains("stack_git_commit"));
        assert!(unique.contains("stack_git_commit_files"));
        assert!(unique.contains("stack_git_commit_file_diff"));
        assert!(unique.contains("stack_git_log"));
        assert!(unique.contains("stack_git_tree"));
        assert!(unique.contains("stack_git_branches"));
        assert!(unique.contains("stack_git_fetch"));
        assert!(unique.contains("stack_git_pull"));
        assert!(unique.contains("stack_git_push"));
        assert!(unique.contains("stack_git_checkout_branch"));
        assert!(unique.contains("stack_git_create_branch"));
        assert!(unique.contains("stack_git_delete_branch"));
        assert!(unique.contains("list_stack_open_with_candidates"));
        assert!(unique.contains("open_stack_item_with_app"));
        assert!(unique.contains("start_stack_file_drag"));
        assert!(unique.contains("new_stack_text_file"));
        assert!(unique.contains("open_stack_terminal_here"));
        assert!(unique.contains("open_stack_folder_in_vscode"));
        assert!(unique.contains("start_stack_terminal"));
        assert!(unique.contains("attach_stack_terminal_session"));
        assert!(unique.contains("write_stack_terminal"));
        assert!(unique.contains("resize_stack_terminal"));
        assert!(unique.contains("stop_stack_terminal"));
        assert!(unique.contains("ack_stack_terminal_output"));
        assert!(unique.contains("get_stack_terminal_cwd"));
        assert!(unique.contains("record_diagnostic"));
        assert!(unique.contains("export_diagnostics"));
        assert!(unique.contains("show_task_gallery"));
        assert!(unique.contains("hide_task_gallery"));
        assert!(unique.contains("hide_task_gallery_on_focus_loss"));
        assert!(unique.contains("activate_task_gallery_window"));
        assert!(unique.contains("show_task_gallery_window_preview"));
        assert!(unique.contains("hide_task_gallery_window_preview"));
        assert!(unique.contains("show_quick_launch_panel"));
        assert!(unique.contains("hide_quick_launch_panel_on_focus_loss"));
        assert!(unique.contains("hide_quick_launch_panel"));
        assert!(unique.contains("select_quick_launch_panel"));
        assert!(unique.contains("run_quick_launch_panel_as_admin"));
        assert!(unique.contains("show_settings_panel"));
        assert!(unique.contains("hide_settings_panel"));
        assert!(unique.contains("show_tray_panel"));
        assert!(unique.contains("hide_tray_panel"));
        assert!(unique.contains("show_command_panel"));
        assert!(unique.contains("hide_command_panel"));
        assert!(unique.contains("show_audio_panel"));
        assert!(unique.contains("hide_audio_panel"));
        assert!(unique.contains("show_calendar_panel"));
        assert!(unique.contains("hide_calendar_panel"));
        assert!(unique.contains("subscribe_state"));
        assert!(unique.contains("ack_state"));
        assert!(unique.contains("unsubscribe_state"));
        assert!(unique.contains("set_master_volume"));
        assert!(unique.contains("set_app_volume"));
        assert!(unique.contains("set_default_audio_input_device"));
        assert!(unique.contains("set_default_audio_output_device"));
        assert!(unique.contains("invoke_system_tray_icon"));
        assert!(unique.contains("run_quick_command"));
        assert!(unique.contains("stop_quick_command"));
        assert!(unique.contains("save_quick_commands_settings"));
        assert!(unique.contains("pick_quick_command_artifact_location"));
        assert!(unique.contains("open_quick_command_artifact_location"));
        assert!(unique.contains("copy_speech_history_transcript"));
    }

    #[test]
    fn core_event_contracts_are_stable() {
        // Wire names are API: the pre-existing inventory must stay present, and the
        // generated table (`ENTRIES`) must describe exactly the constants of `ALL`.
        let stable = [
            "audio-panel:open",
            "quick-commands:toggle",
            "quick-command-notification:open-panel",
            "command-panel:notification-target",
            "snip:context",
            "snip:armed",
            "snip:prepare_bar",
            "snip:release_bar",
            "snip:hotkey_feedback",
            "audio-panel:closed",
            "speech-history-panel:open",
            "speech-history-panel:closed",
            "calendar-panel:closed",
            "notification-center:open",
            "notification-center:closed",
            "island-panel:open",
            "island-panel:closed",
            "network-card:open",
            "network-card:closed",
            "network-card:hover",
            "command-panel:closed",
            "terminal-panel:open",
            "terminal-panel:closed",
            "process-manager:open",
            "process-manager:closed",
            "search:toggle-centered",
            "terminal:toggle-panel",
            "stack-browser:toggle",
            "speech:toggle",
            "search-engine:progress",
            "search-index:refreshed",
            "search-panel:activate",
            "search-panel:closed",
            "search-panel:interaction",
            "search-panel:key",
            "search-panel:pin-folder",
            "search-panel:query",
            "search-panel:select",
            "search-panel:selection",
            "search-panel:update",
            "stack-popup:open",
            "stack-popup:folder-changed",
            "stack-popup:folder-watch-error",
            "stack-popup:close-requested",
            "stack-operation:progress",
            "stack-popup:closed",
            "stack-terminal:closed",
            "task-preview:hide",
            "task-preview:hover-enter",
            "task-preview:hide-request",
            "task-preview:update",
            "top-bar:pin-menu-action",
            "quick-command:run-updated",
            "quick-launch-panel:open",
            "quick-launch-panel:closed",
            "task-gallery:open",
            "task-gallery:closed",
            "speech:voice-level",
            "tray-panel:closed",
            "tray-panel:open",
            "tray-panel:hover",
            "context-menu-overlay:open",
            "context-menu-overlay:select",
            "terminal-panel:activity",
        ];
        for name in stable {
            assert!(
                events::ALL.contains(&name),
                "{name} left the event inventory"
            );
        }
        let unique: std::collections::BTreeSet<_> = events::ALL.iter().collect();
        assert_eq!(unique.len(), events::ALL.len(), "duplicate event name");
        assert_eq!(
            events::ENTRIES
                .iter()
                .map(|(_, name)| *name)
                .collect::<Vec<_>>(),
            events::ALL
        );
        // Events nothing consumed or that could carry secrets are gone, not deprecated.
        for removed in [
            "task:started",
            "task:output",
            "task:completed",
            "calendar-panel:open",
            // Replaced by state-feed topics (src-tauri/src/state_feed).
            "ui-state:changed",
            "stack-pins:updated",
            "taskbar:windows-snapshot",
            "taskbar:refresh-windows",
            "taskbar:refresh-launchers",
            "settings:changed",
            "speech:status-changed",
            "updater:status-changed",
        ] {
            assert!(
                !events::ALL.contains(&removed),
                "{removed} should stay removed"
            );
        }
    }
}
