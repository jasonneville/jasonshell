//! Production [`SecondaryBarOps`]: the secondary strips' Win32 side effects.
//!
//! ABM only. Each strip is a full AppBar on its own monitor (`ABM_NEW` + bottom `ABM_QUERYPOS`/`ABM_SETPOS`), and
//! Explorer derives that monitor's work area from the reservation. This file never writes or reads the system work
//! area directly and never touches Explorer's own taskbars; the primary shell's work-area ownership is unchanged.
//!
//! Windows are built and subclassed on the UI thread; every other call runs on the caller's (lifecycle worker)
//! thread. Nothing here is ever called with the registry lock held (see `exec.rs`).

use super::exec::SecondaryBarOps;
use crate::appbar::{
    move_window_to_rect, register_appbar, reserve_appbar, unregister_appbar, AppBarEdge,
};
use crate::layout::Rect;
use crate::sync_ext::LockExt;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Manager};
use windows::core::BOOL;
use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::{
    IsWindowVisible, ShowWindow, MONITORINFOF_PRIMARY, SW_HIDE, SW_SHOWNOACTIVATE,
};

/// How long the lifecycle worker waits for the UI thread to build a strip.
const BUILD_TIMEOUT: Duration = Duration::from_secs(5);

pub(crate) struct Win32Ops {
    app: AppHandle,
    /// Rect `ABM_SETPOS` actually granted per HWND (another AppBar on that edge may have pushed it).
    granted: Mutex<HashMap<isize, RECT>>,
}

impl Win32Ops {
    pub(crate) fn new(app: AppHandle) -> Self {
        Self {
            app,
            granted: Mutex::new(HashMap::new()),
        }
    }

    fn placement(&self, hwnd: isize, rect: Rect) -> RECT {
        self.granted
            .lock_or_recover()
            .get(&hwnd)
            .copied()
            .unwrap_or_else(|| to_rect(rect))
    }
}

pub(crate) fn to_rect(rect: Rect) -> RECT {
    RECT {
        left: rect.left,
        top: rect.top,
        right: rect.right,
        bottom: rect.bottom,
    }
}

pub(crate) fn from_rect(rect: RECT) -> Rect {
    Rect {
        left: rect.left,
        top: rect.top,
        right: rect.right,
        bottom: rect.bottom,
    }
}

fn hwnd(value: isize) -> HWND {
    HWND(value as *mut _)
}

impl SecondaryBarOps for Win32Ops {
    fn exiting(&self) -> bool {
        crate::graceful_exit::is_exit_accepted(&self.app)
    }

    fn build_window(&self, label: &str, device: &str) -> Result<isize, String> {
        let (tx, rx) = std::sync::mpsc::channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        let cancel_seen = Arc::clone(&cancelled);
        let app = self.app.clone();
        let label_owned = label.to_owned();
        let device_owned = device.to_owned();
        self.app
            .run_on_main_thread(move || {
                if cancel_seen.load(Ordering::Acquire) {
                    return;
                }
                let built = crate::shell_windows::build_secondary_bar_window(
                    &app,
                    &label_owned,
                    &device_owned,
                )
                .map_err(|error| error.to_string())
                .and_then(|window| match window.hwnd() {
                    Ok(handle) => {
                        let value = handle.0 as isize;
                        // ABN_* notifications and ABM_ACTIVATE/WINDOWPOSCHANGED forwarding, like the primary bars.
                        crate::shell_lifecycle::subclass_secondary_bar(value);
                        Ok(value)
                    }
                    Err(error) => {
                        let _ = window.destroy();
                        Err(error.to_string())
                    }
                });
                let _ = tx.send(built);
            })
            .map_err(|error| error.to_string())?;
        match rx.recv_timeout(BUILD_TIMEOUT) {
            Ok(result) => result,
            Err(_) => {
                cancelled.store(true, Ordering::Release);
                // A build that slipped past the flag is destroyed by label.
                self.destroy_window(label, 0);
                Err(format!("{label}: window build timed out"))
            }
        }
    }

    fn abm_new(&self, value: isize) -> Result<(), String> {
        register_appbar(hwnd(value))
            .or_else(|_| {
                // Re-registration after a suspected (but not real) Explorer restart: Explorer still knows this
                // strip, so drop that registration and register again (same rule as the primary bars).
                let _ = unregister_appbar(hwnd(value));
                register_appbar(hwnd(value))
            })
            .map_err(|error| error.to_string())
    }

    fn reserve_bottom(&self, value: isize, rect: Rect) -> Result<(), String> {
        let granted = reserve_appbar(hwnd(value), AppBarEdge::Bottom, to_rect(rect))
            .map_err(|error| error.to_string())?;
        self.granted.lock_or_recover().insert(value, granted);
        Ok(())
    }

    fn place_and_show(&self, value: isize, rect: Rect) -> Result<(), String> {
        let target = self.placement(value, rect);
        move_window_to_rect(hwnd(value), target).map_err(|error| error.to_string())?;
        // SAFETY: HWND owned by this process; SW_SHOWNOACTIVATE never steals focus.
        let _ = unsafe { ShowWindow(hwnd(value), SW_SHOWNOACTIVATE) };
        // Crossing onto a monitor with another DPI makes the web view apply the WM_DPICHANGED suggested rect,
        // which can resize the strip: put the granted rect back once after the first show.
        move_window_to_rect(hwnd(value), target).map_err(|error| error.to_string())
    }

    fn move_window(&self, value: isize, rect: Rect) -> Result<(), String> {
        move_window_to_rect(hwnd(value), self.placement(value, rect))
            .map_err(|error| error.to_string())
    }

    fn abm_remove(&self, value: isize) {
        if let Err(error) = unregister_appbar(hwnd(value)) {
            tracing::warn!(
                "secondary bar ABM_REMOVE failed: {}",
                crate::observability::one_line(&error)
            );
        }
    }

    fn destroy_window(&self, label: &str, value: isize) {
        self.granted.lock_or_recover().remove(&value);
        let app = self.app.clone();
        let label = label.to_owned();
        let _ = self.app.run_on_main_thread(move || {
            if let Some(window) = app.get_webview_window(&label) {
                let _ = window.destroy();
            }
        });
    }
}

/// One display: device name, physical bounds, work area, effective scale, primary flag.
#[derive(Clone, Debug)]
pub(crate) struct MonitorInfo {
    pub device: String,
    pub bounds: Rect,
    pub work: Rect,
    pub scale_factor: f64,
    pub is_primary: bool,
}

unsafe extern "system" fn collect_monitor(
    monitor: HMONITOR,
    _hdc: HDC,
    _rect: *mut RECT,
    data: LPARAM,
) -> BOOL {
    // SAFETY: `data` is the live Vec owned by `enumerate_monitors` for the duration of the synchronous call.
    let monitors = unsafe { &mut *(data.0 as *mut Vec<HMONITOR>) };
    monitors.push(monitor);
    BOOL(1)
}

/// One monitor's `szDevice`, monitor rect, work rect and primary flag.
pub(crate) struct MonitorDetails {
    pub device: String,
    pub monitor: RECT,
    pub work: RECT,
    pub is_primary: bool,
}

/// [`MonitorDetails`] of one monitor, or `None` when `GetMonitorInfoW` fails.
pub(crate) fn monitor_details(monitor: HMONITOR) -> Option<MonitorDetails> {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    // SAFETY: `info` is a live, correctly sized MONITORINFOEXW passed through its MONITORINFO header.
    if !unsafe {
        GetMonitorInfoW(
            monitor,
            (&mut info as *mut MONITORINFOEXW).cast::<MONITORINFO>(),
        )
    }
    .as_bool()
    {
        return None;
    }
    let end = info
        .szDevice
        .iter()
        .position(|unit| *unit == 0)
        .unwrap_or(info.szDevice.len());
    Some(MonitorDetails {
        device: String::from_utf16_lossy(&info.szDevice[..end]),
        monitor: info.monitorInfo.rcMonitor,
        work: info.monitorInfo.rcWork,
        is_primary: info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
    })
}

/// Every attached display, in enumeration order.
pub(crate) fn enumerate_monitors() -> Vec<MonitorInfo> {
    let mut handles: Vec<HMONITOR> = Vec::new();
    // SAFETY: synchronous enumeration; the callback only pushes into `handles`.
    let _ = unsafe {
        EnumDisplayMonitors(
            None,
            None,
            Some(collect_monitor),
            LPARAM((&mut handles as *mut Vec<HMONITOR>) as isize),
        )
    };
    handles
        .into_iter()
        .filter_map(|monitor| {
            let details = monitor_details(monitor)?;
            let (mut dpi_x, mut dpi_y) = (96_u32, 96_u32);
            // SAFETY: out-pointers reference live stack values.
            let dpi = match unsafe {
                GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y)
            } {
                Ok(()) if dpi_x > 0 => dpi_x,
                _ => 96,
            };
            Some(MonitorInfo {
                device: details.device,
                bounds: from_rect(details.monitor),
                work: from_rect(details.work),
                scale_factor: f64::from(dpi) / 96.0,
                is_primary: details.is_primary,
            })
        })
        .collect()
}

/// Hides (`SW_HIDE`) or re-shows (`SW_SHOWNOACTIVATE`) a strip for a fullscreen app. The ABM registration is kept.
/// Returns whether the window state changed.
pub(crate) fn set_strip_hidden(value: isize, hidden: bool) -> bool {
    // SAFETY: visibility query and show command on a window this process owns.
    unsafe {
        let visible = IsWindowVisible(hwnd(value)).as_bool();
        if hidden && visible {
            let _ = ShowWindow(hwnd(value), SW_HIDE);
            true
        } else if !hidden && !visible {
            let _ = ShowWindow(hwnd(value), SW_SHOWNOACTIVATE);
            true
        } else {
            false
        }
    }
}
