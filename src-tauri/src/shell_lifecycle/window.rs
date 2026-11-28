//! The hidden lifecycle window and the AppBar subclass.
//!
//! Threading decision: the lifecycle window lives on its own dedicated message
//! thread, not on the Tauri/tao main thread.
//! - Broadcast messages (`WM_DISPLAYCHANGE`, `WM_SETTINGCHANGE`, `TaskbarCreated`,
//!   `WM_QUERYENDSESSION`) are delivered with `SendMessageTimeout`; a dedicated
//!   thread answers them even when the UI thread is busy, so a stalled WebView
//!   or a long AppBar call can neither delay a logoff nor be delayed by it.
//! - The window procedure only classifies and posts into a bounded, lock-free
//!   mailbox. It takes no lock and performs no IPC, so there is no
//!   lock-order relationship with the main thread to deadlock on.
//! - The one deliberate exception is `WM_ENDSESSION(TRUE)`: the process may be
//!   terminated as soon as the handler returns, so the procedure waits (bounded
//!   by `END_SESSION_BUDGET`) for the worker's restore to finish. It holds no
//!   lock while waiting.
//!
//! The AppBar protocol delivers `uCallbackMessage` to the registered AppBar
//! window itself (`APPBARDATA.hWnd`), never to a third window, so the two bars
//! are subclassed with `SetWindowSubclass` on the thread that owns them (the
//! main thread). The subclass applies the same rule: classify and post.
//! `ABM_ACTIVATE` / `ABM_WINDOWPOSCHANGED` are forwarded by the worker, because
//! `SHAppBarMessage` is cross-process IPC that a window procedure must not do.

use super::events::{classify, classify_bar, LifecycleEvent, MessageIds};
use super::win::{pcwstr, wide};
use super::worker::Mailbox;
use crate::sync_ext::LockExt;
use std::ffi::c_void;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;
use windows::core::w;
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Power::{
    RegisterSuspendResumeNotification, UnregisterSuspendResumeNotification, HPOWERNOTIFY,
};
use windows::Win32::System::RemoteDesktop::{
    WTSRegisterSessionNotification, WTSUnRegisterSessionNotification,
};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    ChangeWindowMessageFilterEx, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    GetMessageW, GetWindowLongPtrW, PostMessageW, PostQuitMessage, RegisterClassW,
    RegisterWindowMessageW, SetWindowLongPtrW, TranslateMessage, UnregisterClassW, CREATESTRUCTW,
    DEVICE_NOTIFY_WINDOW_HANDLE, GWLP_USERDATA, MSG, MSGFLT_ALLOW, WINDOW_EX_STYLE, WM_CLOSE,
    WM_DESTROY, WM_NCCREATE, WM_NCDESTROY, WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
};

/// `WM_POWERBROADCAST` must be answered TRUE to grant the request.
const WM_POWERBROADCAST: u32 = super::events::WM_POWERBROADCAST;
const NOTIFY_FOR_THIS_SESSION: u32 = 0;
pub const END_SESSION_BUDGET: Duration = Duration::from_millis(2000);

pub fn registered_message_ids() -> MessageIds {
    MessageIds {
        // SAFETY: plain registration of a static, NUL-terminated string.
        taskbar_created: unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) },
        // Must match the `uCallbackMessage` name used by `appbar::new_appbar_data`.
        appbar_callback: unsafe { RegisterWindowMessageW(w!("JasonShell.AppBar")) },
    }
}

/// Lets the window procedure wait for the worker's end-session restore.
pub struct EndSessionLatch {
    done: Mutex<bool>,
    changed: Condvar,
}

impl EndSessionLatch {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            done: Mutex::new(false),
            changed: Condvar::new(),
        })
    }

    pub fn signal(&self) {
        {
            let mut done = self.done.lock_or_recover();
            *done = true;
            self.changed.notify_all();
        }
    }

    pub fn wait(&self, budget: Duration) -> bool {
        let done = self.done.lock_or_recover();
        self.changed
            .wait_timeout_while(done, budget, |done| !*done)
            .map(|(done, _)| *done)
            .unwrap_or(false)
    }
}

struct WindowContext {
    ids: MessageIds,
    mailbox: Arc<Mailbox>,
    latch: Arc<EndSessionLatch>,
}

pub struct LifecycleWindow {
    pub hwnd: isize,
    pub session_notifications: bool,
    pub power_notifications: bool,
    thread: Option<JoinHandle<()>>,
}

struct Ready {
    hwnd: isize,
    session_notifications: bool,
    power_notifications: bool,
}

static CLASS_COUNTER: AtomicU32 = AtomicU32::new(0);

/// Creates the hidden top-level window on a new message thread.
pub fn create(
    mailbox: Arc<Mailbox>,
    latch: Arc<EndSessionLatch>,
) -> Result<LifecycleWindow, String> {
    let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel::<Result<Ready, String>>(1);
    let ids = registered_message_ids();
    let class_name = format!(
        "JasonShell.LifecycleWindow.{}.{}",
        std::process::id(),
        CLASS_COUNTER.fetch_add(1, Ordering::Relaxed)
    );
    let context = Box::new(WindowContext {
        ids,
        mailbox,
        latch,
    });
    let thread = std::thread::Builder::new()
        .name("jasonshell-lifecycle-window".into())
        .spawn(move || window_thread(class_name, context, ready_tx))
        .map_err(|error| format!("lifecycle window thread failed to start: {error}"))?;
    match ready_rx.recv_timeout(Duration::from_secs(5)) {
        Ok(Ok(ready)) => Ok(LifecycleWindow {
            hwnd: ready.hwnd,
            session_notifications: ready.session_notifications,
            power_notifications: ready.power_notifications,
            thread: Some(thread),
        }),
        Ok(Err(error)) => {
            let _ = thread.join();
            Err(error)
        }
        Err(_) => Err("lifecycle window did not initialize".to_string()),
    }
}

impl LifecycleWindow {
    pub fn close(mut self) {
        // SAFETY: posting WM_CLOSE to our own window; failure means it is gone.
        let _ = unsafe {
            PostMessageW(
                Some(HWND(self.hwnd as *mut c_void)),
                WM_CLOSE,
                WPARAM(0),
                LPARAM(0),
            )
        };
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn window_thread(
    class_name: String,
    context: Box<WindowContext>,
    ready: std::sync::mpsc::SyncSender<Result<Ready, String>>,
) {
    let class_wide = wide(&class_name);
    let class = pcwstr(&class_wide);
    // SAFETY: querying the module handle of the running executable.
    let Ok(module) = (unsafe { GetModuleHandleW(None) }) else {
        let _ = ready.send(Err("GetModuleHandleW failed".into()));
        return;
    };
    let window_class = WNDCLASSW {
        lpfnWndProc: Some(lifecycle_proc),
        hInstance: module.into(),
        lpszClassName: class,
        ..Default::default()
    };
    // SAFETY: the class struct and name buffer outlive the call.
    if unsafe { RegisterClassW(&window_class) } == 0 {
        let _ = ready.send(Err("RegisterClassW failed".into()));
        return;
    }
    let taskbar_created = context.ids.taskbar_created;
    let context_ptr = Box::into_raw(context);
    // SAFETY: a top-level (not HWND_MESSAGE) popup tool window that is never
    // shown and never activated. The context pointer is read back in WM_NCCREATE
    // and freed below after the window is gone.
    let created = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0),
            class,
            w!("JasonShell Lifecycle"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(module.into()),
            Some(context_ptr.cast::<c_void>()),
        )
    };
    let hwnd = match created {
        Ok(hwnd) => hwnd,
        Err(error) => {
            // SAFETY: the window was not created, so we still own the context.
            drop(unsafe { Box::from_raw(context_ptr) });
            let _ = unsafe { UnregisterClassW(class, Some(module.into())) };
            let _ = ready.send(Err(format!("CreateWindowExW failed: {error}")));
            return;
        }
    };

    // Explorer is medium integrity; an elevated process must opt in to its broadcast.
    // SAFETY: filter change on our own window.
    let _ = unsafe { ChangeWindowMessageFilterEx(hwnd, taskbar_created, MSGFLT_ALLOW, None) };
    // SAFETY: registration on our own window; undone before it is destroyed.
    let session_notifications =
        unsafe { WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION) }.is_ok();
    // SAFETY: a window recipient registration; undone before the window is destroyed.
    let power_handle: Option<HPOWERNOTIFY> =
        unsafe { RegisterSuspendResumeNotification(HANDLE(hwnd.0), DEVICE_NOTIFY_WINDOW_HANDLE) }
            .ok();
    // Battery Saver changes reach the panel backdrop through the same window (no polling). Not fatal.
    let battery_saver_notification = crate::backdrop::PowerSettingNotification::register(hwnd);

    let _ = ready.send(Ok(Ready {
        hwnd: hwnd.0 as isize,
        session_notifications,
        power_notifications: power_handle.is_some(),
    }));

    let mut message = MSG::default();
    // SAFETY: standard message pump for the window created on this thread.
    while unsafe { GetMessageW(&mut message, None, 0, 0) }.0 > 0 {
        unsafe {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }

    drop(battery_saver_notification);
    if let Some(handle) = power_handle {
        // SAFETY: handle returned by RegisterSuspendResumeNotification.
        let _ = unsafe { UnregisterSuspendResumeNotification(handle) };
    }
    if session_notifications {
        // SAFETY: undoes the registration made above.
        let _ = unsafe { WTSUnRegisterSessionNotification(hwnd) };
    }
    // The window is already destroyed when the loop ends (WM_DESTROY quit it).
    let _ = unsafe { DestroyWindow(hwnd) };
    let _ = unsafe { UnregisterClassW(class, Some(module.into())) };
    // SAFETY: the window (and therefore every use of the pointer) is gone.
    drop(unsafe { Box::from_raw(context_ptr) });
}

unsafe extern "system" fn lifecycle_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == WM_NCCREATE {
        // SAFETY: for WM_NCCREATE lparam points at the CREATESTRUCTW.
        let create = unsafe { &*(lparam.0 as *const CREATESTRUCTW) };
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize) };
        return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) };
    }
    if message == WM_DESTROY {
        unsafe { PostQuitMessage(0) };
        return LRESULT(0);
    }
    let context = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const WindowContext;
    if message == WM_NCDESTROY {
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) };
        return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) };
    }
    // SAFETY: the pointer is the boxed context, alive until after the window is
    // destroyed; it is null before WM_NCCREATE and after WM_NCDESTROY.
    let Some(context) = (unsafe { context.as_ref() }) else {
        return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) };
    };
    // SAFETY: `lparam` is this message's own, which is what the filter's contract asks for.
    if unsafe { crate::backdrop::message_affects_backdrop(message, wparam.0, lparam.0) } {
        // A lock-free flag and an unpark: the procedure still takes no lock and does no IPC.
        crate::backdrop::environment_changed();
    }
    match classify(&context.ids, message, wparam.0, lparam.0) {
        Some(LifecycleEvent::EndSession) => {
            crate::shell_lifecycle::set_session_ending(true);
            context.mailbox.post(LifecycleEvent::EndSession);
            // The session is ending: wait (bounded) for the restore to land.
            context.latch.wait(END_SESSION_BUDGET);
            LRESULT(0)
        }
        Some(LifecycleEvent::QueryEndSession) => {
            crate::shell_lifecycle::set_session_ending(true);
            context.mailbox.post(LifecycleEvent::QueryEndSession);
            LRESULT(1) // never veto a shutdown
        }
        Some(LifecycleEvent::EndSessionCancelled) => {
            crate::shell_lifecycle::set_session_ending(false);
            context.mailbox.post(LifecycleEvent::EndSessionCancelled);
            unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
        }
        Some(event) => {
            context.mailbox.post(event);
            if message == WM_POWERBROADCAST {
                LRESULT(1)
            } else {
                unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
            }
        }
        None if message == WM_POWERBROADCAST => LRESULT(1),
        None => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

// ----------------------------------------------------------- bar subclass

const BAR_SUBCLASS_ID: usize = 0x4A53_4C43; // "JSLC"

struct BarContext {
    ids: MessageIds,
    mailbox: Arc<Mailbox>,
}

/// Subclasses an AppBar window so `uCallbackMessage`, `WM_ACTIVATE` and
/// `WM_WINDOWPOSCHANGED` reach the lifecycle mailbox. Must be called on the
/// thread that owns `hwnd`.
pub fn subclass_bar(hwnd: HWND, mailbox: Arc<Mailbox>) -> Result<(), String> {
    let context = Arc::new(BarContext {
        ids: registered_message_ids(),
        mailbox,
    });
    let raw = Arc::into_raw(context) as usize;
    // SAFETY: `raw` stays valid until WM_NCDESTROY/removal drops it below.
    let installed =
        unsafe { SetWindowSubclass(hwnd, Some(bar_subclass_proc), BAR_SUBCLASS_ID, raw) };
    if installed.as_bool() {
        Ok(())
    } else {
        // SAFETY: installation failed, so the subclass never took ownership.
        drop(unsafe { Arc::from_raw(raw as *const BarContext) });
        Err("SetWindowSubclass failed".to_string())
    }
}

unsafe extern "system" fn bar_subclass_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _subclass_id: usize,
    ref_data: usize,
) -> LRESULT {
    if message == WM_NCDESTROY {
        // SAFETY: balances the Arc::into_raw in subclass_bar; the subclass is
        // removed first so no later message can see the freed context.
        unsafe {
            let _ = RemoveWindowSubclass(hwnd, Some(bar_subclass_proc), BAR_SUBCLASS_ID);
            drop(Arc::from_raw(ref_data as *const BarContext));
        }
        return unsafe { DefSubclassProc(hwnd, message, wparam, lparam) };
    }
    // SAFETY: ref_data is the live Arc<BarContext> installed by subclass_bar.
    let context = unsafe { &*(ref_data as *const BarContext) };
    if let Some(event) = classify_bar(&context.ids, hwnd.0 as isize, message, wparam.0, lparam.0) {
        context.mailbox.post(event);
    }
    unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell_lifecycle::events::{
        WM_DISPLAYCHANGE, WM_DPICHANGED, WM_ENDSESSION, WM_QUERYENDSESSION, WM_SETTINGCHANGE,
        WM_WTSSESSION_CHANGE,
    };
    use std::sync::mpsc::Receiver;
    use std::time::Instant;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindowLongPtrW, IsWindowVisible, SendMessageW, GWL_EXSTYLE, GWL_STYLE, WS_CHILD,
        WS_VISIBLE,
    };

    struct Fixture {
        window: Option<LifecycleWindow>,
        rx: Receiver<LifecycleEvent>,
        latch: Arc<EndSessionLatch>,
        ids: MessageIds,
    }

    fn fixture() -> Fixture {
        let (mailbox, rx) = Mailbox::channel();
        let latch = EndSessionLatch::new();
        let window = create(mailbox, Arc::clone(&latch)).expect("window");
        Fixture {
            window: Some(window),
            rx,
            latch,
            ids: registered_message_ids(),
        }
    }

    impl Fixture {
        fn hwnd(&self) -> HWND {
            HWND(self.window.as_ref().unwrap().hwnd as *mut c_void)
        }

        fn post(&self, message: u32, wparam: usize, lparam: isize) {
            // Some system messages cannot be posted; a synchronous send to our
            // own hidden window (answered on its own thread) is equivalent.
            // SAFETY: sending to our own hidden test window.
            unsafe {
                SendMessageW(
                    self.hwnd(),
                    message,
                    Some(WPARAM(wparam)),
                    Some(LPARAM(lparam)),
                )
            };
        }

        fn next(&self) -> LifecycleEvent {
            self.rx
                .recv_timeout(Duration::from_secs(3))
                .expect("event within 3 s")
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            if let Some(window) = self.window.take() {
                window.close();
            }
        }
    }

    #[test]
    fn window_is_a_hidden_top_level_tool_window_that_is_never_shown() {
        let fixture = fixture();
        let hwnd = fixture.hwnd();
        // SAFETY: read-only queries on our own window.
        let (visible, style, ex_style) = unsafe {
            (
                IsWindowVisible(hwnd).as_bool(),
                GetWindowLongPtrW(hwnd, GWL_STYLE) as u32,
                GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32,
            )
        };
        assert!(!visible);
        assert_eq!(style & WS_VISIBLE.0, 0);
        assert_eq!(style & WS_CHILD.0, 0, "top level, not a child");
        assert_ne!(ex_style & WS_EX_TOOLWINDOW.0, 0);
        assert_ne!(ex_style & WS_EX_NOACTIVATE.0, 0);
        // HWND_MESSAGE windows cannot receive broadcasts; ours must have no
        // message-only parent.
        // SAFETY: read-only query.
        let parent = unsafe { windows::Win32::UI::WindowsAndMessaging::GetParent(hwnd) };
        assert!(parent.is_err() || parent.unwrap().0.is_null());
    }

    #[test]
    fn posted_system_messages_are_classified_into_events_in_order() {
        let fixture = fixture();
        fixture.post(WM_DISPLAYCHANGE, 32, 0);
        // WM_DPICHANGED carries a RECT pointer that must be valid across threads.
        let suggested = windows::Win32::Foundation::RECT::default();
        fixture.post(WM_DPICHANGED, 0, &suggested as *const _ as isize);
        fixture.post(WM_SETTINGCHANGE, 0x2F, 0);
        fixture.post(WM_SETTINGCHANGE, 0x14, 0); // wallpaper: ignored
        fixture.post(WM_WTSSESSION_CHANGE, 7, 0);
        fixture.post(WM_WTSSESSION_CHANGE, 8, 0);
        fixture.post(WM_POWERBROADCAST, 0x4, 0);
        fixture.post(WM_POWERBROADCAST, 0x12, 0);
        fixture.post(fixture.ids.taskbar_created, 0, 0);
        fixture.post(fixture.ids.appbar_callback, 2, 1);
        let expected = [
            LifecycleEvent::DisplayChange,
            LifecycleEvent::DpiChanged,
            LifecycleEvent::WorkAreaChanged,
            LifecycleEvent::SessionLock,
            LifecycleEvent::SessionUnlock,
            LifecycleEvent::Suspend,
            LifecycleEvent::Resume,
            LifecycleEvent::TaskbarCreated,
            LifecycleEvent::AppBarFullscreen(true),
        ];
        for event in expected {
            assert_eq!(fixture.next(), event);
        }
        assert!(fixture.rx.recv_timeout(Duration::from_millis(100)).is_err());
    }

    #[test]
    fn query_end_session_is_answered_true_and_never_vetoes() {
        let fixture = fixture();
        // SAFETY: synchronous send to our own window (answered on its own thread).
        let answer = unsafe {
            SendMessageW(
                fixture.hwnd(),
                WM_QUERYENDSESSION,
                Some(WPARAM(0)),
                Some(LPARAM(0)),
            )
        };
        assert_eq!(answer.0, 1);
        assert_eq!(fixture.next(), LifecycleEvent::QueryEndSession);
    }

    #[test]
    fn end_session_waits_for_the_worker_latch_within_budget() {
        let fixture = fixture();
        let raw_hwnd = fixture.hwnd().0 as isize;
        let sender = std::thread::spawn(move || {
            let hwnd = HWND(raw_hwnd as *mut c_void);
            let started = Instant::now();
            // SAFETY: synchronous send to the hidden test window; it does not end the session.
            unsafe { SendMessageW(hwnd, WM_ENDSESSION, Some(WPARAM(1)), Some(LPARAM(0))) };
            started.elapsed()
        });
        assert_eq!(fixture.next(), LifecycleEvent::EndSession);
        std::thread::sleep(Duration::from_millis(150));
        fixture.latch.signal();
        let waited = sender.join().unwrap();
        assert!(
            waited >= Duration::from_millis(100),
            "must block until signaled: {waited:?}"
        );
        assert!(
            waited < END_SESSION_BUDGET,
            "released by the latch, not the timeout"
        );
    }

    #[test]
    fn end_session_cancelled_does_not_block() {
        let fixture = fixture();
        let started = Instant::now();
        // SAFETY: synchronous send to the hidden test window.
        unsafe {
            SendMessageW(
                fixture.hwnd(),
                WM_ENDSESSION,
                Some(WPARAM(0)),
                Some(LPARAM(0)),
            )
        };
        assert!(started.elapsed() < Duration::from_millis(500));
        assert_eq!(fixture.next(), LifecycleEvent::EndSessionCancelled);
    }

    #[test]
    fn latch_times_out_when_never_signaled() {
        let latch = EndSessionLatch::new();
        let started = Instant::now();
        assert!(!latch.wait(Duration::from_millis(80)));
        assert!(started.elapsed() >= Duration::from_millis(60));
        latch.signal();
        assert!(latch.wait(Duration::from_millis(1)));
    }

    #[test]
    fn full_mailbox_never_blocks_the_window_procedure() {
        let fixture = fixture();
        let started = Instant::now();
        for _ in 0..(crate::shell_lifecycle::worker::QUEUE_CAPACITY * 3) {
            // SAFETY: synchronous sends to our own window; each returns immediately.
            unsafe {
                SendMessageW(
                    fixture.hwnd(),
                    WM_DISPLAYCHANGE,
                    Some(WPARAM(32)),
                    Some(LPARAM(0)),
                )
            };
        }
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn bar_subclass_forwards_appbar_activate_and_position_messages_and_cleans_up() {
        use windows::Win32::UI::WindowsAndMessaging::{
            SetWindowPos, SWP_NOACTIVATE, SWP_NOZORDER, WM_ACTIVATE,
        };
        // A hidden STATIC window on this thread plays the AppBar (the subclass
        // must be installed from the owning thread). No AppBar is registered.
        let (mailbox, rx) = Mailbox::channel();
        // SAFETY: creates and later destroys a hidden window owned by this thread.
        let bar = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                w!("lifecycle-test-bar"),
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                None,
                None,
            )
        }
        .expect("bar stand-in");
        subclass_bar(bar, Arc::clone(&mailbox)).expect("subclass");
        assert_eq!(
            Arc::strong_count(&mailbox),
            2,
            "the subclass holds one reference"
        );

        let ids = registered_message_ids();
        // SAFETY: same-thread sends/moves on our own hidden window.
        unsafe {
            SendMessageW(bar, WM_ACTIVATE, Some(WPARAM(1)), Some(LPARAM(0)));
            SendMessageW(bar, ids.appbar_callback, Some(WPARAM(2)), Some(LPARAM(1)));
            SendMessageW(bar, ids.appbar_callback, Some(WPARAM(1)), Some(LPARAM(0)));
            SetWindowPos(bar, None, 5, 5, 10, 10, SWP_NOACTIVATE | SWP_NOZORDER).expect("move");
        }
        let hwnd = bar.0 as isize;
        let events: Vec<_> = rx.try_iter().collect();
        assert!(events.contains(&LifecycleEvent::BarActivate { hwnd, active: true }));
        assert!(events.contains(&LifecycleEvent::AppBarFullscreen(true)));
        assert!(events.contains(&LifecycleEvent::AppBarPosChanged));
        assert!(events.contains(&LifecycleEvent::BarWindowPosChanged { hwnd }));

        // SAFETY: destroying the window runs WM_NCDESTROY, which removes the
        // subclass and releases its context.
        unsafe { DestroyWindow(bar) }.expect("destroy");
        assert_eq!(Arc::strong_count(&mailbox), 1, "subclass context released");
    }

    #[test]
    fn callback_message_name_matches_the_appbar_registration() {
        // new_appbar_data registers the same name; both must resolve to one id.
        let ids = registered_message_ids();
        // SAFETY: plain registration of a static string.
        let again = unsafe { RegisterWindowMessageW(w!("JasonShell.AppBar")) };
        assert_eq!(ids.appbar_callback, again);
        assert_ne!(ids.appbar_callback, 0);
        assert_ne!(ids.taskbar_created, 0);
    }
}
