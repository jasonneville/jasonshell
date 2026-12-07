use crate::layout::build_shell_preview_rects;
#[cfg(windows)]
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::error::Error;
use tauri::{
    App, AppHandle, Manager, PhysicalPosition, Runtime, Theme, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder, Wry,
};
#[cfg(windows)]
use windows::Win32::Foundation::{GetLastError, SetLastError, ERROR_SUCCESS, HWND, WIN32_ERROR};
#[cfg(windows)]
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowLongPtrW, SetWindowLongPtrW, SetWindowPos, GWL_EXSTYLE, SWP_FRAMECHANGED,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, WINDOW_EX_STYLE, WS_EX_APPWINDOW,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
};

pub const TOP_BAR_LABEL: &str = "top-bar";
pub const BOTTOM_BAR_LABEL: &str = "bottom-bar";
pub const TASK_PREVIEW_LABEL: &str = "task-preview";
pub const SEARCH_PANEL_LABEL: &str = "search-panel";
pub const STACK_POPUP_LABEL: &str = "stack-popup";
pub const PROCESS_MANAGER_LABEL: &str = "process-manager";
pub const QUICK_LAUNCH_PANEL_LABEL: &str = "quick-launch-panel";
pub const TASK_GALLERY_LABEL: &str = "task-gallery";
pub const SETTINGS_PANEL_LABEL: &str = "settings-panel";
pub const TRAY_PANEL_LABEL: &str = "tray-panel";
pub const TERMINAL_PANEL_LABEL: &str = "terminal-panel";
pub const COMMAND_PANEL_LABEL: &str = "command-panel";
#[cfg(any(windows, test))]
pub const QUICK_COMMAND_NOTIFICATION_LABEL: &str =
    crate::contracts::surfaces::QUICK_COMMAND_NOTIFICATION;
pub const AUDIO_PANEL_LABEL: &str = "audio-panel";
pub const SPEECH_HISTORY_PANEL_LABEL: &str = "speech-history-panel";
pub const CALENDAR_PANEL_LABEL: &str = "calendar-panel";
pub const NOTIFICATION_CENTER_LABEL: &str = "notification-center";
pub const ISLAND_PANEL_LABEL: &str = "island-panel";
pub const SPEECH_INDICATOR_LABEL: &str = "speech-indicator";
pub const NETWORK_CARD_LABEL: &str = "network-card";
pub const CONTEXT_MENU_OVERLAY_LABEL: &str = "context-menu-overlay";
#[cfg(test)]
pub const ALL_LABELS: &[&str] = &[
    TOP_BAR_LABEL,
    BOTTOM_BAR_LABEL,
    TASK_PREVIEW_LABEL,
    SEARCH_PANEL_LABEL,
    STACK_POPUP_LABEL,
    PROCESS_MANAGER_LABEL,
    QUICK_LAUNCH_PANEL_LABEL,
    TASK_GALLERY_LABEL,
    SETTINGS_PANEL_LABEL,
    TRAY_PANEL_LABEL,
    TERMINAL_PANEL_LABEL,
    COMMAND_PANEL_LABEL,
    QUICK_COMMAND_NOTIFICATION_LABEL,
    AUDIO_PANEL_LABEL,
    SPEECH_HISTORY_PANEL_LABEL,
    CALENDAR_PANEL_LABEL,
    NOTIFICATION_CENTER_LABEL,
    ISLAND_PANEL_LABEL,
    CONTEXT_MENU_OVERLAY_LABEL,
    SPEECH_INDICATOR_LABEL,
    NETWORK_CARD_LABEL,
];
pub const TOP_BAR_HEIGHT_LOGICAL: f64 = 23.4;
pub const BOTTOM_BAR_HEIGHT_LOGICAL: f64 = 32.4;
pub const MIN_TOP_BAR_HEIGHT_LOGICAL: f64 = 18.0;
pub const MIN_BOTTOM_BAR_HEIGHT_LOGICAL: f64 = 24.0;
pub const TASK_PREVIEW_WIDTH_LOGICAL: f64 = 332.0;
pub const TASK_PREVIEW_HEIGHT_LOGICAL: f64 = 228.0;
pub const SEARCH_PANEL_WIDTH_LOGICAL: f64 = 420.0;
pub const SEARCH_PANEL_HEIGHT_LOGICAL: f64 = 320.0;
pub const STACK_POPUP_WIDTH_LOGICAL: f64 = 980.0;
pub const STACK_POPUP_HEIGHT_LOGICAL: f64 = 430.0;
pub const PROCESS_MANAGER_WIDTH_LOGICAL: f64 = 720.0;
pub const PROCESS_MANAGER_HEIGHT_LOGICAL: f64 = 520.0;
pub const QUICK_LAUNCH_PANEL_WIDTH_LOGICAL: f64 = 360.0;
pub const QUICK_LAUNCH_PANEL_HEIGHT_LOGICAL: f64 = 360.0;
pub const TASK_GALLERY_WIDTH_LOGICAL: f64 = 160.0;
pub const TASK_GALLERY_HEIGHT_LOGICAL: f64 = BOTTOM_BAR_HEIGHT_LOGICAL;
pub const SETTINGS_PANEL_WIDTH_LOGICAL: f64 = 960.0;
pub const SETTINGS_PANEL_HEIGHT_LOGICAL: f64 = 640.0;
pub const TRAY_PANEL_WIDTH_LOGICAL: f64 = 252.0;
pub const TRAY_PANEL_HEIGHT_LOGICAL: f64 = 220.0;
pub const TERMINAL_PANEL_WIDTH_LOGICAL: f64 = 860.0;
pub const TERMINAL_PANEL_HEIGHT_LOGICAL: f64 = 520.0;
pub const COMMAND_PANEL_WIDTH_LOGICAL: f64 = 460.0;
pub const COMMAND_PANEL_HEIGHT_LOGICAL: f64 = 420.0;
#[cfg(windows)]
pub(crate) const QUICK_COMMAND_NOTIFICATION_WIDTH: f64 = 327.0;
#[cfg(windows)]
pub(crate) const QUICK_COMMAND_NOTIFICATION_HEIGHT: f64 = 57.0;
/// Transparent top/left space for the renderer's corner badge.
#[cfg(windows)]
pub(crate) const QUICK_COMMAND_NOTIFICATION_INSET: f64 = 7.0;
pub const AUDIO_PANEL_WIDTH_LOGICAL: f64 = 320.0;
pub const AUDIO_PANEL_HEIGHT_LOGICAL: f64 = 430.0;
pub const SPEECH_HISTORY_PANEL_WIDTH_LOGICAL: f64 = 360.0;
pub const SPEECH_HISTORY_PANEL_HEIGHT_LOGICAL: f64 = 430.0;
pub const CALENDAR_PANEL_WIDTH_LOGICAL: f64 = 360.0;
pub const CALENDAR_PANEL_HEIGHT_LOGICAL: f64 = 430.0;
pub const NOTIFICATION_CENTER_WIDTH_LOGICAL: f64 = 380.0;
pub const NOTIFICATION_CENTER_HEIGHT_LOGICAL: f64 = 520.0;
pub const ISLAND_PANEL_WIDTH_LOGICAL: f64 = 380.0;
pub const ISLAND_PANEL_HEIGHT_LOGICAL: f64 = 260.0;
/// 300 px card plus its transparent side margins (shadow inset); the window is hoverable and non-activating.
pub const NETWORK_CARD_WIDTH_LOGICAL: f64 = 316.0;
pub const NETWORK_CARD_HEIGHT_LOGICAL: f64 = 360.0;
pub const CONTEXT_MENU_OVERLAY_WIDTH_LOGICAL: f64 = 360.0;
pub const CONTEXT_MENU_OVERLAY_HEIGHT_LOGICAL: f64 = 360.0;
pub const SPEECH_INDICATOR_WIDTH_LOGICAL: f64 = 280.0;
pub const SPEECH_INDICATOR_HEIGHT_LOGICAL: f64 = 44.0;
const DISABLE_NATIVE_CONTEXT_MENU_SCRIPT: &str =
    "window.addEventListener('contextmenu', (event) => event.preventDefault());";

pub type AppResult<T> = Result<T, Box<dyn Error>>;

pub struct CreatedShellWindows<R: Runtime = Wry> {
    pub top: WebviewWindow<R>,
    pub bottom: WebviewWindow<R>,
}

/// Creates the eager windows: both bars, plus the search panel (hotkey latency), the
/// context-menu overlay and the speech indicator. Every other surface is lazy and
/// created on first use by `lazy_windows` from [`LAZY_SPECS`].
pub fn create_shell_windows<R: Runtime>(app: &mut App<R>) -> AppResult<CreatedShellWindows<R>> {
    let primary_monitor = app
        .primary_monitor()?
        .ok_or_else(|| "Primary monitor is unavailable".to_string())?;

    let scale_factor = primary_monitor.scale_factor();
    let logical_width = f64::from(primary_monitor.size().width) / scale_factor;
    let preview_rects = build_shell_preview_rects(
        primary_monitor.position().x,
        primary_monitor.position().y,
        primary_monitor.size().width as i32,
        primary_monitor.size().height as i32,
        to_physical_height(TOP_BAR_HEIGHT_LOGICAL, scale_factor),
        to_physical_height(BOTTOM_BAR_HEIGHT_LOGICAL, scale_factor),
    );

    let top = build_shell_window(
        app,
        TOP_BAR_LABEL,
        "JasonShell Top Bar",
        logical_width,
        f64::from(preview_rects.top.height()) / scale_factor,
        None,
    )?;

    let bottom = build_shell_window(
        app,
        BOTTOM_BAR_LABEL,
        "JasonShell Bottom Bar",
        logical_width,
        f64::from(preview_rects.bottom.height()) / scale_factor,
        None,
    )?;

    let _search = build_search_panel_window(app)?;
    let _context_menu_overlay = build_context_menu_overlay_window(app)?;
    let _speech_indicator = build_speech_indicator_window(app)?;

    Ok(CreatedShellWindows { top, bottom })
}

fn build_speech_indicator_window<R: Runtime>(app: &mut App<R>) -> AppResult<WebviewWindow<R>> {
    let primary_monitor = app
        .primary_monitor()?
        .ok_or_else(|| "Primary monitor is unavailable".to_string())?;
    let scale_factor = primary_monitor.scale_factor();
    let logical_width = f64::from(primary_monitor.size().width) / scale_factor;
    let logical_x = f64::from(primary_monitor.position().x) / scale_factor + logical_width / 2.0
        - SPEECH_INDICATOR_WIDTH_LOGICAL / 2.0;
    let logical_y =
        (f64::from(primary_monitor.position().y + primary_monitor.size().height as i32)
            / scale_factor)
            - BOTTOM_BAR_HEIGHT_LOGICAL
            - SPEECH_INDICATOR_HEIGHT_LOGICAL;
    let window = WebviewWindowBuilder::new(
        app,
        SPEECH_INDICATOR_LABEL,
        WebviewUrl::App("index.html".into()),
    )
    .always_on_top(true)
    .decorations(false)
    .focused(false)
    .inner_size(
        SPEECH_INDICATOR_WIDTH_LOGICAL,
        SPEECH_INDICATOR_HEIGHT_LOGICAL,
    )
    .maximizable(false)
    .minimizable(false)
    .resizable(false)
    .shadow(false)
    .skip_taskbar(true)
    .transparent(true)
    .visible(false)
    .position(logical_x, logical_y)
    .title("JasonShell Speech Indicator")
    .build()?;
    window.set_ignore_cursor_events(true)?;
    apply_nonactivating_indicator_style(&window)?;
    Ok(window)
}

/// Keeps the noninteractive speech meter directly above the current bottom AppBar.
pub(crate) fn reposition_speech_indicator(app: &AppHandle, bottom_top: i32) -> AppResult<()> {
    let Some(indicator) = app.get_webview_window(SPEECH_INDICATOR_LABEL) else {
        return Ok(());
    };
    let monitor = app
        .primary_monitor()?
        .ok_or_else(|| "Primary monitor is unavailable".to_string())?;
    let scale = monitor.scale_factor();
    let width = (SPEECH_INDICATOR_WIDTH_LOGICAL * scale).round() as i32;
    let height = (SPEECH_INDICATOR_HEIGHT_LOGICAL * scale).round() as i32;
    let x = monitor.position().x + (monitor.size().width as i32 - width) / 2;
    indicator.set_position(PhysicalPosition::new(x, bottom_top - height))?;
    Ok(())
}

fn build_context_menu_overlay_window<R: Runtime>(app: &mut App<R>) -> AppResult<WebviewWindow<R>> {
    Ok(WebviewWindowBuilder::new(
        app,
        CONTEXT_MENU_OVERLAY_LABEL,
        WebviewUrl::App("index.html".into()),
    )
    .always_on_top(true)
    .devtools(false)
    .decorations(false)
    .focused(false)
    .initialization_script(DISABLE_NATIVE_CONTEXT_MENU_SCRIPT)
    .inner_size(
        CONTEXT_MENU_OVERLAY_WIDTH_LOGICAL,
        CONTEXT_MENU_OVERLAY_HEIGHT_LOGICAL,
    )
    .maximizable(false)
    .minimizable(false)
    .resizable(false)
    .shadow(false)
    .skip_taskbar(true)
    .theme(Some(Theme::Dark))
    .title("JasonShell Context Menu")
    .transparent(true)
    .visible(false)
    .build()?)
}

/// One lazy window's builder settings. Every lazy window is an always-on-top, undecorated,
/// non-activating-on-create, taskbar-less, dark-themed popup; only these fields differ.
#[derive(Clone, Copy)]
pub(crate) struct LazySpec {
    pub label: &'static str,
    title: &'static str,
    width: f64,
    height: f64,
    resizable: bool,
    shadow: bool,
    transparent: bool,
}

/// The fifteen lazy windows, with exactly the settings the first twelve had when they were built eagerly.
/// `lazy_windows::policy::LAZY_LABELS` is the same set (a unit test pins it).
pub(crate) const LAZY_SPECS: [LazySpec; 15] = [
    LazySpec {
        label: TASK_PREVIEW_LABEL,
        title: "JasonShell Task Preview",
        width: TASK_PREVIEW_WIDTH_LOGICAL,
        height: TASK_PREVIEW_HEIGHT_LOGICAL,
        resizable: false,
        shadow: false,
        transparent: true,
    },
    // CSS owns the Stack's rounded bottom corners. An opaque window paints its surface colour, and
    // the Windows native shadow paints a rectangular 1px border, as a square outside that curve.
    LazySpec {
        label: STACK_POPUP_LABEL,
        title: "JasonShell Stack",
        width: STACK_POPUP_WIDTH_LOGICAL,
        height: STACK_POPUP_HEIGHT_LOGICAL,
        resizable: false,
        shadow: false,
        transparent: true,
    },
    LazySpec {
        label: PROCESS_MANAGER_LABEL,
        title: "JasonShell Process Manager",
        width: PROCESS_MANAGER_WIDTH_LOGICAL,
        height: PROCESS_MANAGER_HEIGHT_LOGICAL,
        resizable: false,
        shadow: true,
        transparent: false,
    },
    LazySpec {
        label: QUICK_LAUNCH_PANEL_LABEL,
        title: "JasonShell Quick Launch",
        width: QUICK_LAUNCH_PANEL_WIDTH_LOGICAL,
        height: QUICK_LAUNCH_PANEL_HEIGHT_LOGICAL,
        resizable: false,
        shadow: true,
        transparent: false,
    },
    // CSS owns the gallery's rounded chrome; the Windows native shadow adds a rectangular 1px border.
    LazySpec {
        label: TASK_GALLERY_LABEL,
        title: "JasonShell Task Gallery",
        width: TASK_GALLERY_WIDTH_LOGICAL,
        height: TASK_GALLERY_HEIGHT_LOGICAL,
        resizable: false,
        shadow: false,
        transparent: true,
    },
    LazySpec {
        label: SETTINGS_PANEL_LABEL,
        title: "JasonShell Settings",
        width: SETTINGS_PANEL_WIDTH_LOGICAL,
        height: SETTINGS_PANEL_HEIGHT_LOGICAL,
        resizable: false,
        shadow: true,
        transparent: false,
    },
    LazySpec {
        label: TRAY_PANEL_LABEL,
        title: "JasonShell Tray",
        width: TRAY_PANEL_WIDTH_LOGICAL,
        height: TRAY_PANEL_HEIGHT_LOGICAL,
        resizable: false,
        shadow: true,
        transparent: false,
    },
    LazySpec {
        label: TERMINAL_PANEL_LABEL,
        title: "JasonShell Terminal",
        width: TERMINAL_PANEL_WIDTH_LOGICAL,
        height: TERMINAL_PANEL_HEIGHT_LOGICAL,
        resizable: true,
        shadow: true,
        transparent: false,
    },
    LazySpec {
        label: COMMAND_PANEL_LABEL,
        title: "JasonShell Commands",
        width: COMMAND_PANEL_WIDTH_LOGICAL,
        height: COMMAND_PANEL_HEIGHT_LOGICAL,
        resizable: true,
        shadow: true,
        transparent: false,
    },
    LazySpec {
        label: AUDIO_PANEL_LABEL,
        title: "JasonShell Sound",
        width: AUDIO_PANEL_WIDTH_LOGICAL,
        height: AUDIO_PANEL_HEIGHT_LOGICAL,
        resizable: false,
        shadow: true,
        transparent: false,
    },
    LazySpec {
        label: SPEECH_HISTORY_PANEL_LABEL,
        title: "JasonShell Speech History",
        width: SPEECH_HISTORY_PANEL_WIDTH_LOGICAL,
        height: SPEECH_HISTORY_PANEL_HEIGHT_LOGICAL,
        resizable: false,
        shadow: true,
        transparent: false,
    },
    LazySpec {
        label: CALENDAR_PANEL_LABEL,
        title: "JasonShell Calendar",
        width: CALENDAR_PANEL_WIDTH_LOGICAL,
        height: CALENDAR_PANEL_HEIGHT_LOGICAL,
        resizable: false,
        shadow: true,
        transparent: false,
    },
    LazySpec {
        label: NOTIFICATION_CENTER_LABEL,
        title: "JasonShell Notifications",
        width: NOTIFICATION_CENTER_WIDTH_LOGICAL,
        height: NOTIFICATION_CENTER_HEIGHT_LOGICAL,
        resizable: false,
        shadow: true,
        transparent: false,
    },
    LazySpec {
        label: ISLAND_PANEL_LABEL,
        title: "JasonShell Island",
        width: ISLAND_PANEL_WIDTH_LOGICAL,
        height: ISLAND_PANEL_HEIGHT_LOGICAL,
        resizable: false,
        shadow: true,
        transparent: false,
    },
    LazySpec {
        label: NETWORK_CARD_LABEL,
        title: "JasonShell Network",
        width: NETWORK_CARD_WIDTH_LOGICAL,
        height: NETWORK_CARD_HEIGHT_LOGICAL,
        resizable: false,
        shadow: false,
        transparent: true,
    },
];

/// How a panel window that may sit on a system backdrop is built (decided by the `backdrop` module,
/// which also applies the effect after the build). `OPAQUE` is exactly the build a window always had.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct PanelBackdrop {
    /// Built transparent-capable so an effect can show through.
    pub transparent: bool,
    /// Tells the renderer its window was built with a backdrop (`__JASONSHELL_BACKDROP__`).
    pub init_script: Option<String>,
}

impl PanelBackdrop {
    pub(crate) const OPAQUE: Self = Self {
        transparent: false,
        init_script: None,
    };
}

/// How the eager search panel is built, managed by the shell before its windows are created. It is
/// never rebuilt, so this startup decision is the build it keeps for the whole run. Absent (a harness)
/// means opaque.
pub(crate) struct SearchPanelBackdrop(pub PanelBackdrop);

/// What a lazy window is built with besides its spec: the initial surface color of an opaque window and
/// whether it may sit on a system backdrop. A bare `Option<Color>` is the opaque build.
pub(crate) struct LazyBuild {
    pub background: Option<tauri::window::Color>,
    pub backdrop: PanelBackdrop,
}

impl From<Option<tauri::window::Color>> for LazyBuild {
    fn from(background: Option<tauri::window::Color>) -> Self {
        Self {
            background,
            backdrop: PanelBackdrop::OPAQUE,
        }
    }
}

/// Builds one lazy window, hidden. `instance` is the registry's per-creation id, handed to the
/// renderer through an initialization script (`__JASONSHELL_SURFACE_INSTANCE__`) so its
/// `surface_ready` handshake names the exact window it belongs to. `build.background` is the initial
/// surface color of an opaque window (see `ui_state::initial_surface_color`). A window that gets a
/// backdrop is built transparent-capable (the effect is applied by `backdrop::window_created` before the
/// first show) and told so through an initialization script; every other window is built exactly as its
/// spec says.
pub(crate) fn build_lazy_window<R: Runtime, M: Manager<R>>(
    app: &M,
    label: &str,
    instance: u64,
    build: impl Into<LazyBuild>,
) -> AppResult<WebviewWindow<R>> {
    let LazyBuild {
        background,
        backdrop,
    } = build.into();
    let spec = LAZY_SPECS
        .iter()
        .find(|spec| spec.label == label)
        .ok_or_else(|| format!("{label} is not a lazy window"))?;
    let spec = &LazySpec {
        transparent: spec.transparent || backdrop.transparent,
        ..*spec
    };
    let mut builder =
        WebviewWindowBuilder::new(app, spec.label, WebviewUrl::App("index.html".into()))
            .always_on_top(true)
            .devtools(false)
            .decorations(false)
            .focused(false)
            .initialization_script(DISABLE_NATIVE_CONTEXT_MENU_SCRIPT)
            .initialization_script(format!(
                "globalThis.__JASONSHELL_SURFACE_INSTANCE__ = {instance};"
            ))
            .inner_size(spec.width, spec.height)
            .maximizable(false)
            .minimizable(false)
            .resizable(spec.resizable)
            .shadow(spec.shadow)
            .skip_taskbar(true)
            .theme(Some(Theme::Dark))
            .title(spec.title)
            .transparent(spec.transparent)
            .visible(false);
    if let Some(script) = &backdrop.init_script {
        builder = builder.initialization_script(script);
    }
    // Opaque windows only: a transparent window must stay transparent.
    let builder = match background {
        Some(color) if !spec.transparent => builder.background_color(color),
        _ => builder,
    };
    Ok(builder.build()?)
}

/// Builds one hidden bar window (the eager top/bottom bars and the opt-in secondary-monitor strips). The primary
/// bars pass no `init_script`, which is exactly the build they always had.
fn build_shell_window<R: Runtime, M: Manager<R>>(
    app: &M,
    label: &str,
    title: &str,
    logical_width: f64,
    logical_height: f64,
    init_script: Option<&str>,
) -> AppResult<WebviewWindow<R>> {
    let mut builder = WebviewWindowBuilder::new(app, label, WebviewUrl::App("index.html".into()))
        .always_on_top(true)
        .devtools(false)
        .decorations(false)
        .focused(false)
        .initialization_script(DISABLE_NATIVE_CONTEXT_MENU_SCRIPT)
        .inner_size(logical_width, logical_height)
        .maximizable(false)
        .minimizable(false)
        .resizable(false)
        .shadow(false)
        .skip_taskbar(true)
        .theme(Some(Theme::Dark))
        .title(title)
        .visible(false);
    if let Some(script) = init_script {
        builder = builder.initialization_script(script);
    }
    let window = builder.build()?;

    if let Err(error) = apply_no_alt_tab_shell_style(&window) {
        if init_script.is_some() {
            let _ = window.destroy();
        }
        return Err(error);
    }

    Ok(window)
}

/// The initialization script that tells a secondary strip which monitor it serves. The device name is
/// JSON-escaped (never formatted raw into script source).
pub(crate) fn secondary_bar_init_script(device: &str) -> AppResult<String> {
    Ok(format!(
        "window.__JASONSHELL_MONITOR_KEY__ = {};",
        serde_json::to_string(device)?
    ))
}

/// Builds one hidden secondary-monitor strip (`secondary-bar-<n>`). UI thread only. The caller places, reserves
/// and shows it; on any later failure the caller destroys it.
pub(crate) fn build_secondary_bar_window<R: Runtime, M: Manager<R>>(
    app: &M,
    label: &str,
    device: &str,
) -> AppResult<WebviewWindow<R>> {
    let script = secondary_bar_init_script(device)?;
    build_shell_window(
        app,
        label,
        "JasonShell Secondary Bar",
        320.0,
        BOTTOM_BAR_HEIGHT_LOGICAL,
        Some(&script),
    )
}

/// Whether the search panel keeps the Windows native shadow. Docked (anchored) search sits flush under
/// the top bar and CSS rounds its bottom corners: the native shadow paints a rectangular 1px DWM edge at
/// the join and a square outside those corners, so it is off. Centered search keeps it. A window built
/// for a system backdrop always keeps it, since the backdrop's frame and corners come from DWM.
pub(crate) fn search_panel_shadow(backdrop_capable: bool, docked: bool) -> bool {
    backdrop_capable || !docked
}

/// The eager search panel, built as [`SearchPanelBackdrop`] says (a later change that needs a different
/// build applies after a restart). It is always transparent so docked search's rounded corners show
/// nothing square behind them; without a backdrop the renderer's panel plate paints centered search
/// opaque. Each show sets the native shadow for its presentation ([`search_panel_shadow`]).
fn build_search_panel_window<R: Runtime>(app: &App<R>) -> AppResult<WebviewWindow<R>> {
    let backdrop = app
        .try_state::<SearchPanelBackdrop>()
        .map_or(PanelBackdrop::OPAQUE, |state| state.0.clone());
    let mut builder = WebviewWindowBuilder::new(
        app,
        SEARCH_PANEL_LABEL,
        WebviewUrl::App("index.html".into()),
    )
    .always_on_top(true)
    .devtools(false)
    .decorations(false)
    .focused(false)
    .initialization_script(DISABLE_NATIVE_CONTEXT_MENU_SCRIPT)
    .inner_size(SEARCH_PANEL_WIDTH_LOGICAL, SEARCH_PANEL_HEIGHT_LOGICAL)
    .maximizable(false)
    .minimizable(false)
    .resizable(false)
    .shadow(search_panel_shadow(backdrop.transparent, true))
    .skip_taskbar(true)
    .theme(Some(Theme::Dark))
    .title("JasonShell Search")
    .transparent(true)
    .visible(false);
    if let Some(script) = backdrop.init_script {
        builder = builder.initialization_script(script);
    }
    Ok(builder.build()?)
}

#[cfg(windows)]
pub(crate) fn build_quick_command_notification_window(app: &AppHandle) -> AppResult<WebviewWindow> {
    let window = WebviewWindowBuilder::new(
        app,
        QUICK_COMMAND_NOTIFICATION_LABEL,
        WebviewUrl::App("index.html".into()),
    )
    .title("Quick Command completion")
    .on_page_load(|window, payload| {
        if payload.event() == tauri::webview::PageLoadEvent::Started {
            crate::quick_command_notification::renderer_navigating(window.app_handle());
        }
    })
    .visible(false)
    .focused(false)
    .decorations(false)
    .always_on_top(true)
    .skip_taskbar(true)
    .shadow(false)
    .transparent(true)
    .resizable(false)
    .maximizable(false)
    .minimizable(false)
    .devtools(false)
    .initialization_script(DISABLE_NATIVE_CONTEXT_MENU_SCRIPT)
    .inner_size(
        QUICK_COMMAND_NOTIFICATION_WIDTH,
        QUICK_COMMAND_NOTIFICATION_HEIGHT,
    )
    .build()?;
    if let Err(error) = apply_nonactivating_indicator_style(&window) {
        let _ = window.destroy();
        return Err(error);
    }
    Ok(window)
}

pub fn to_physical_height(logical_height: f64, scale_factor: f64) -> i32 {
    (logical_height * scale_factor).round() as i32
}

#[cfg(windows)]
fn apply_no_alt_tab_shell_style<R: Runtime>(window: &WebviewWindow<R>) -> AppResult<()> {
    let hwnd = hwnd_from_tauri_window(window)?;
    apply_no_alt_tab_shell_style_to_hwnd(hwnd, window.label())
}

#[cfg(windows)]
pub(crate) fn apply_nonactivating_indicator_style<R: Runtime>(
    window: &WebviewWindow<R>,
) -> AppResult<()> {
    let hwnd = hwnd_from_tauri_window(window)?;
    // SAFETY: HWND is owned by the supplied window.
    let current_style = unsafe {
        SetLastError(WIN32_ERROR(0));
        let value = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        if value == 0 && GetLastError() != ERROR_SUCCESS {
            return Err("failed to read nonactivating window style".into());
        }
        value
    };
    let desired_style =
        (current_style | WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) & !WS_EX_APPWINDOW.0;
    unsafe {
        SetLastError(WIN32_ERROR(0));
        if SetWindowLongPtrW(hwnd, GWL_EXSTYLE, desired_style as isize) == 0
            && GetLastError() != ERROR_SUCCESS
        {
            return Err("failed to apply nonactivating window style".into());
        }
        SetWindowPos(
            hwnd,
            None,
            0,
            0,
            0,
            0,
            SWP_FRAMECHANGED | SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER,
        )?;
    }
    Ok(())
}

/// The extended style flag `set_ignore_cursor_events(true)` sets; named here so the card helper can clear it.
#[cfg(windows)]
const CLICK_THROUGH_EX_STYLE: u32 = WS_EX_TRANSPARENT.0;

/// Non-activating, taskbar-less, pointer-receiving style of the hoverable network card. Idempotent, works on a
/// visible or hidden window, and clears the click-through flag a previous build or call may have left on a kept window.
#[cfg(windows)]
pub(crate) fn apply_nonactivating_card_style<R: Runtime>(window: &WebviewWindow<R>) -> AppResult<()> {
    let hwnd = hwnd_from_tauri_window(window)?;
    // SAFETY: HWND is owned by the supplied window.
    let current_style = unsafe {
        SetLastError(WIN32_ERROR(0));
        let value = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        if value == 0 && GetLastError() != ERROR_SUCCESS {
            return Err("failed to read card window style".into());
        }
        value
    };
    let desired_style = (current_style | WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0)
        & !WS_EX_APPWINDOW.0
        & !CLICK_THROUGH_EX_STYLE;
    if desired_style == current_style {
        return Ok(());
    }
    // SAFETY: HWND is owned by the supplied window; the calls only change its extended style and frame.
    unsafe {
        SetLastError(WIN32_ERROR(0));
        if SetWindowLongPtrW(hwnd, GWL_EXSTYLE, desired_style as isize) == 0
            && GetLastError() != ERROR_SUCCESS
        {
            return Err("failed to apply card window style".into());
        }
        SetWindowPos(
            hwnd,
            None,
            0,
            0,
            0,
            0,
            SWP_FRAMECHANGED | SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER,
        )?;
    }
    Ok(())
}

#[cfg(not(windows))]
pub(crate) fn apply_nonactivating_card_style<R: Runtime>(_window: &WebviewWindow<R>) -> AppResult<()> {
    Ok(())
}

#[cfg(not(windows))]
pub(crate) fn apply_nonactivating_indicator_style<R: Runtime>(
    _window: &WebviewWindow<R>,
) -> AppResult<()> {
    Ok(())
}

#[cfg(windows)]
pub(crate) fn apply_no_alt_tab_shell_style_to_hwnd(hwnd: HWND, context: &str) -> AppResult<()> {
    let current_style = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 };
    let desired_style = desired_shell_ex_style(current_style);

    if desired_style != current_style {
        unsafe {
            SetLastError(WIN32_ERROR(0));
            let previous_style = SetWindowLongPtrW(hwnd, GWL_EXSTYLE, desired_style as isize);
            let last_error = GetLastError();

            if previous_style == 0 && last_error != ERROR_SUCCESS {
                return Err(format!(
                    "failed to apply shell Alt+Tab exclusion style to {context} {:?}: {:?}",
                    hwnd.0, last_error,
                )
                .into());
            }
        }
    }

    unsafe {
        SetWindowPos(
            hwnd,
            None,
            0,
            0,
            0,
            0,
            SWP_FRAMECHANGED | SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER,
        )?;
    }

    Ok(())
}

#[cfg(not(windows))]
fn apply_no_alt_tab_shell_style<R: Runtime>(_window: &WebviewWindow<R>) -> AppResult<()> {
    Ok(())
}

#[cfg(windows)]
pub(crate) fn hwnd_from_tauri_window<R: Runtime>(window: &WebviewWindow<R>) -> AppResult<HWND> {
    let handle = window.window_handle()?;
    match handle.as_raw() {
        RawWindowHandle::Win32(handle) => Ok(HWND(handle.hwnd.get() as *mut _)),
        other => Err(format!("unsupported window handle: {other:?}").into()),
    }
}

#[cfg(windows)]
fn desired_shell_ex_style(existing: u32) -> u32 {
    let shell_style = WINDOW_EX_STYLE(WS_EX_TOOLWINDOW.0);
    (existing | shell_style.0) & !(WS_EX_APPWINDOW.0 | WS_EX_NOACTIVATE.0)
}

#[cfg(all(test, windows))]
fn shell_ex_style_is_alt_tab_excluded(style: u32) -> bool {
    (style & WS_EX_TOOLWINDOW.0) != 0
        && (style & WS_EX_APPWINDOW.0) == 0
        && (style & WS_EX_NOACTIVATE.0) == 0
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn desired_shell_ex_style_hides_from_alt_tab() {
        let existing = WINDOW_EX_STYLE(WS_EX_APPWINDOW.0);

        let desired = desired_shell_ex_style(existing.0);

        assert!(shell_ex_style_is_alt_tab_excluded(desired));
    }

    #[test]
    fn desired_shell_ex_style_preserves_unrelated_bits() {
        let unrelated_style = 0x0000_0200;

        let desired = desired_shell_ex_style(unrelated_style);

        assert_eq!(desired & unrelated_style, unrelated_style);
        assert_eq!(desired & WS_EX_TOOLWINDOW.0, WS_EX_TOOLWINDOW.0);
        assert_eq!(desired & WS_EX_NOACTIVATE.0, 0);
    }

    #[test]
    fn alt_tab_exclusion_rejects_task_switcher_bits() {
        let toolwindow_only = WS_EX_TOOLWINDOW.0;
        let forced_appwindow = WS_EX_TOOLWINDOW.0 | WS_EX_APPWINDOW.0;
        let noactivate_helper = WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0;
        let regular_window = 0;

        assert!(shell_ex_style_is_alt_tab_excluded(toolwindow_only));
        assert!(!shell_ex_style_is_alt_tab_excluded(forced_appwindow));
        assert!(!shell_ex_style_is_alt_tab_excluded(noactivate_helper));
        assert!(!shell_ex_style_is_alt_tab_excluded(regular_window));
    }

    #[test]
    fn stack_popup_window_is_transparent_without_native_shadow() {
        // CSS rounds the Stack's bottom corners; a native shadow border or opaque surface would paint square.
        let spec = LAZY_SPECS
            .iter()
            .find(|spec| spec.label == STACK_POPUP_LABEL)
            .expect("the Stack popup has a lazy window spec");

        assert!(!spec.shadow);
        assert!(spec.transparent);
    }

    #[test]
    fn search_panel_drops_native_shadow_only_when_docked_without_backdrop() {
        assert!(!search_panel_shadow(false, true));
        assert!(search_panel_shadow(false, false));
        assert!(search_panel_shadow(true, true));
        assert!(search_panel_shadow(true, false));
    }
}
