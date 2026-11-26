//! SEC-06 acceptance, existing-API part (real Win32, in-process). RED today: `RemoteProcess::for_window`
//! opens any window owner with VM_READ/WRITE/OPERATION rights.
use super::*;
use windows::core::w;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, HWND_MESSAGE, WINDOW_EX_STYLE, WINDOW_STYLE,
};

struct OwnWindow(HWND);
impl OwnWindow {
    fn new() -> Self {
        let hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                w!("sec06"),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                None,
                None,
            )
        }
        .expect("create message window");
        Self(hwnd)
    }
}
impl Drop for OwnWindow {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}

#[test]
fn remote_process_refuses_toolbar_owned_by_non_explorer_process() {
    let window = OwnWindow::new();
    assert!(
        RemoteProcess::for_window(window.0).is_err(),
        "a window owned by this (non-Explorer) process must not be opened with VM rights"
    );
}

#[test]
fn remote_process_still_opens_real_explorer_tray_toolbars() {
    let candidates = tray_toolbar_candidates();
    if candidates.is_empty() {
        eprintln!("skip: no Explorer tray toolbar available");
        return;
    }
    for candidate in candidates {
        assert!(
            RemoteProcess::for_window(candidate.hwnd).is_ok(),
            "genuine Explorer toolbar must still be accepted"
        );
    }
}
