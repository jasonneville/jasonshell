#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![cfg_attr(not(target_os = "windows"), allow(dead_code))]
#![deny(clashing_extern_declarations)]

mod atomic_file;
#[cfg(test)]
#[path = "atomic_file_tests.rs"]
mod atomic_file_tests;
mod audio;
mod audio_peak;
mod audio_panel;
mod automation;
#[cfg(test)]
#[path = "automation_tier3_tests.rs"]
mod automation_tier3_tests;
mod backdrop;
mod calendar_panel;
mod clipboard_exclusion;
mod clipboard_history;
#[cfg(test)]
#[path = "clipboard_history_tier3_tests.rs"]
mod clipboard_history_tier3_tests;
#[cfg(test)]
#[path = "clipboard_history_tier3b_tests.rs"]
mod clipboard_history_tier3b_tests;
#[cfg(test)]
#[path = "clipboard_history_tier3c_tests.rs"]
mod clipboard_history_tier3c_tests;
#[cfg(target_os = "windows")]
mod clipboard_listener;
mod command_panel;
mod completion_sound;
mod context_menu_overlay;
mod contracts;
mod custom_fonts;
#[cfg(test)]
#[path = "custom_fonts_tests.rs"]
mod custom_fonts_tests;
mod custom_hotkeys;
#[cfg(test)]
#[path = "custom_hotkeys_tier3_tests.rs"]
mod custom_hotkeys_tier3_tests;
mod diagnostics;
mod foreground_privilege;
#[cfg(test)]
#[path = "foreground_privilege_tests.rs"]
mod foreground_privilege_tests;
#[cfg(test)]
#[path = "governor_tier3_tests.rs"]
mod governor_tier3_tests;
mod graceful_exit;
mod icon_store;
mod installer_exit;
mod ipc;
mod island_glance;
mod island_panel;
mod launchers;
mod layout;
mod lazy_windows;
mod media_session;
mod native_release;
mod network_card;
#[cfg(test)]
#[path = "native_release_tests.rs"]
mod native_release_tests;
mod notification_center;
mod observability;
mod process_flags;
mod process_manager;
#[cfg(windows)]
mod quick_command_notification;
mod quick_command_notification_queue;
#[cfg(test)]
#[path = "quick_command_notification_tier1_tests.rs"]
mod quick_command_notification_tier1_tests;
mod quick_commands;
mod quick_launch_panel;
#[cfg(test)]
#[path = "reliability_guard_tests.rs"]
mod reliability_guard_tests;
mod search;
mod search_panel;
mod search_plugins;
#[cfg(test)]
#[path = "search_plugins_tier3_tests.rs"]
mod search_plugins_tier3_tests;
mod search_sources;
mod secondary_bars;
#[cfg(test)]
#[path = "security_guard_tests.rs"]
mod security_guard_tests;
mod settings;
mod settings_panel;
mod shell_action;
#[cfg(test)]
#[path = "shell_action_tier3_tests.rs"]
mod shell_action_tier3_tests;
mod shell_executor;
mod shell_paths;
mod shell_windows;
mod shutdown_workers;
mod snipping;
#[cfg(test)]
#[path = "snipping_escape_hotkey_tests.rs"]
mod snipping_escape_hotkey_tests;
mod speech;
mod speech_clipboard;
mod speech_history_panel;
mod speech_model;
mod speech_model_download;
mod speech_model_install;
mod speech_model_pool;
#[cfg(test)]
mod speech_paste_back_sec_pending_tests;
#[cfg(test)]
mod speech_paste_back_sec_tests;
mod speech_runtime;
mod speech_streaming;
mod speech_target;
mod stack_popup;
mod state_feed;
mod surface_hide;
mod sync_ext;
mod system_power;
mod system_status;
mod task_gallery;
mod task_preview;
mod task_windows;
mod taskbar_menu;
mod terminal_panel;
mod theme_catalog;
mod tray_panel;
mod ui_state;
mod updater;
mod updater_machine;
mod updater_stage;
mod virtual_desktop;
mod voice_command;
mod weather;
#[cfg(test)]
#[path = "voice_command_tier3_tests.rs"]
mod voice_command_tier3_tests;
mod webview_recovery;
mod window_snap;
#[cfg(test)]
#[path = "window_snap_tier3_tests.rs"]
mod window_snap_tier3_tests;
#[cfg(test)]
#[path = "window_snap_tier3c_tests.rs"]
mod window_snap_tier3c_tests;
mod windows_key_hook;
mod workspaces;

#[cfg(target_os = "windows")]
mod system_tray;

#[cfg(target_os = "windows")]
mod appbar;
#[cfg(target_os = "windows")]
mod explorer;
#[cfg(target_os = "windows")]
mod shell_lifecycle;

use crate::ipc::IpcError;
use std::sync::Mutex;
use std::time::Duration;
#[cfg(target_os = "windows")]
use tauri::{Emitter, Manager, RunEvent, WindowEvent};

#[cfg(target_os = "windows")]
use appbar::ShellRuntimeState;

#[cfg(not(target_os = "windows"))]
fn main() {
    eprintln!(
        "JasonShell must be run as a native Windows build. Running it inside WSL builds a \
Linux/WSLg app, so Win32 AppBar edge binding, Windows task-window discovery, shell icons, and \
Windows Search are unavailable. Run `npm run tauri dev` from Windows PowerShell or Windows \
Terminal with Windows Node.js/Rust installed."
    );
    std::process::exit(1);
}

#[cfg(target_os = "windows")]
fn main() {
    // SEC-02: drop the current directory from the DLL search order before any
    // other startup work can load a library.
    {
        use windows::core::w;
        use windows::Win32::System::LibraryLoader::SetDllDirectoryW;
        // SAFETY: constant empty wide string; process-wide DLL search setting.
        let _ = unsafe { SetDllDirectoryW(w!("")) };
    }
    // A probe request must never fall through into ordinary shell startup.
    #[cfg(not(all(debug_assertions, feature = "text-document-feasibility")))]
    if std::env::var_os("P02_NATIVE_PROBE_ROOT").is_some() {
        eprintln!("P02 native probe requires a debug build with text-document-feasibility enabled");
        std::process::exit(2);
    }
    // Private clipboard owner must branch before any Tauri/AppBar/hook startup.
    // Only exact Rust-owned helper arguments enter this metadata/binary pipe path.
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args
        .iter()
        .any(|arg| arg == "--internal-system-info-volume")
    {
        std::process::exit(process_manager::volume_helper(&args));
    }
    if args == ["--internal-snip-clipboard-owner"] {
        if snipping::clipboard_process::helper_main().is_err() {
            std::process::exit(1);
        }
        return;
    }
    if args
        .iter()
        .any(|arg| arg == "--internal-snip-clipboard-owner")
    {
        std::process::exit(2);
    }
    if args == ["--internal-snip-composition-flush"] {
        std::process::exit(if snipping::composition::helper() {
            0
        } else {
            1
        });
    }
    if args
        .iter()
        .any(|arg| arg == "--internal-snip-composition-flush")
    {
        std::process::exit(2);
    }
    match launchers::handle_launch_pinned_taskbar_helper_args() {
        Ok(true) => return,
        Ok(false) => {}
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    }
    match task_windows::handle_taskbar_flash_fixture_args() {
        Ok(true) => return,
        Ok(false) => {}
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    }

    // Out-of-process crash watchdog: exact arguments only, never falls through
    // into shell startup, and runs before the panic hook so its own failure can
    // never touch the taskbar.
    if shell_lifecycle::watchdog::is_watchdog_invocation(&args) {
        std::process::exit(shell_lifecycle::watchdog::run(&args));
    }
    // The installer's "ask the running shell to exit" helper (NSIS hooks). A process mode of its own: no instance
    // mutex, no logging, no watchdog, no windows. A malformed invocation exits 2 and never falls into shell startup.
    if installer_exit::is_invocation(&args) {
        std::process::exit(shell_lifecycle::installer_helper::run(&args));
    }
    // Single instance, before any shell mutation: a second launch forwards its
    // argv to the running shell and exits; it never creates AppBars, hides the
    // taskbar or installs hooks. The isolated text probe is a test harness.
    if std::env::var_os("P02_NATIVE_PROBE_ROOT").is_none() {
        match shell_lifecycle::single_instance::enter(&args) {
            shell_lifecycle::single_instance::Entry::Primary => {}
            shell_lifecycle::single_instance::Entry::Exit(code) => std::process::exit(code),
        }
    }
    // File logging, only after every helper-subprocess dispatch above so helpers
    // never create log files. Failure never prevents startup.
    observability::init();
    if std::env::var_os("P02_NATIVE_PROBE_ROOT").is_none() {
        if let Err(error) = shell_lifecycle::watchdog::spawn_for_current_process() {
            tracing::warn!(
                "shell watchdog not started: {}",
                observability::one_line(&error)
            );
        }
    }

    // Crash safety, installed only after every helper-subprocess dispatch above so a
    // helper's panic never touches the taskbar. If any thread panics while
    // JasonShell owns a hidden Explorer taskbar, only its visibility is restored
    // (lock-free: marker file + ShowWindow). The work area is NOT restored here;
    // AppBar registrations are released by the OS at process exit.
    // The panic is logged only after the taskbar is restored.
    let default_panic_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        explorer::emergency_restore_taskbar();
        observability::log_panic(info);
        default_panic_hook(info);
    }));
    let isolated_text_probe = cfg!(all(debug_assertions, feature = "text-document-feasibility"))
        && std::env::var_os("P02_NATIVE_PROBE_ROOT").is_some();
    // Every show command is counted in IPC order before its async body is spawned (lazy_windows::ordered).
    let base_handler = observability::instrument_handler(ipc::bindings::builder().invoke_handler());
    // `font` scheme: locally installed custom fonts (`custom_fonts::install_custom_font` is generated into the
    // invoke handler from ipc/commands.json).
    let builder = custom_fonts::register(icon_store::protocol::register(tauri::Builder::default()))
        // No raw DeviceEvent consumers: unregister Tao raw input so the global
        // Escape hook also receives keys while our own WebView has focus.
        .device_event_filter(tauri::DeviceEventFilter::Always)
        .plugin(tauri_plugin_dialog::init())
        // Web view process-failure recovery: no command, no capability. Must exist before setup builds windows.
        .plugin(webview_recovery::plugin())
        .manage(shell_runtime_state())
        .manage(graceful_exit::ExitCoordinator::default())
        .manage(settings::SettingsStore::default())
        .manage(quick_command_notification::Runtime::default())
        .manage(task_preview_state())
        .manage(search_panel_state())
        .manage(stack_popup_state())
        .manage(stack_transfer_state())
        .manage(stack_terminal_state())
        .manage(std::sync::Arc::new(
            stack_popup::folder_watch::FolderWatchRuntime::default(),
        ))
        .manage(diagnostics::diagnostics_state())
        .manage(speech_runtime::SpeechRuntimeState::default())
        .manage(process_manager::SystemInfoRuntime::default())
        .manage(ipc::relay::RelayState::default())
        .invoke_handler(lazy_windows::ordered(base_handler))
        .on_menu_event(|app_handle, event| {
            taskbar_menu::handle_taskbar_menu_event(app_handle, event);
        })
        .on_window_event(|window, event| {
            if matches!(event, WindowEvent::Destroyed) {
                // Eager windows subscribe as instance 0; a lazy window drops its own instance from
                // its creation hook, so a late destroy of an old window never ends a new one's feed.
                state_feed::drop_window(window.app_handle(), window.label(), 0);
                // A closing that was waiting for this window ends; its panel-facing cleanup still runs.
                surface_hide::window_destroyed(window.app_handle(), window.label());
            }
            if window.label() == shell_windows::SETTINGS_PANEL_LABEL {
                if let WindowEvent::CloseRequested { api, .. } = event {
                    api.prevent_close();
                    let _ = settings_panel::hide_settings_panel(window.app_handle().clone());
                    return;
                }
            }
            // System Info scheduling is driven by these events, not a timer poll.
            if window.label() == shell_windows::PROCESS_MANAGER_LABEL {
                match event {
                    WindowEvent::Focused(focused) => {
                        process_manager::note_focus(window.app_handle(), *focused)
                    }
                    WindowEvent::Destroyed => {
                        process_manager::note_focus(window.app_handle(), false)
                    }
                    _ => {}
                }
            }
            // Retire delayed dismissals on every focus transition, including refocus.
            static SETTINGS_BLUR_REVISION: std::sync::atomic::AtomicU64 =
                std::sync::atomic::AtomicU64::new(0);
            static PROCESS_MANAGER_BLUR_REVISION: std::sync::atomic::AtomicU64 =
                std::sync::atomic::AtomicU64::new(0);
            let panel_blur_revision = match window.label() {
                shell_windows::SETTINGS_PANEL_LABEL => Some(&SETTINGS_BLUR_REVISION),
                shell_windows::PROCESS_MANAGER_LABEL => Some(&PROCESS_MANAGER_BLUR_REVISION),
                _ => None,
            };
            let blur_revision = panel_blur_revision.map(|revision| {
                if matches!(event, WindowEvent::Focused(_) | WindowEvent::Destroyed) {
                    revision.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1
                } else {
                    revision.load(std::sync::atomic::Ordering::SeqCst)
                }
            });
            if matches!(event, WindowEvent::Focused(false)) {
                let held = window
                    .app_handle()
                    .try_state::<std::sync::Arc<snipping::runtime::SnipRuntime>>()
                    .is_some_and(|runtime| {
                        window
                            .hwnd()
                            .ok()
                            .is_some_and(|hwnd| runtime.holds_focus_loss(hwnd.0 as isize))
                    });
                if held {
                    // System Info focus admission remains strict even while the
                    // enclosing panel and its renderer state stay visible.
                    if window.label() == shell_windows::PROCESS_MANAGER_LABEL {
                        let _ = process_manager::suspend_system_info(window.app_handle());
                    }
                    return;
                }
            }
            if window.label() == shell_windows::STACK_POPUP_LABEL
                && matches!(event, WindowEvent::Destroyed)
            {
                stack_popup::folder_watch::retire(window.app_handle());
                #[cfg(windows)]
                stack_popup::retire_move_undo(window.app_handle());
                return;
            }
            if window.label() == shell_windows::STACK_POPUP_LABEL
                && matches!(event, WindowEvent::Focused(true))
            {
                stack_popup::restore_stack_popup_topmost(window.app_handle());
                return;
            }

            if window.label() == shell_windows::STACK_POPUP_LABEL
                && matches!(event, WindowEvent::Focused(false))
            {
                if stack_popup::suppress_stack_popup_focus_loss(window.app_handle()) {
                    return;
                }
                if window
                    .app_handle()
                    .get_webview_window(shell_windows::TOP_BAR_LABEL)
                    .and_then(|top_bar| top_bar.is_focused().ok())
                    .unwrap_or(false)
                {
                    return;
                }
                let _ = stack_popup::hide_stack_popup(window.app_handle().clone());
                return;
            }

            if window.label() == shell_windows::SEARCH_PANEL_LABEL
                && matches!(event, WindowEvent::Focused(true))
            {
                let _ = window.app_handle().emit_to(
                    shell_windows::TOP_BAR_LABEL,
                    search_panel::SEARCH_PANEL_INTERACTION_EVENT,
                    (),
                );
                return;
            }

            if window.label() == shell_windows::SEARCH_PANEL_LABEL
                && matches!(event, WindowEvent::Focused(false))
            {
                let _ = search_panel::hide_search_panel_for(
                    window.app_handle(),
                    surface_hide::Reason::FocusLoss,
                );
                return;
            }

            if window.label() == shell_windows::PROCESS_MANAGER_LABEL
                && matches!(event, WindowEvent::Destroyed)
            {
                let _ = process_manager::retire_system_info(window.app_handle());
                let _ = window.hide();
                return;
            }

            if let (Some(revision), Some(expected)) = (panel_blur_revision, blur_revision) {
                if matches!(event, WindowEvent::Focused(false)) {
                    if window.label() == shell_windows::PROCESS_MANAGER_LABEL {
                        // Retire work now, not the renderer's still-visible tab context.
                        let _ = process_manager::suspend_system_info(window.app_handle());
                    }
                    let panel = window.clone();
                    tauri::async_runtime::spawn(async move {
                        tokio::time::sleep(Duration::from_millis(150)).await;
                        let dispatcher = panel.clone();
                        // Guards and effect must share the UI delivery turn: checking
                        // on this worker and then queueing hide races a later refocus.
                        let _ = dispatcher.run_on_main_thread(move || {
                            if revision.load(std::sync::atomic::Ordering::SeqCst) != expected
                                || !panel.is_visible().unwrap_or(false)
                                || panel.is_focused().unwrap_or(false)
                            {
                                return;
                            }
                            // Already dismissed (still on screen for its exit): nothing more to do.
                            if lazy_windows::is_dismissed(panel.app_handle(), panel.label()) {
                                return;
                            }
                            if panel
                                .app_handle()
                                .try_state::<std::sync::Arc<snipping::runtime::SnipRuntime>>()
                                .is_some_and(|runtime| {
                                    panel.hwnd().ok().is_some_and(|hwnd| {
                                        runtime.holds_focus_loss(hwnd.0 as isize)
                                    })
                                })
                            {
                                return;
                            }
                            // The request and its guards share this UI turn; the dismissal takes effect
                            // at once (the manager's context retires with it) and the native hide
                            // follows the exit motion.
                            let retire_on_dismissal =
                                panel.label() == shell_windows::PROCESS_MANAGER_LABEL;
                            let _ = surface_hide::request_hide(
                                panel.app_handle(),
                                panel.label(),
                                surface_hide::Reason::FocusLoss,
                                move |app| {
                                    if retire_on_dismissal {
                                        let _ = process_manager::retire_system_info(app);
                                    }
                                },
                                move |app| {
                                    // Idempotent: the rows release once the window is really gone.
                                    if retire_on_dismissal {
                                        let _ = process_manager::retire_system_info(app);
                                    }
                                },
                            );
                        });
                    });
                    return;
                }
            }

            if window.label() == shell_windows::QUICK_LAUNCH_PANEL_LABEL
                && matches!(event, WindowEvent::Focused(false))
            {
                let _ = quick_launch_panel::hide_quick_launch_panel_on_focus_loss(
                    window.clone(),
                    window.app_handle().clone(),
                );
                return;
            }

            if window.label() == shell_windows::TASK_GALLERY_LABEL
                && matches!(event, WindowEvent::Focused(false))
            {
                let _ = task_gallery::hide_task_gallery_on_focus_loss(
                    window.clone(),
                    window.app_handle().clone(),
                );
                return;
            }

            if window.label() == shell_windows::AUDIO_PANEL_LABEL
                && matches!(event, WindowEvent::Focused(false))
            {
                let _ = audio_panel::hide_audio_panel_for(
                    window.app_handle(),
                    surface_hide::Reason::FocusLoss,
                );
                return;
            }

            if window.label() == shell_windows::CALENDAR_PANEL_LABEL
                && matches!(event, WindowEvent::Focused(false))
            {
                let _ = calendar_panel::hide_calendar_panel_for(
                    window.app_handle(),
                    surface_hide::Reason::FocusLoss,
                );
                return;
            }

            if window.label() == shell_windows::NOTIFICATION_CENTER_LABEL
                && matches!(event, WindowEvent::Focused(false))
            {
                let _ = notification_center::hide_notification_center_for(
                    window.app_handle(),
                    surface_hide::Reason::FocusLoss,
                );
                return;
            }

            if window.label() == shell_windows::ISLAND_PANEL_LABEL
                && matches!(event, WindowEvent::Focused(false))
            {
                let _ = island_panel::hide_island_panel_for(
                    window.app_handle(),
                    surface_hide::Reason::FocusLoss,
                );
                return;
            }

            if window.label() == shell_windows::SPEECH_HISTORY_PANEL_LABEL
                && matches!(event, WindowEvent::Focused(false))
            {
                let _ = speech_history_panel::hide_speech_history_panel_for(
                    window.app_handle(),
                    surface_hide::Reason::FocusLoss,
                );
                return;
            }

            if window.label() == shell_windows::TRAY_PANEL_LABEL
                && matches!(event, WindowEvent::Focused(false))
            {
                if tray_panel::take_tray_panel_focus_loss_suppression() {
                    // Keep the tray visible under Explorer-owned native icon menus. The user can
                    // dismiss it through the top-bar tray toggle or another mutually exclusive popup.
                    return;
                }
                let _ = tray_panel::hide_tray_panel_for(
                    window.app_handle(),
                    surface_hide::Reason::FocusLoss,
                );
                return;
            }

            if window.label() == shell_windows::TERMINAL_PANEL_LABEL {
                if let WindowEvent::CloseRequested { api, .. } = event {
                    api.prevent_close();
                    let _ = terminal_panel::hide_terminal_panel(window.app_handle().clone());
                    return;
                }
            }

            if matches!(event, WindowEvent::Destroyed)
                && matches!(
                    window.label(),
                    shell_windows::COMMAND_PANEL_LABEL
                        | shell_windows::QUICK_COMMAND_NOTIFICATION_LABEL
                )
            {
                quick_command_notification::retire_window(window.app_handle(), window.label());
            }

            if window.label() == shell_windows::COMMAND_PANEL_LABEL
                && matches!(event, WindowEvent::Focused(false))
            {
                if command_panel::command_panel_focus_loss_held() {
                    return;
                }
                let focus_loss_nonce = command_panel::invalidate_command_panel_focus_loss_nonce();
                let app_handle = window.app_handle().clone();
                tauri::async_runtime::spawn(async move {
                    tokio::time::sleep(Duration::from_millis(150)).await;
                    let _ = app_handle.clone().run_on_main_thread(move || {
                        if !command_panel::command_panel_focus_loss_nonce_is_current(
                            focus_loss_nonce,
                        ) || command_panel::command_panel_focus_loss_held()
                        {
                            return;
                        }
                        let Some(panel) =
                            app_handle.get_webview_window(shell_windows::COMMAND_PANEL_LABEL)
                        else {
                            return;
                        };
                        if !panel.is_visible().unwrap_or(false)
                            || panel.is_focused().unwrap_or(false)
                            || panel.is_maximized().unwrap_or(false)
                            || panel.is_minimized().unwrap_or(false)
                            || app_handle
                                .try_state::<std::sync::Arc<snipping::runtime::SnipRuntime>>()
                                .is_some_and(|runtime| {
                                    panel.hwnd().ok().is_some_and(|hwnd| {
                                        runtime.holds_focus_loss(hwnd.0 as isize)
                                    })
                                })
                        {
                            return;
                        }
                        // Already dismissed (still on screen for its exit): nothing more to do.
                        if lazy_windows::is_dismissed(&app_handle, shell_windows::COMMAND_PANEL_LABEL)
                        {
                            return;
                        }
                        // Size flush, notification target and the closed event all follow the native
                        // hide, which a focus-loss dismissal defers for its exit motion.
                        let _ = command_panel::hide_command_panel_for(
                            &app_handle,
                            surface_hide::Reason::FocusLoss,
                        );
                    });
                });
                return;
            }

            if window.label() == shell_windows::COMMAND_PANEL_LABEL {
                match event {
                    WindowEvent::Resized(size) => command_panel::record_command_panel_resize(
                        size.width,
                        size.height,
                        window.scale_factor().unwrap_or(1.0),
                    ),
                    WindowEvent::CloseRequested { .. } | WindowEvent::Destroyed => {
                        command_panel::request_command_panel_size_flush();
                    }
                    _ => {}
                }
            }

            if matches!(
                window.label(),
                shell_windows::TOP_BAR_LABEL | shell_windows::BOTTOM_BAR_LABEL
            ) || secondary_bars::is_secondary_bar_label(window.label())
            {
                if let WindowEvent::CloseRequested { api, .. } = event {
                    api.prevent_close();
                }
            }
        })
        .setup(move |app| {
            // Clipboard history is off unless the saved setting says otherwise.
            let clipboard_app = app.handle().clone();
            tauri::async_runtime::spawn_blocking(move || {
                if let Ok(settings) = settings::load_shell_settings_for_app(&clipboard_app) {
                    clipboard_history::request_setting(
                        &clipboard_app,
                        settings.search.clipboard_history,
                    );
                }
            });
            // Fonts saved before they were stored locally: restore them in the background.
            custom_fonts::spawn_startup_install(app.handle());
            #[cfg(all(
                target_os = "windows",
                debug_assertions,
                any(test, feature = "text-document-feasibility")
            ))]
            if isolated_text_probe {
                use tauri::{WebviewUrl, WebviewWindowBuilder};

                WebviewWindowBuilder::new(
                    app,
                    shell_windows::STACK_POPUP_LABEL,
                    WebviewUrl::App("index.html".into()),
                )
                .skip_taskbar(true)
                .visible(false)
                .build()?;
                WebviewWindowBuilder::new(
                    app,
                    shell_windows::TOP_BAR_LABEL,
                    WebviewUrl::App("index.html".into()),
                )
                .skip_taskbar(true)
                .visible(false)
                .build()?;
                stack_popup::text_document::feasibility::install_native_probe(app.handle());
                return Ok(());
            }
            updater::install(app.handle());
            // Before any window can subscribe: the state feed hub and its (initially idle) workers.
            state_feed::install(app);
            speech_runtime::bind_feed(app.handle());
            // Before any window exists: twelve surfaces are created on first use from here.
            lazy_windows::install(app.handle(), lazy_windows::Hooks::shell())?;
            let theme_app = app.handle().clone();
            app.manage(lazy_windows::Background(Box::new(move || {
                ui_state::initial_surface_color(&theme_app)
                    .map(|[red, green, blue]| tauri::window::Color(red, green, blue, 255))
            })));
            // Closing motion and panel backdrops: both are decided per window, before the first panel is
            // built (the search panel is eager and keeps its startup build for the whole run).
            surface_hide::install(app.handle(), surface_hide::Config::PRODUCT);
            // A capture freezes the screen: no panel may be mid-closing when it does.
            snipping::runtime::set_prepare_hook(|app| {
                surface_hide::settle(app, surface_hide::Reason::SnippingCapture);
            });
            backdrop::install(app.handle(), backdrop::shell_source(app.handle().clone()))?;
            let search_effect =
                backdrop::decision_for(app.handle(), shell_windows::SEARCH_PANEL_LABEL);
            app.manage(shell_windows::SearchPanelBackdrop(backdrop::panel_build(
                search_effect,
            )));
            let windows = shell_windows::create_shell_windows(app)?;
            if let Some(search) = app.get_webview_window(shell_windows::SEARCH_PANEL_LABEL) {
                backdrop::window_created(&search, search_effect);
            }
            quick_command_notification::install(app.handle());
            let snip_runtime =
                snipping::runtime::SnipRuntime::install(app.handle().clone(), windows.top.clone())
                    .map_err(|_| "snipping native initialization failed")?;
            let admission_app = app.handle().clone();
            snip_runtime.install_exit_admission(std::sync::Arc::new(move || {
                graceful_exit::admit_mutation(&admission_app)
                    .map(|admission| Box::new(admission) as Box<dyn Send>)
            }))?;
            app.manage(snip_runtime);
            let (shell_settings, missing_snipping) =
                settings::load_hotkey_startup_settings(app.handle())?;
            search::providers::apps::initialize_app_index_cache(app.handle());
            search::providers::local::prewarm_local_folder_cache();
            search::providers::apps::warm_app_index_async();
            search::providers::everything::prewarm_everything_runtime();
            windows_key_hook::install_loaded_windows_key_hook(
                app.handle().clone(),
                shell_settings.hotkeys,
                missing_snipping,
                shell_settings.custom_hotkeys,
            )
            .map_err(|error| format!("search hotkey hook is required: {error}"))?;

            #[cfg(target_os = "windows")]
            {
                // The opt-in secondary-monitor strips start empty; the lifecycle worker creates them only
                // after the primary activation commits (and only while `ui.secondaryMonitorBars` is on).
                secondary_bars::install(app.handle());
                appbar::activate_shell_surfaces(app, &windows)?;
                // Explorer restart / display / session / power lifecycle and
                // argv forwarding from second launches. Neither is fatal.
                if let Err(error) =
                    shell_lifecycle::install(app.handle(), &windows.top, &windows.bottom)
                {
                    eprintln!("shell lifecycle not installed: {error}");
                }
                shell_lifecycle::start_forwarding(app.handle().clone());
                notification_center::install(app.handle());
                task_windows::start_notification_tracking();
                task_windows::start_taskbar_snapshot_pipeline(app.handle());
                if let Err(error) = task_windows::start_taskbar_hooks(app.handle().clone()) {
                    tracing::error!(error = %crate::observability::one_line(&error), "native hook start failed");
                }
                observability::start_stall_monitor(app.handle());
            }

            #[cfg(not(target_os = "windows"))]
            {
                windows.top.show()?;
                windows.bottom.show()?;
            }

            // Last: every state the lazy create path needs (snip runtime, quick-command notification) is managed by now.
            lazy_windows::schedule_prewarm(app.handle());
            Ok(())
        });

    let app = builder
        .build(tauri::generate_context!())
        .expect("failed to build JasonShell prototype");

    app.run(move |_, event| {
        if matches!(event, RunEvent::Exit) {
            island_glance::shutdown();
            // Normal runtime teardown also flushes buffered log lines (bounded).
            observability::flush_for_exit(observability::EXIT_FLUSH_BUDGET);
        }
        if let RunEvent::ExitRequested { api, code, .. } = event {
            if isolated_text_probe && code == Some(0) {
                return;
            }
            // Incidental close requests never authorize native exit.
            api.prevent_exit();
        }
    });
}

#[cfg(target_os = "windows")]
fn shell_runtime_state() -> Mutex<ShellRuntimeState> {
    Mutex::new(ShellRuntimeState::default())
}

#[cfg(not(target_os = "windows"))]
fn shell_runtime_state() -> Mutex<()> {
    Mutex::new(())
}

fn task_preview_state() -> Mutex<task_preview::TaskPreviewRuntimeState> {
    Mutex::new(task_preview::TaskPreviewRuntimeState::default())
}

fn search_panel_state() -> Mutex<search_panel::SearchPanelRuntimeState> {
    Mutex::new(search_panel::SearchPanelRuntimeState::default())
}

fn stack_popup_state() -> Mutex<stack_popup::StackPopupWindowState> {
    Mutex::new(stack_popup::StackPopupWindowState::default())
}

fn stack_transfer_state() -> Mutex<stack_popup::StackTransferState> {
    Mutex::new(stack_popup::StackTransferState::default())
}

fn stack_terminal_state() -> Mutex<stack_popup::StackTerminalState> {
    Mutex::new(stack_popup::StackTerminalState::default())
}

#[cfg(target_os = "windows")]
#[tauri::command]
#[specta::specta]
fn report_shell_surface_runtime_metrics(
    app_handle: tauri::AppHandle,
    metrics: appbar::FrontendSurfaceMetrics,
) -> Result<appbar::ShellSurfaceRuntimeMetrics, IpcError> {
    (appbar::capture_shell_surface_runtime_metrics(&app_handle, metrics)
        .map_err(|error| error.to_string()))
    .map_err(IpcError::from)
}

#[cfg(not(target_os = "windows"))]
#[tauri::command]
#[specta::specta]
fn report_shell_surface_runtime_metrics(
    _app_handle: tauri::AppHandle,
    _metrics: (),
) -> Result<(), IpcError> {
    Err("Shell surface runtime metrics are only available on Windows".to_string())
}
