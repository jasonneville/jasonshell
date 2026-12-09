//! Network card window: the hover card the top bar's network readout opens below the bar.
//!
//! The top bar HWND is only a few logical pixels tall, so an in-page card would be clipped; this lazy native window
//! is a transparent, hoverable, non-activating view (the pointer may enter it; it never takes focus). The top bar
//! keeps all data ownership and pushes the finished card model in the show request; re-showing while open is the
//! update path and never changes the window height. The card has no data command and no feed except the theme; it
//! may only fit itself (`fit_network_card`) and relay hover. The window has a transparent 16 px side margin around
//! the card. A first show uses the full 360 logical height until the surface reports its measured height, which is
//! then remembered for later shows. Nothing here logs, stores or echoes the card text (it can hold the SSID).

mod model;

use crate::sync_ext::LockExt;
use std::sync::Mutex;

/// The height (physical px) the surface last fitted the window to; `None` until the first fit.
static FITTED_HEIGHT: Mutex<Option<u32>> = Mutex::new(None);

use crate::ipc::IpcError;
use crate::island_panel::placement::{anchored_rect, PxRect};
use crate::shell_windows::{
    NETWORK_CARD_HEIGHT_LOGICAL, NETWORK_CARD_LABEL, NETWORK_CARD_WIDTH_LOGICAL, TOP_BAR_LABEL,
};
use crate::surface_hide::{request_hide, Outcome, Reason};
use model::{
    clamp_fit_height, show_height_physical, FitNetworkCardRequest, NetworkCardOpenPayload,
    ShowNetworkCardRequest,
};
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, WebviewWindow};

pub const NETWORK_CARD_OPEN: &str = crate::contracts::events::NETWORK_CARD_OPEN;
pub const NETWORK_CARD_CLOSED: &str = crate::contracts::events::NETWORK_CARD_CLOSED;

/// Gap between the top bar's outer bottom edge and the card.
const NETWORK_CARD_MARGIN_LOGICAL: f64 = 2.0;

/// Opens the card under the readout, or updates it when already open.
#[tauri::command]
#[specta::specta]
pub async fn show_network_card(
    window: WebviewWindow,
    app_handle: AppHandle,
    request: ShowNetworkCardRequest,
) -> Result<(), IpcError> {
    crate::ipc::policy::authorize(&window, "show_network_card")?;
    request.validate().map_err(IpcError::invalid)?;
    // A hide that arrived after this show (IPC order) means it must not open anything.
    let Some(intent) = crate::lazy_windows::begin_intent(&app_handle, NETWORK_CARD_LABEL) else {
        return Ok(());
    };
    crate::lazy_windows::open_for(&app_handle, intent, move |card| {
        place_and_show(card, &request)
    })
    .await
    .map(|_| ())
}

/// Sizes the card window to its visible card (the surface measures it): keeps the top-left and the width. Ignored
/// when the card is absent or hidden.
#[tauri::command]
#[specta::specta]
pub async fn fit_network_card(
    window: WebviewWindow,
    app_handle: AppHandle,
    request: FitNetworkCardRequest,
) -> Result<(), IpcError> {
    crate::ipc::policy::authorize(&window, "fit_network_card")?;
    let height_logical = clamp_fit_height(request.height_logical).map_err(IpcError::invalid)?;
    // The caller is the card window itself, so its scale is the card's scale.
    let scale = window
        .scale_factor()
        .map_err(|error| format!("Failed to read the network card scale factor: {error}"))?;
    let height = (height_logical * scale).round().max(1.0) as u32;
    // Remembered even while hidden, so the next show opens at the fitted height.
    *FITTED_HEIGHT.lock_or_recover() = Some(height);
    // Window sizing waits on the UI thread, so it runs on the blocking pool, never on the IPC runtime thread.
    crate::ipc::blocking::run_blocking_ipc("fit_network_card", move || {
        let Some(card) = app_handle.get_webview_window(NETWORK_CARD_LABEL) else {
            return Ok(());
        };
        let size = card
            .outer_size()
            .map_err(|error| format!("Failed to read the network card size: {error}"))?;
        if height != size.height {
            card.set_size(PhysicalSize::new(size.width, height))
                .map_err(|error| format!("Failed to fit the network card: {error}"))?;
        }
        Ok(())
    })
    .await
}

/// Hides the card; a card that was never created is already hidden but the top bar is still told it is closed.
#[tauri::command]
#[specta::specta]
pub async fn hide_network_card(
    window: WebviewWindow,
    app_handle: AppHandle,
) -> Result<(), IpcError> {
    crate::ipc::policy::authorize(&window, "hide_network_card")?;
    // Window hiding waits on the UI thread, so it runs on the blocking pool, never on the IPC runtime thread.
    crate::ipc::blocking::run_blocking_ipc("hide_network_card", move || {
        hide_network_card_for(&app_handle, Reason::SynchronousContract)
    })
    .await
}

/// Hides the card at once (it has no closing motion); the closed event goes to the top bar after the native hide.
pub(crate) fn hide_network_card_for(
    app_handle: &AppHandle,
    reason: Reason,
) -> Result<(), IpcError> {
    match request_hide(
        app_handle,
        NETWORK_CARD_LABEL,
        reason,
        |app| {
            let _ = app.emit_to(TOP_BAR_LABEL, NETWORK_CARD_CLOSED, ());
        },
        |app| {
            let _ = app.emit_to(NETWORK_CARD_LABEL, NETWORK_CARD_CLOSED, ());
        },
    ) {
        Outcome::Failed(error) => Err(format!("Failed to hide the network card: {error}").into()),
        Outcome::Absent | Outcome::Done | Outcome::Closing => Ok(()),
    }
}

/// UI thread, on the live window.
fn place_and_show(card: &WebviewWindow, request: &ShowNetworkCardRequest) -> Result<(), IpcError> {
    let app_handle = card.app_handle();
    let top_bar = app_handle
        .get_webview_window(TOP_BAR_LABEL)
        .ok_or_else(|| "Top bar window is unavailable".to_string())?;
    let scale = top_bar
        .scale_factor()
        .map_err(|error| format!("Failed to read the top bar scale factor: {error}"))?;
    let top_position = top_bar
        .outer_position()
        .map_err(|error| format!("Failed to read the top bar position: {error}"))?;
    let top_size = top_bar
        .outer_size()
        .map_err(|error| format!("Failed to read the top bar size: {error}"))?;
    let monitor = top_bar
        .current_monitor()
        .map_err(|error| format!("Failed to read the top bar monitor: {error}"))?
        .ok_or_else(|| "The top bar monitor is unavailable".to_string())?;
    let work = monitor.work_area();
    let work_area = PxRect {
        left: work.position.x,
        top: work.position.y,
        right: work.position.x.saturating_add_unsigned(work.size.width),
        bottom: work.position.y.saturating_add_unsigned(work.size.height),
    };
    let top_rect = PxRect {
        left: top_position.x,
        top: top_position.y,
        right: top_position.x.saturating_add_unsigned(top_size.width),
        bottom: top_position.y.saturating_add_unsigned(top_size.height),
    };
    let rect = anchored_rect(
        top_rect,
        work_area,
        request.anchor_left,
        request.anchor_width,
        scale,
        NETWORK_CARD_WIDTH_LOGICAL,
        NETWORK_CARD_HEIGHT_LOGICAL,
        NETWORK_CARD_MARGIN_LOGICAL,
    );
    // Move first so any DPI rescale happens before the size is set, then size in physical pixels, then move once
    // more in case the resize shifted the origin.
    let position = PhysicalPosition::new(rect.left, rect.top);
    // tao's cached is_visible flag is stale after a raw non-activating show, so this asks Win32 (IsWindowVisible).
    let was_visible = is_shown(card);
    // An open card keeps its height; a hidden one uses the remembered fitted height or the full default.
    let current = card.outer_size().map_or(0, |size| size.height);
    let default = u32::try_from(rect.bottom.saturating_sub(rect.top)).unwrap_or(1);
    let remembered = *FITTED_HEIGHT.lock_or_recover();
    let height = show_height_physical(was_visible, current, remembered, default).max(1);
    card.set_position(position)
        .map_err(|error| format!("Failed to position the network card: {error}"))?;
    card.set_size(PhysicalSize::new(
        u32::try_from(rect.right.saturating_sub(rect.left)).unwrap_or(1),
        height,
    ))
    .map_err(|error| format!("Failed to size the network card: {error}"))?;
    if card.outer_position().ok() != Some(position) {
        card.set_position(position)
            .map_err(|error| format!("Failed to position the network card: {error}"))?;
    }
    // The card receives the pointer (so the cursor can move into it) but never activates or takes the foreground.
    // Both calls are idempotent; the style helper also clears a stale click-through flag.
    card.set_ignore_cursor_events(false)
        .map_err(|error| format!("Failed to let the network card receive the pointer: {error}"))?;
    crate::shell_windows::apply_nonactivating_card_style(card)
        .map_err(|error| format!("Failed to style the network card: {error}"))?;
    // The content goes out first so a freshly shown window never flashes stale text.
    let payload = NetworkCardOpenPayload {
        card: request.card.clone(),
    };
    crate::ipc::emit::to_label(card, card.label(), NETWORK_CARD_OPEN, payload).map_err(
        |error| {
            IpcError::unavailable(format!(
                "Failed to publish network card open event: {error}"
            ))
        },
    )?;
    show_without_activation(card)?;
    crate::surface_hide::announce_shown(app_handle, NETWORK_CARD_LABEL, was_visible);
    Ok(())
}

/// Whether the native window is on screen (a raw non-activating show is invisible to tao's cached flag).
#[cfg(windows)]
fn is_shown(card: &WebviewWindow) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::IsWindowVisible;
    card.hwnd().is_ok_and(|hwnd| {
        // SAFETY: the HWND belongs to the live card window; the call only reads its visibility.
        unsafe { IsWindowVisible(hwnd).as_bool() }
    })
}

#[cfg(not(windows))]
fn is_shown(card: &WebviewWindow) -> bool {
    card.is_visible().unwrap_or(false)
}

/// Shows the window without activating it.
#[cfg(windows)]
fn show_without_activation(card: &WebviewWindow) -> Result<(), IpcError> {
    use windows::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_SHOWNOACTIVATE};
    let hwnd = card
        .hwnd()
        .map_err(|error| format!("Failed to read the network card handle: {error}"))?;
    // SAFETY: the HWND belongs to the live card window; SW_SHOWNOACTIVATE never activates it.
    let _ = unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
    Ok(())
}

#[cfg(not(windows))]
fn show_without_activation(card: &WebviewWindow) -> Result<(), IpcError> {
    card.show()
        .map_err(|error| format!("Failed to show the network card: {error}"))?;
    Ok(())
}
