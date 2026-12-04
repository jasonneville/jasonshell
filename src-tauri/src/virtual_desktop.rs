//! Virtual desktop awareness (PRD-24): the `virtual-desktops` feed source, the registry watcher that drives it,
//! the per-scan window placement lookup for the taskbar, and the `open_task_view` command.
//!
//! Windows exposes no public change notification for virtual desktops, so the list, the current desktop and the
//! desktop names are read from the per-user registry (`Explorer\VirtualDesktops` and the per-session
//! `Explorer\SessionInfo\<session>\VirtualDesktops` key, where Windows 10 keeps `CurrentVirtualDesktop`). A watcher
//! thread runs only while the top bar subscribes to the topic. The pure part lives in [`model`].

mod model;

#[allow(unused_imports)]
pub(crate) use model::{
    build_snapshot, desktop_index_of, guid_to_string, include_cloaked, parse_desktop_ids,
    VirtualDesktop, VirtualDesktopSnapshot, DWM_CLOAKED_SHELL, MAX_DESKTOP_NAME_CHARS,
};

use crate::ipc::IpcError;

/// Where a taskbar window lives, relative to the current desktop. The default is "on the current desktop", which
/// is what every window reports while the all-desktops setting is off.
#[cfg(windows)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct WindowPlacement {
    pub on_current_desktop: bool,
    /// 1-based position of the window's desktop in the current snapshot; `None` when unknown.
    pub desktop_index: Option<u32>,
}

#[cfg(windows)]
impl Default for WindowPlacement {
    fn default() -> Self {
        Self {
            on_current_desktop: true,
            desktop_index: None,
        }
    }
}

/// The current snapshot of the virtual desktop list (the `virtual-desktops` feed source).
pub(crate) fn snapshot() -> Result<VirtualDesktopSnapshot, String> {
    #[cfg(windows)]
    {
        native::read_snapshot()
    }
    #[cfg(not(windows))]
    {
        Ok(build_snapshot(&[], None, &Default::default()))
    }
}

/// The `virtual-desktops` topic gained its first subscriber: start the registry watcher.
pub(crate) fn start_watcher(app: &tauri::AppHandle) {
    #[cfg(windows)]
    native::start_watcher(app);
    #[cfg(not(windows))]
    let _ = app;
}

/// The `virtual-desktops` topic lost its last subscriber (or the app is exiting): stop the watcher and wait for
/// its thread. The wait is prompt: the watcher blocks on an event that this call signals.
pub(crate) fn stop_watcher() {
    #[cfg(windows)]
    native::stop_watcher();
}

#[cfg(windows)]
pub(crate) use placement::WindowDesktops;

#[cfg(windows)]
mod placement {
    use super::{include_cloaked, native, WindowPlacement, DWM_CLOAKED_SHELL};

    /// Classifies cloaked windows during one taskbar scan. COM and the desktop snapshot are only touched when the
    /// all-desktops setting is on and a window carries exactly the shell cloak, so a scan with the setting off
    /// behaves exactly as before.
    pub(crate) struct WindowDesktops {
        show_all: bool,
        manager: Option<native::DesktopManager>,
    }

    impl WindowDesktops {
        pub(crate) fn new(show_all: bool) -> Self {
            Self {
                show_all,
                manager: None,
            }
        }

        /// `Some(placement)` when the cloaked `hwnd` stays in the list: the setting is on, the shell cloak is the
        /// only reason, the window is not on the current desktop and its desktop is in the current desktop list.
        /// `None` when the window must stay hidden (a ghost frame of a suspended app has no listed desktop).
        pub(crate) fn include_cloaked(
            &mut self,
            hwnd: windows::Win32::Foundation::HWND,
            cloak_flags: u32,
        ) -> Option<WindowPlacement> {
            if !self.show_all || cloak_flags != DWM_CLOAKED_SHELL {
                return None;
            }
            let manager = self.manager.get_or_insert_with(native::DesktopManager::new);
            let on_current = manager.is_on_current_desktop(hwnd);
            if !include_cloaked(cloak_flags, on_current, self.show_all) {
                return None;
            }
            let desktop_index = manager.desktop_index(hwnd)?;
            Some(WindowPlacement {
                on_current_desktop: false,
                desktop_index: Some(desktop_index),
            })
        }
    }
}

/// Opens Windows Task View (the desktop switcher). Authorized for the top bar only; the target is fixed, never
/// caller-supplied.
#[tauri::command]
#[specta::specta]
pub async fn open_task_view(
    window: tauri::WebviewWindow,
    app_handle: tauri::AppHandle,
) -> Result<(), IpcError> {
    crate::ipc::policy::authorize(&window, "open_task_view")?;
    let admission = crate::graceful_exit::admit_mutation(&app_handle)?;
    (crate::ipc::blocking::run_blocking("open_task_view", move || {
        let _admission = admission;
        launch::open_task_view()
    })
    .await)
        .map_err(IpcError::from)
}

mod launch {
    /// Task View is a shell folder: the shell opens it the same way as the Win+Tab key.
    #[cfg(windows)]
    pub(super) fn open_task_view() -> Result<(), String> {
        use windows::core::{w, PCWSTR};
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

        crate::ipc::workers::run_interactive_blocking("open_task_view", || {
            // SAFETY: both strings are static NUL-terminated literals.
            let result = unsafe {
                ShellExecuteW(
                    Some(HWND::default()),
                    w!("open"),
                    w!("shell:::{3080F90E-D7AD-11D9-BD98-0000947B0257}"),
                    PCWSTR::null(),
                    PCWSTR::null(),
                    SW_SHOWNORMAL,
                )
            };
            let code = result.0 as isize;
            if code <= 32 {
                return Err(format!("opening Task View failed with code {code}"));
            }
            Ok(())
        })
    }

    #[cfg(not(windows))]
    pub(super) fn open_task_view() -> Result<(), String> {
        Err("Task View is only available on Windows".to_string())
    }
}

/// What woke the watcher loop. `Change(owner)` names the one watched key (or test trigger) whose event fired.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Wake {
    Stop,
    Change(usize),
    /// The reopen timeout, taken only while a watched key is missing.
    Timeout,
}

/// What the watcher loop does next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Exit,
    /// Wait out the burst, then re-arm `owner` and publish.
    Debounce(usize),
    /// Retry opening the missing keys; no snapshot, no rescan.
    Reopen,
    /// Re-arm `owner` and publish.
    Publish(usize),
}

fn next_step(wake: Wake) -> Step {
    match wake {
        Wake::Stop => Step::Exit,
        Wake::Change(owner) => Step::Debounce(owner),
        Wake::Timeout => Step::Reopen,
    }
}

/// After the debounce wait: a stop requested meanwhile exits at once, otherwise the change is published.
fn after_debounce(owner: usize, stopped: bool) -> Step {
    if stopped {
        Step::Exit
    } else {
        Step::Publish(owner)
    }
}

#[cfg(windows)]
mod native {
    use super::{
        after_debounce, build_snapshot, desktop_index_of, guid_to_string, next_step,
        parse_desktop_ids, Step, VirtualDesktopSnapshot, Wake,
    };
    use crate::state_feed::{notify, StateTopic};
    use crate::sync_ext::LockExt;
    use std::collections::HashMap;
    use std::sync::Mutex;
    use std::thread::JoinHandle;
    use windows::core::{GUID, PCWSTR};
    use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, WAIT_OBJECT_0, WAIT_TIMEOUT};
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::System::Registry::{
        RegCloseKey, RegGetValueW, RegNotifyChangeKeyValue, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER,
        KEY_NOTIFY, REG_NOTIFY_CHANGE_LAST_SET, REG_NOTIFY_CHANGE_NAME, RRF_RT_REG_BINARY,
        RRF_RT_REG_SZ,
    };
    use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
    use windows::Win32::System::Threading::{
        CreateEventW, GetCurrentProcessId, ResetEvent, SetEvent, WaitForMultipleObjects,
        WaitForSingleObject, INFINITE,
    };
    use windows::Win32::UI::Shell::{IVirtualDesktopManager, VirtualDesktopManager};

    const VIRTUAL_DESKTOPS_KEY: &str =
        r"Software\Microsoft\Windows\CurrentVersion\Explorer\VirtualDesktops";
    const SESSION_INFO_KEY: &str =
        r"Software\Microsoft\Windows\CurrentVersion\Explorer\SessionInfo";
    /// Largest registry value this module reads (a desktop list is 16 bytes per desktop).
    const MAX_VALUE_BYTES: usize = 64 * 1024;
    /// Bursts of registry writes (a desktop switch writes several values) collapse into one snapshot.
    const DEBOUNCE_MS: u32 = 100;
    /// While a watched key does not exist yet (no session key before the first desktop switch) retry opening it.
    const REOPEN_MS: u32 = 5_000;

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(Some(0)).collect()
    }

    /// The per-session key that holds `CurrentVirtualDesktop` on Windows 10.
    fn session_key() -> Option<String> {
        let mut session = 0u32;
        // SAFETY: `session` is a live u32 for the duration of the call.
        unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut session) }.ok()?;
        Some(format!(r"{SESSION_INFO_KEY}\{session}\VirtualDesktops"))
    }

    /// One registry value of `HKCU\<subkey>` as raw bytes; `None` when absent, unreadable or oversize.
    fn read_value(
        subkey: &str,
        name: &str,
        flags: windows::Win32::System::Registry::REG_ROUTINE_FLAGS,
    ) -> Option<Vec<u8>> {
        let subkey = wide(subkey);
        let name = wide(name);
        let mut size = 0u32;
        // SAFETY: NUL-terminated names outlive the call; a null data pointer asks for the size only.
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                PCWSTR(subkey.as_ptr()),
                PCWSTR(name.as_ptr()),
                flags,
                None,
                None,
                Some(&mut size),
            )
        };
        if status.0 != 0 || size == 0 || size as usize > MAX_VALUE_BYTES {
            return None;
        }
        let mut buffer = vec![0u8; size as usize];
        // SAFETY: `buffer` holds `size` bytes; `size` is updated to the bytes written.
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                PCWSTR(subkey.as_ptr()),
                PCWSTR(name.as_ptr()),
                flags,
                None,
                Some(buffer.as_mut_ptr().cast()),
                Some(&mut size),
            )
        };
        if status.0 != 0 {
            return None;
        }
        buffer.truncate(size as usize);
        Some(buffer)
    }

    fn read_binary(subkey: &str, name: &str) -> Option<Vec<u8>> {
        read_value(subkey, name, RRF_RT_REG_BINARY)
    }

    fn read_text(subkey: &str, name: &str) -> Option<String> {
        let bytes = read_value(subkey, name, RRF_RT_REG_SZ)?;
        let units: Vec<u16> = bytes
            .chunks_exact(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .take_while(|unit| *unit != 0)
            .collect();
        String::from_utf16(&units).ok()
    }

    fn first_guid(bytes: &[u8]) -> Option<[u8; 16]> {
        parse_desktop_ids(bytes).into_iter().next()
    }

    pub(super) fn read_snapshot() -> Result<VirtualDesktopSnapshot, String> {
        let session = session_key();
        let ids_bytes = read_binary(VIRTUAL_DESKTOPS_KEY, "VirtualDesktopIDs")
            .or_else(|| {
                session
                    .as_deref()
                    .and_then(|key| read_binary(key, "VirtualDesktopIDs"))
            })
            .unwrap_or_default();
        let ids = parse_desktop_ids(&ids_bytes);
        // Windows 10 keeps the current desktop in the session key; newer builds in the shared one.
        let current = session
            .as_deref()
            .and_then(|key| read_binary(key, "CurrentVirtualDesktop"))
            .and_then(|bytes| first_guid(&bytes))
            .or_else(|| {
                read_binary(VIRTUAL_DESKTOPS_KEY, "CurrentVirtualDesktop")
                    .and_then(|bytes| first_guid(&bytes))
            });
        let names: HashMap<String, String> = ids
            .iter()
            .filter_map(|id| {
                let id = guid_to_string(*id);
                let key = format!(r"{VIRTUAL_DESKTOPS_KEY}\Desktops\{id}");
                read_text(&key, "Name").map(|name| (id, name))
            })
            .collect();
        Ok(build_snapshot(&ids, current, &names))
    }

    fn guid_bytes(guid: &GUID) -> [u8; 16] {
        let mut bytes = [0u8; 16];
        bytes[0..4].copy_from_slice(&guid.data1.to_le_bytes());
        bytes[4..6].copy_from_slice(&guid.data2.to_le_bytes());
        bytes[6..8].copy_from_slice(&guid.data3.to_le_bytes());
        bytes[8..16].copy_from_slice(&guid.data4);
        bytes
    }

    // ------------------------------------------------------------------ per-scan window lookups

    /// Balances a successful `CoInitializeEx` on the thread that made it.
    struct ComGuard(bool);
    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.0 {
                // SAFETY: matches the successful CoInitializeEx on this same thread.
                unsafe { CoUninitialize() };
            }
        }
    }

    /// `IVirtualDesktopManager` created once per scan, plus the lazily read desktop list. Created and dropped on the
    /// scanning thread (the interface is apartment-bound, so it is never stored).
    pub(super) struct DesktopManager {
        // Field order is drop order: release the interface before leaving the apartment.
        manager: Option<IVirtualDesktopManager>,
        snapshot: Option<VirtualDesktopSnapshot>,
        _com: ComGuard,
    }

    impl DesktopManager {
        pub(super) fn new() -> Self {
            // S_OK / S_FALSE both need a matching CoUninitialize; RPC_E_CHANGED_MODE means the thread already has an
            // apartment that COM calls can use, and must not be uninitialized by us.
            // SAFETY: plain per-thread initialisation.
            let initialized = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
            // SAFETY: the class and interface are the documented ones.
            let manager =
                unsafe { CoCreateInstance(&VirtualDesktopManager, None, CLSCTX_ALL) }.ok();
            Self {
                manager,
                snapshot: None,
                _com: ComGuard(initialized),
            }
        }

        /// `None` when the shell cannot tell (stays hidden).
        pub(super) fn is_on_current_desktop(&self, hwnd: HWND) -> Option<bool> {
            let manager = self.manager.as_ref()?;
            // SAFETY: `hwnd` is a window handle from this scan; a stale one just fails.
            unsafe { manager.IsWindowOnCurrentVirtualDesktop(hwnd) }
                .ok()
                .map(|on_current| on_current.as_bool())
        }

        /// 1-based desktop position of `hwnd`, `None` when unknown or not in the snapshot.
        pub(super) fn desktop_index(&mut self, hwnd: HWND) -> Option<u32> {
            let manager = self.manager.as_ref()?;
            // SAFETY: as above.
            let guid = unsafe { manager.GetWindowDesktopId(hwnd) }.ok()?;
            let id = guid_to_string(guid_bytes(&guid));
            if self.snapshot.is_none() {
                self.snapshot = read_snapshot().ok();
            }
            desktop_index_of(self.snapshot.as_ref()?, &id)
        }
    }

    // ------------------------------------------------------------------ watcher

    struct Running {
        /// Manual-reset event; set to stop the thread immediately.
        stop_event: isize,
        thread: JoinHandle<()>,
    }

    static RUNNING: Mutex<Option<Running>> = Mutex::new(None);

    fn handle(raw: isize) -> HANDLE {
        HANDLE(raw as *mut core::ffi::c_void)
    }

    pub(super) fn start_watcher(app: &tauri::AppHandle) {
        let app = app.clone();
        start_with(None, move || {
            notify(&app, StateTopic::VirtualDesktops);
            // The taskbar's other-desktop windows change with the current desktop.
            crate::task_windows::request_taskbar_windows_refresh();
        });
    }

    /// Starts the watcher thread; `on_change` runs on it after each debounced registry change. No-op while one runs.
    /// `trigger` is an extra event that counts as a change (tests drive the callback with it).
    fn start_with(trigger: Option<isize>, on_change: impl Fn() + Send + 'static) {
        let mut running = RUNNING.lock_or_recover();
        if running.is_some() {
            return;
        }
        // SAFETY: plain manual-reset event, closed by `stop_watcher` after the thread is joined.
        let Ok(stop_event) = (unsafe { CreateEventW(None, true, false, None) }) else {
            tracing::debug!("virtual desktop watcher could not create its stop event");
            return;
        };
        let raw = stop_event.0 as isize;
        match crate::sync_ext::try_spawn_named("jasonshell-virtual-desktops", move || {
            watch(raw, trigger, on_change);
        }) {
            Ok(thread) => {
                *running = Some(Running {
                    stop_event: raw,
                    thread,
                });
            }
            Err(error) => {
                tracing::debug!(%error, "virtual desktop watcher could not start");
                // SAFETY: the event was created above and never shared.
                let _ = unsafe { CloseHandle(stop_event) };
            }
        }
    }

    /// Stops the watcher and joins its thread. The `RUNNING` lock is released before the join, so an `on_change`
    /// callback that is in flight (it may take feed locks) can never wait on this call.
    pub(super) fn stop_watcher() {
        let taken = RUNNING.lock_or_recover().take();
        let Some(running) = taken else {
            return;
        };
        // SAFETY: the event stays open until after the join below.
        let _ = unsafe { SetEvent(handle(running.stop_event)) };
        let _ = running.thread.join();
        // SAFETY: the only user (the thread) has ended.
        let _ = unsafe { CloseHandle(handle(running.stop_event)) };
    }

    /// An open registry key being watched.
    struct WatchedKey(HKEY);
    impl Drop for WatchedKey {
        fn drop(&mut self) {
            // SAFETY: opened by `open_key`, closed once.
            let _ = unsafe { RegCloseKey(self.0) };
        }
    }

    fn open_key(subkey: &str) -> Option<WatchedKey> {
        let subkey = wide(subkey);
        let mut key = HKEY::default();
        // SAFETY: NUL-terminated name; `key` receives the opened handle.
        let status = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(subkey.as_ptr()),
                None,
                KEY_NOTIFY,
                &mut key,
            )
        };
        (status.0 == 0).then_some(WatchedKey(key))
    }

    fn arm(key: &WatchedKey, event: HANDLE) -> bool {
        // SAFETY: both handles are live; asynchronous mode signals `event` on the next change in the subtree.
        let status = unsafe {
            RegNotifyChangeKeyValue(
                key.0,
                true,
                REG_NOTIFY_CHANGE_NAME | REG_NOTIFY_CHANGE_LAST_SET,
                Some(event),
                true,
            )
        };
        status.0 == 0
    }

    /// Closes the notify event on every exit path.
    struct OwnedEvent(HANDLE);
    impl Drop for OwnedEvent {
        fn drop(&mut self) {
            // SAFETY: created by the watcher and never shared.
            let _ = unsafe { CloseHandle(self.0) };
        }
    }

    /// One watched registry key with its own auto-reset event, so a change on one key never wakes or re-arms the
    /// other.
    struct Watch {
        path: String,
        key: Option<WatchedKey>,
        event: OwnedEvent,
    }

    impl Watch {
        /// Opens the key when it is missing and arms it. True when the key is open and armed afterwards.
        fn ensure_armed(&mut self) -> bool {
            if self.key.is_none() {
                self.key = open_key(&self.path).filter(|key| arm(key, self.event.0));
            }
            self.key.is_some()
        }

        /// Re-arms after a change. A key that cannot be re-armed (it was deleted) is closed and its event reset, so
        /// a late signal cannot spin the loop; the reopen timeout retries it.
        fn rearm(&mut self) {
            let armed = self.key.as_ref().is_some_and(|key| arm(key, self.event.0));
            if !armed {
                self.key = None;
                // SAFETY: the event is live and owned by this watch.
                let _ = unsafe { ResetEvent(self.event.0) };
            }
        }
    }

    /// Wait position of the optional test trigger among the change events.
    const TRIGGER: usize = usize::MAX;

    fn watch(stop_raw: isize, trigger: Option<isize>, on_change: impl Fn()) {
        let mut paths = vec![VIRTUAL_DESKTOPS_KEY.to_owned()];
        paths.extend(session_key());
        let mut watches = Vec::with_capacity(paths.len());
        for path in paths {
            // SAFETY: plain auto-reset event owned by this watch.
            let Ok(event) = (unsafe { CreateEventW(None, false, false, None) }) else {
                return;
            };
            watches.push(Watch {
                path,
                key: None,
                event: OwnedEvent(event),
            });
        }
        let stop = handle(stop_raw);
        let mut first_pass = true;
        loop {
            // Open only what is missing; keys that are open and armed are left alone.
            let mut opened_later = false;
            let mut any_missing = false;
            for watch in &mut watches {
                let was_open = watch.key.is_some();
                if watch.ensure_armed() {
                    opened_later |= !was_open && !first_pass;
                } else {
                    any_missing = true;
                }
            }
            first_pass = false;
            if opened_later {
                // A key that was missing now exists, so the snapshot may differ: publish once.
                on_change();
            }
            let open: Vec<usize> = (0..watches.len())
                .filter(|index| watches[*index].key.is_some())
                .collect();
            let mut handles = vec![stop];
            let mut owners: Vec<usize> = Vec::new();
            if let Some(trigger) = trigger {
                handles.push(handle(trigger));
                owners.push(TRIGGER);
            }
            handles.extend(open.iter().map(|index| watches[*index].event.0));
            owners.extend(open.iter().copied());
            let timeout = if any_missing { REOPEN_MS } else { INFINITE };
            // SAFETY: every handle is live for the whole loop.
            let waited = unsafe { WaitForMultipleObjects(&handles, false, timeout) };
            let wake = if waited == WAIT_TIMEOUT {
                Wake::Timeout
            } else {
                match waited.0.checked_sub(WAIT_OBJECT_0.0) {
                    Some(0) => Wake::Stop,
                    Some(position) if (position as usize) <= owners.len() => {
                        Wake::Change(owners[position as usize - 1])
                    }
                    // WAIT_FAILED or an abandoned wait: retrying would spin, so the watcher ends.
                    _ => {
                        tracing::warn!(
                            code = waited.0,
                            "virtual desktop watcher wait failed; stopping"
                        );
                        Wake::Stop
                    }
                }
            };
            match next_step(wake) {
                Step::Exit => return,
                Step::Reopen | Step::Publish(_) => {}
                Step::Debounce(owner) => {
                    // Coalesce a burst, then re-arm only the key that fired and publish.
                    // SAFETY: `stop` is live until `stop_watcher` has joined this thread.
                    let stopped =
                        unsafe { WaitForSingleObject(stop, DEBOUNCE_MS) } == WAIT_OBJECT_0;
                    if after_debounce(owner, stopped) == Step::Exit {
                        return;
                    }
                    if let Some(watch) = watches.get_mut(owner) {
                        watch.rearm();
                    }
                    on_change();
                }
            }
        }
    }

    #[cfg(test)]
    pub(super) mod tests {
        use super::*;
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::{mpsc, Arc};
        use std::time::{Duration, Instant};

        /// The watcher is one process-wide thread; these tests must not overlap.
        static SERIAL: Mutex<()> = Mutex::new(());

        #[test]
        fn stop_is_prompt_and_idempotent() {
            let _serial = SERIAL.lock_or_recover();
            start_with(None, || {});
            assert!(RUNNING.lock_or_recover().is_some());
            let began = Instant::now();
            stop_watcher();
            assert!(began.elapsed() < Duration::from_secs(2));
            assert!(RUNNING.lock_or_recover().is_none());
            stop_watcher();
        }

        /// Stop while `on_change` is in flight. The callback takes the `RUNNING` lock (as a feed notify takes the
        /// feed locks) while `stop_watcher` is joining it, so `stop_watcher` must not hold that lock across the
        /// join. A hang is a deadlock; the wait is bounded.
        #[test]
        fn stop_with_a_callback_in_flight_does_not_deadlock() {
            let _serial = SERIAL.lock_or_recover();
            // SAFETY: plain auto-reset event, closed at the end of the test after the watcher is joined.
            let trigger = unsafe { CreateEventW(None, false, false, None) }.expect("event");
            let entered = Arc::new(AtomicBool::new(false));
            let (release_tx, release_rx) = mpsc::channel::<()>();
            let release_rx = Mutex::new(release_rx);
            let flag = entered.clone();
            start_with(Some(trigger.0 as isize), move || {
                flag.store(true, Ordering::SeqCst);
                let _ = release_rx
                    .lock_or_recover()
                    .recv_timeout(Duration::from_secs(5));
                // The lock `stop_watcher` must already have released.
                let _ = RUNNING.lock_or_recover().is_some();
            });
            // SAFETY: the trigger event is live.
            unsafe { SetEvent(trigger) }.expect("trigger");
            let began = Instant::now();
            while !entered.load(Ordering::SeqCst) {
                assert!(
                    began.elapsed() < Duration::from_secs(5),
                    "callback never ran"
                );
                std::thread::sleep(Duration::from_millis(10));
            }
            let (done_tx, done_rx) = mpsc::channel();
            let stopper =
                crate::sync_ext::spawn_named("jasonshell-virtual-desktops-stopper", move || {
                    stop_watcher();
                    let _ = done_tx.send(());
                });
            std::thread::sleep(Duration::from_millis(50));
            let _ = release_tx.send(());
            assert!(
                done_rx.recv_timeout(Duration::from_secs(10)).is_ok(),
                "stop_watcher hung while a callback was in flight"
            );
            let _ = stopper.join();
            // SAFETY: the watcher thread has ended.
            let _ = unsafe { CloseHandle(trigger) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn default_placement_is_the_current_desktop() {
        let placement = WindowPlacement::default();
        assert!(placement.on_current_desktop);
        assert_eq!(placement.desktop_index, None);
    }

    #[test]
    fn a_reopen_timeout_neither_publishes_nor_rescans() {
        assert_eq!(next_step(Wake::Timeout), Step::Reopen);
    }

    #[test]
    fn a_change_on_one_key_debounces_and_re_arms_only_that_key() {
        assert_eq!(next_step(Wake::Change(0)), Step::Debounce(0));
        assert_eq!(next_step(Wake::Change(1)), Step::Debounce(1));
        assert_eq!(after_debounce(1, false), Step::Publish(1));
    }

    #[test]
    fn stop_exits_at_once_and_also_during_the_debounce() {
        assert_eq!(next_step(Wake::Stop), Step::Exit);
        assert_eq!(after_debounce(0, true), Step::Exit);
    }

    #[cfg(windows)]
    #[test]
    fn the_live_registry_snapshot_is_self_consistent() {
        let snapshot = snapshot().expect("registry read never errors");
        assert_eq!(snapshot.count as usize, snapshot.desktops.len());
        if let Some(index) = snapshot.current_index {
            assert!(index >= 1 && index <= snapshot.count);
        }
    }
}
