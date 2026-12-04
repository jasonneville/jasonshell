//! Pure message classification for the lifecycle window and the AppBar subclass.
//!
//! Nothing here touches Win32 state, takes a lock, or performs IPC, so the same
//! function is safe to call from a WndProc and from unit tests.

/// Win32 message numbers, spelled locally so the table can be tested without
/// pulling Win32 types into pure code.
pub const WM_ACTIVATE: u32 = 0x0006;
pub const WM_QUERYENDSESSION: u32 = 0x0011;
pub const WM_ENDSESSION: u32 = 0x0016;
pub const WM_SETTINGCHANGE: u32 = 0x001A;
pub const WM_WINDOWPOSCHANGED: u32 = 0x0047;
pub const WM_DISPLAYCHANGE: u32 = 0x007E;
pub const WM_POWERBROADCAST: u32 = 0x0218;
pub const WM_DPICHANGED: u32 = 0x02E0;
pub const WM_WTSSESSION_CHANGE: u32 = 0x02B1;

const SPI_SETWORKAREA: usize = 0x002F;
const SPI_SETLOGICALDPI: usize = 0x009E;

const WTS_CONSOLE_CONNECT: usize = 1;
const WTS_CONSOLE_DISCONNECT: usize = 2;
const WTS_REMOTE_CONNECT: usize = 3;
const WTS_REMOTE_DISCONNECT: usize = 4;
const WTS_SESSION_LOCK: usize = 7;
const WTS_SESSION_UNLOCK: usize = 8;

const PBT_APMSUSPEND: usize = 0x0004;
const PBT_APMRESUMESUSPEND: usize = 0x0007;
const PBT_APMRESUMEAUTOMATIC: usize = 0x0012;

const ABN_STATECHANGE: usize = 0;
const ABN_POSCHANGED: usize = 1;
const ABN_FULLSCREENAPP: usize = 2;
const ABN_WINDOWARRANGE: usize = 3;

/// Registered (runtime) message ids, resolved once per window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MessageIds {
    /// `RegisterWindowMessageW("TaskbarCreated")`.
    pub taskbar_created: u32,
    /// The AppBar `uCallbackMessage`.
    pub appbar_callback: u32,
}

/// A classified, copyable fact about the shell environment. Events carry no
/// behavior: the planner decides what (if anything) to do about them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LifecycleEvent {
    AppBarStateChange,
    AppBarPosChanged,
    /// `true` when a fullscreen/rude app entered, `false` when it left.
    AppBarFullscreen(bool),
    AppBarWindowArrange,
    TaskbarCreated,
    DisplayChange,
    DpiChanged,
    /// `WM_SETTINGCHANGE(SPI_SETWORKAREA)`.
    WorkAreaChanged,
    SessionLock,
    SessionUnlock,
    SessionDisconnect,
    SessionConnect,
    Suspend,
    Resume,
    QueryEndSession,
    /// `WM_ENDSESSION(TRUE)`: the session really is ending.
    EndSession,
    /// `WM_ENDSESSION(FALSE)`: another app vetoed; nothing happens.
    EndSessionCancelled,
    BarActivate {
        hwnd: isize,
        active: bool,
    },
    BarWindowPosChanged {
        hwnd: isize,
    },
    /// The bounded queue dropped events; resynchronize conservatively.
    Overflow,
    /// The secondary-monitor strips should be reconciled now (a committed settings save, the primary
    /// activation commit). Posted by JasonShell itself, never classified from a window message.
    SecondaryBarsRequested,
    /// A secondary strip's failure backoff ends at `at`: reconcile then (no other event may come).
    SecondaryBarsRetry {
        at: std::time::Instant,
    },
}

/// Classifies a message delivered to the lifecycle window.
pub fn classify(
    ids: &MessageIds,
    msg: u32,
    wparam: usize,
    lparam: isize,
) -> Option<LifecycleEvent> {
    if ids.appbar_callback != 0 && msg == ids.appbar_callback {
        return classify_appbar_notification(wparam, lparam);
    }
    if ids.taskbar_created != 0 && msg == ids.taskbar_created {
        return Some(LifecycleEvent::TaskbarCreated);
    }
    match msg {
        WM_DISPLAYCHANGE => Some(LifecycleEvent::DisplayChange),
        WM_DPICHANGED => Some(LifecycleEvent::DpiChanged),
        WM_SETTINGCHANGE => match wparam {
            SPI_SETWORKAREA => Some(LifecycleEvent::WorkAreaChanged),
            SPI_SETLOGICALDPI => Some(LifecycleEvent::DpiChanged),
            _ => None,
        },
        WM_WTSSESSION_CHANGE => match wparam {
            WTS_SESSION_LOCK => Some(LifecycleEvent::SessionLock),
            WTS_SESSION_UNLOCK => Some(LifecycleEvent::SessionUnlock),
            WTS_CONSOLE_DISCONNECT | WTS_REMOTE_DISCONNECT => {
                Some(LifecycleEvent::SessionDisconnect)
            }
            WTS_CONSOLE_CONNECT | WTS_REMOTE_CONNECT => Some(LifecycleEvent::SessionConnect),
            _ => None,
        },
        WM_POWERBROADCAST => match wparam {
            PBT_APMSUSPEND => Some(LifecycleEvent::Suspend),
            PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND => Some(LifecycleEvent::Resume),
            _ => None,
        },
        WM_QUERYENDSESSION => Some(LifecycleEvent::QueryEndSession),
        WM_ENDSESSION => Some(if wparam != 0 {
            LifecycleEvent::EndSession
        } else {
            LifecycleEvent::EndSessionCancelled
        }),
        _ => None,
    }
}

/// Classifies a message delivered to an AppBar window through the subclass.
pub fn classify_bar(
    ids: &MessageIds,
    hwnd: isize,
    msg: u32,
    wparam: usize,
    lparam: isize,
) -> Option<LifecycleEvent> {
    if ids.appbar_callback != 0 && msg == ids.appbar_callback {
        return classify_appbar_notification(wparam, lparam);
    }
    match msg {
        // LOWORD(wParam) == WA_INACTIVE (0) is the only inactive state.
        WM_ACTIVATE => Some(LifecycleEvent::BarActivate {
            hwnd,
            active: (wparam & 0xFFFF) != 0,
        }),
        WM_WINDOWPOSCHANGED => Some(LifecycleEvent::BarWindowPosChanged { hwnd }),
        _ => None,
    }
}

fn classify_appbar_notification(wparam: usize, lparam: isize) -> Option<LifecycleEvent> {
    match wparam {
        ABN_STATECHANGE => Some(LifecycleEvent::AppBarStateChange),
        ABN_POSCHANGED => Some(LifecycleEvent::AppBarPosChanged),
        ABN_FULLSCREENAPP => Some(LifecycleEvent::AppBarFullscreen(lparam != 0)),
        ABN_WINDOWARRANGE => Some(LifecycleEvent::AppBarWindowArrange),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const IDS: MessageIds = MessageIds {
        taskbar_created: 0xC111,
        appbar_callback: 0xC222,
    };

    #[test]
    fn appbar_callback_codes_map_to_events() {
        assert_eq!(
            classify(&IDS, 0xC222, 0, 0),
            Some(LifecycleEvent::AppBarStateChange)
        );
        assert_eq!(
            classify(&IDS, 0xC222, 1, 0),
            Some(LifecycleEvent::AppBarPosChanged)
        );
        assert_eq!(
            classify(&IDS, 0xC222, 2, 1),
            Some(LifecycleEvent::AppBarFullscreen(true))
        );
        assert_eq!(
            classify(&IDS, 0xC222, 2, 0),
            Some(LifecycleEvent::AppBarFullscreen(false))
        );
        assert_eq!(
            classify(&IDS, 0xC222, 3, 0),
            Some(LifecycleEvent::AppBarWindowArrange)
        );
        assert_eq!(classify(&IDS, 0xC222, 99, 0), None);
    }

    #[test]
    fn unregistered_message_ids_never_match() {
        let none = MessageIds::default();
        assert_eq!(classify(&none, 0, 1, 0), None);
        assert_eq!(classify(&none, 0xC111, 0, 0), None);
    }

    #[test]
    fn taskbar_created_and_display_messages() {
        assert_eq!(
            classify(&IDS, 0xC111, 0, 0),
            Some(LifecycleEvent::TaskbarCreated)
        );
        assert_eq!(
            classify(&IDS, WM_DISPLAYCHANGE, 32, 0),
            Some(LifecycleEvent::DisplayChange)
        );
        assert_eq!(
            classify(&IDS, WM_DPICHANGED, 0, 0),
            Some(LifecycleEvent::DpiChanged)
        );
    }

    #[test]
    fn setting_change_only_reacts_to_work_area_and_dpi() {
        assert_eq!(
            classify(&IDS, WM_SETTINGCHANGE, 0x2F, 0),
            Some(LifecycleEvent::WorkAreaChanged)
        );
        assert_eq!(
            classify(&IDS, WM_SETTINGCHANGE, 0x9E, 0),
            Some(LifecycleEvent::DpiChanged)
        );
        // SPI_SETDESKWALLPAPER, theme strings (wParam 0) and friends are noise.
        assert_eq!(classify(&IDS, WM_SETTINGCHANGE, 0x14, 0), None);
        assert_eq!(classify(&IDS, WM_SETTINGCHANGE, 0, 0), None);
    }

    #[test]
    fn session_codes_map_to_pause_and_resume_events() {
        let s = |code| classify(&IDS, WM_WTSSESSION_CHANGE, code, 0);
        assert_eq!(s(7), Some(LifecycleEvent::SessionLock));
        assert_eq!(s(8), Some(LifecycleEvent::SessionUnlock));
        assert_eq!(s(2), Some(LifecycleEvent::SessionDisconnect));
        assert_eq!(s(4), Some(LifecycleEvent::SessionDisconnect));
        assert_eq!(s(1), Some(LifecycleEvent::SessionConnect));
        assert_eq!(s(3), Some(LifecycleEvent::SessionConnect));
        assert_eq!(s(5), None, "logon is not a pause/resume signal");
        assert_eq!(s(6), None, "logoff is not a pause/resume signal");
    }

    #[test]
    fn power_codes_map_to_suspend_and_resume() {
        let p = |code| classify(&IDS, WM_POWERBROADCAST, code, 0);
        assert_eq!(p(0x4), Some(LifecycleEvent::Suspend));
        assert_eq!(p(0x12), Some(LifecycleEvent::Resume));
        assert_eq!(p(0x7), Some(LifecycleEvent::Resume));
        assert_eq!(p(0xA), None, "power status change is noise");
    }

    #[test]
    fn end_session_distinguishes_commit_from_veto() {
        assert_eq!(
            classify(&IDS, WM_QUERYENDSESSION, 0, 0),
            Some(LifecycleEvent::QueryEndSession)
        );
        assert_eq!(
            classify(&IDS, WM_ENDSESSION, 1, 0),
            Some(LifecycleEvent::EndSession)
        );
        assert_eq!(
            classify(&IDS, WM_ENDSESSION, 0, 0),
            Some(LifecycleEvent::EndSessionCancelled)
        );
    }

    #[test]
    fn bar_messages_carry_the_bar_handle() {
        assert_eq!(
            classify_bar(&IDS, 77, WM_ACTIVATE, 1, 0),
            Some(LifecycleEvent::BarActivate {
                hwnd: 77,
                active: true
            })
        );
        assert_eq!(
            classify_bar(&IDS, 77, WM_ACTIVATE, 0x0001_0000, 0),
            Some(LifecycleEvent::BarActivate {
                hwnd: 77,
                active: false
            }),
            "the HIWORD minimized flag must not read as activation"
        );
        assert_eq!(
            classify_bar(&IDS, 77, WM_WINDOWPOSCHANGED, 0, 0),
            Some(LifecycleEvent::BarWindowPosChanged { hwnd: 77 })
        );
        assert_eq!(
            classify_bar(&IDS, 77, 0xC222, 2, 1),
            Some(LifecycleEvent::AppBarFullscreen(true))
        );
        assert_eq!(classify_bar(&IDS, 77, WM_DISPLAYCHANGE, 0, 0), None);
    }
}
