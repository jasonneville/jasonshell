//! Real-HWND tests of [`super::hide_hwnd_if_visible`], the fallback that hides a panel tao believes is
//! already hidden. The tray hover preview shows its window with a raw `SW_SHOWNOACTIVATE`, which leaves
//! tao's cached VISIBLE flag clear; tao's `hide()` then diffs clear against clear and never calls
//! `SW_HIDE`. These tests reproduce that raw show on a plain Win32 popup (off screen, never activated)
//! and prove the fallback takes it down.
use super::hide_hwnd_if_visible;
use windows::core::w;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, IsWindowVisible, ShowWindow, SW_SHOWNOACTIVATE,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
};

/// An off-screen, non-activating popup, destroyed on drop.
struct Popup(HWND);

impl Popup {
    fn new() -> Self {
        // SAFETY: the built-in STATIC class needs no registration; every pointer argument is valid or null.
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                w!("STATIC"),
                w!("jasonshell-raw-hide-test"),
                WS_POPUP,
                -32_000,
                -32_000,
                16,
                16,
                None,
                None,
                None,
                None,
            )
        }
        .expect("create test popup");
        Self(hwnd)
    }

    fn visible(&self) -> bool {
        // SAFETY: `self.0` is a live window owned by this test.
        unsafe { IsWindowVisible(self.0).as_bool() }
    }

    /// The tray hover preview's show: on screen, no activation, nothing tao would know about.
    fn raw_show(&self) {
        // SAFETY: `self.0` is a live window owned by this test.
        unsafe {
            let _ = ShowWindow(self.0, SW_SHOWNOACTIVATE);
        }
    }
}

impl Drop for Popup {
    fn drop(&mut self) {
        // SAFETY: created by `Popup::new` on this thread and destroyed exactly once.
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}

#[test]
fn hides_a_window_that_was_shown_with_a_raw_non_activating_show() {
    let popup = Popup::new();
    popup.raw_show();
    assert!(
        popup.visible(),
        "precondition: the raw show put the popup on screen"
    );

    hide_hwnd_if_visible(popup.0);

    assert!(
        !popup.visible(),
        "a raw-shown panel must not stay up after its hide"
    );
}

#[test]
fn leaves_a_hidden_window_hidden() {
    let popup = Popup::new();
    assert!(
        !popup.visible(),
        "precondition: a new popup without WS_VISIBLE is hidden"
    );

    hide_hwnd_if_visible(popup.0);

    assert!(!popup.visible());
}

#[test]
fn a_destroyed_window_is_a_harmless_no_op() {
    let popup = Popup::new();
    let stale = popup.0;
    drop(popup);

    // Must not panic or fault on a handle that no longer names a window.
    hide_hwnd_if_visible(stale);
}

#[test]
fn the_panel_can_be_shown_and_hidden_again_after_the_fallback() {
    let popup = Popup::new();
    for _ in 0..3 {
        popup.raw_show();
        assert!(popup.visible());
        hide_hwnd_if_visible(popup.0);
        assert!(!popup.visible());
    }
}
