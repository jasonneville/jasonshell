//! SEC-06 acceptance, new seams (RED until implemented).
//!
//! ```ignore
//! /// Pure. toolbar_pid must equal tray_wnd_pid (owner of Shell_TrayWnd) and image_path must equal
//! /// `<windows_dir>\explorer.exe` case-insensitively. Err(reason) otherwise. No OpenProcess here.
//! fn verify_tray_owner(toolbar_pid: u32, tray_wnd_pid: Option<u32>, image_path: Option<&str>, windows_dir: &str) -> Result<(), String>;
//! /// Real: owner of `hwnd`, owner of Shell_TrayWnd, QueryFullProcessImageNameW, GetWindowsDirectoryW.
//! /// Returns the verified Explorer pid. RemoteProcess::for_window must call it before OpenProcess.
//! fn verify_tray_toolbar_owner(hwnd: HWND) -> Result<u32, String>;
//! ```
use super::*;
use windows::core::w;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, HWND_MESSAGE, WINDOW_EX_STYLE, WINDOW_STYLE,
};

const WIN: &str = r"C:\Windows";
const EXPLORER: &str = r"C:\Windows\explorer.exe";

#[test]
fn owner_matching_real_explorer_passes() {
    assert!(verify_tray_owner(100, Some(100), Some(EXPLORER), WIN).is_ok());
    assert!(verify_tray_owner(100, Some(100), Some(r"c:\WINDOWS\Explorer.EXE"), WIN).is_ok());
}

#[test]
fn owner_mismatches_are_refused() {
    let cases: [(u32, Option<u32>, Option<&str>); 9] = [
        (100, Some(200), Some(EXPLORER)),
        (100, None, Some(EXPLORER)),
        (100, Some(100), None),
        (100, Some(100), Some(r"C:\Users\jane\explorer.exe")),
        (100, Some(100), Some(r"C:\Windows\System32\explorer.exe")),
        (100, Some(100), Some(r"C:\Windows\explorer.exe.evil")),
        (100, Some(100), Some(r"C:\Windows\evil\explorer.exe")),
        (0, Some(0), Some(EXPLORER)),
        (100, Some(100), Some("")),
    ];
    for (toolbar, tray, image) in cases {
        let result = verify_tray_owner(toolbar, tray, image, WIN);
        assert!(
            result.is_err(),
            "{toolbar} {tray:?} {image:?} must be refused"
        );
    }
}

#[test]
fn real_verification_accepts_genuine_toolbars_and_rejects_own_window() {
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
    .expect("window");
    let own = verify_tray_toolbar_owner(hwnd);
    unsafe {
        let _ = DestroyWindow(hwnd);
    }
    assert!(own.is_err(), "own-process window is not the Explorer tray");

    let candidates = tray_toolbar_candidates();
    if candidates.is_empty() {
        eprintln!("skip: Explorer tray not present");
        return;
    }
    for candidate in candidates {
        let pid =
            verify_tray_toolbar_owner(candidate.hwnd).expect("genuine Explorer toolbar verifies");
        assert_ne!(pid, std::process::id());
    }
}
