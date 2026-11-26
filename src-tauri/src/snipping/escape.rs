//! Passive native Escape observation. No key is consumed or renderer-authorized.
use super::diagnostics::{record_callback, CallbackEvent};
use super::diagnostics::{Diagnostics, Event as DiagnosticEvent};
use super::foreground_privilege::foreground_privilege;
use super::native_release::{
    attempt_from_result, pause_between_attempts, release_bounded, ReleaseOutcome,
};
use super::{coordinator::SnipError, runtime::SnipRuntime};
use std::{
    cell::RefCell,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc, Arc, Mutex, Weak,
    },
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::{LPARAM, LRESULT, WPARAM},
    UI::{
        Input::KeyboardAndMouse::{RegisterHotKey, UnregisterHotKey, MOD_NOREPEAT, VK_ESCAPE},
        WindowsAndMessaging::*,
    },
};

/// Thread-owned `RegisterHotKey` id for the Escape fallback. Hotkeys registered with a null window belong to the
/// registering thread, and this id also sits outside the standard (1..=8) and custom (101..=116) ranges.
const ESCAPE_HOTKEY_ID: i32 = 0x7E5C;
/// How often the (25 ms) pump re-evaluates the foreground privilege while no foreground change is seen.
const ESCAPE_PRIVILEGE_REEVALUATION: Duration = Duration::from_millis(100);

/// The Escape hotkey is wanted only while a selection generation is live and the foreground runs above us
/// (where the passive low-level hook is blind and Escape would otherwise never cancel the selection). With the
/// same or an unknown foreground the hook already sees Escape, and we must not take the key on a guess.
/// Generic over `Into<bool>` (true = higher foreground) so the main crate's own privilege enum can be passed.
pub(crate) fn escape_hotkey_wanted(selection_generation: u64, foreground: impl Into<bool>) -> bool {
    selection_generation != 0 && foreground.into()
}

pub(crate) struct EventRouter {
    runtime: Weak<SnipRuntime>,
    stopped: AtomicBool,
    pressed: AtomicBool,
    mailbox: AtomicU64,
    diagnostics: Option<Arc<Diagnostics>>,
    cleanup: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    workers: super::shutdown_workers::WorkerGroup,
}
pub(crate) struct PendingEscape {
    owner: Weak<EventRouter>,
    generation: u64,
}
impl EventRouter {
    pub(crate) fn new(
        runtime: Weak<SnipRuntime>,
        cleanup: impl FnOnce() + Send + 'static,
    ) -> Arc<Self> {
        let diagnostics = runtime
            .upgrade()
            .and_then(|runtime| runtime.coordinator.diagnostics());
        Arc::new(Self {
            runtime,
            diagnostics,
            stopped: AtomicBool::new(false),
            pressed: AtomicBool::new(false),
            mailbox: AtomicU64::new(0),
            cleanup: Mutex::new(Some(Box::new(cleanup))),
            workers: Default::default(),
        })
    }
    fn diagnostic(&self, event: DiagnosticEvent) {
        if let Some(diagnostics) = &self.diagnostics {
            diagnostics.record(event);
        }
    }
    pub(crate) fn route(self: &Arc<Self>, message: u32, key: u32) -> Option<PendingEscape> {
        if key != 0x1b || self.stopped.load(Ordering::Acquire) {
            return None;
        }
        if matches!(message, WM_KEYUP | WM_SYSKEYUP) {
            self.diagnostic(DiagnosticEvent::EscapeUp);
            self.pressed.store(false, Ordering::Release);
            return None;
        }
        if !matches!(message, WM_KEYDOWN | WM_SYSKEYDOWN) {
            return None;
        }
        self.diagnostic(DiagnosticEvent::EscapeDown);
        if self.pressed.swap(true, Ordering::AcqRel) {
            self.diagnostic(DiagnosticEvent::EscapeRepeat);
            return None;
        }
        let runtime = self.runtime.upgrade()?;
        let generation = runtime.coordinator.observed_selection_generation();
        self.diagnostic(DiagnosticEvent::ObservedGeneration(generation));
        if generation == 0 {
            self.diagnostic(DiagnosticEvent::RouteNoGeneration);
            return None;
        }
        self.diagnostic(DiagnosticEvent::RouteAdmitted);
        Some(PendingEscape {
            owner: Arc::downgrade(self),
            generation,
        })
    }
    /// The live selection generation, `0` when none (or the runtime is gone).
    fn live_generation(&self) -> u64 {
        self.runtime.upgrade().map_or(0, |runtime| {
            runtime.coordinator.observed_selection_generation()
        })
    }
    /// `WM_HOTKEY(VK_ESCAPE)` counterpart of `route(WM_KEYDOWN, 0x1b)`. A registered hotkey press is one
    /// `MOD_NOREPEAT` event: no key-up and no `pressed` latch. It captures the same live generation and is
    /// delivered through the same mailbox, so a hook and a hotkey delivery for one generation cancel once.
    pub(crate) fn route_hotkey(self: &Arc<Self>) -> Option<PendingEscape> {
        if self.stopped.load(Ordering::Acquire) {
            return None;
        }
        self.diagnostic(DiagnosticEvent::EscapeDown);
        let runtime = self.runtime.upgrade()?;
        let generation = runtime.coordinator.observed_selection_generation();
        self.diagnostic(DiagnosticEvent::ObservedGeneration(generation));
        if generation == 0 {
            self.diagnostic(DiagnosticEvent::RouteNoGeneration);
            return None;
        }
        self.diagnostic(DiagnosticEvent::RouteAdmitted);
        Some(PendingEscape {
            owner: Arc::downgrade(self),
            generation,
        })
    }
    /// Work lives in the atomic mailbox, not in the wakeup channel. A full
    /// channel already guarantees a wakeup; newer generations replace stale work.
    pub(crate) fn enqueue(self: &Arc<Self>, pending: PendingEscape, wake: &mpsc::SyncSender<()>) {
        if !Weak::ptr_eq(&pending.owner, &Arc::downgrade(self))
            || self.stopped.load(Ordering::Acquire)
        {
            return;
        }
        self.mailbox.fetch_max(pending.generation, Ordering::AcqRel);
        self.diagnostic(DiagnosticEvent::Enqueued);
        let _ = wake.try_send(());
    }
    /// Drain exactly the production mailbox after consuming a wakeup. Delivery
    /// still validates shutdown and the captured generation, never a fresh target.
    pub(crate) fn drain_pending(self: &Arc<Self>) -> bool {
        let generation = self.mailbox.swap(0, Ordering::AcqRel);
        if generation != 0 {
            self.diagnostic(DiagnosticEvent::Drained);
        }
        generation != 0
            && PendingEscape {
                owner: Arc::downgrade(self),
                generation,
            }
            .deliver()
    }
    pub(crate) fn shutdown(&self) {
        if self.stopped.swap(true, Ordering::AcqRel) {
            return;
        }
        if let Ok(mut cleanup) = self.cleanup.lock() {
            if let Some(cleanup) = cleanup.take() {
                cleanup();
            }
        }
        if let Some(diagnostics) = &self.diagnostics {
            diagnostics.shutdown();
        }
    }
    pub(crate) fn stop_and_drain(&self) -> Result<(), String> {
        self.shutdown();
        let workers = self.workers.drain();
        let diagnostics = self
            .diagnostics
            .as_ref()
            .map(|diagnostics| diagnostics.stop_and_drain())
            .unwrap_or(Ok(()));
        workers.and(diagnostics)
    }
}
impl Drop for EventRouter {
    fn drop(&mut self) {
        self.shutdown();
    }
}
impl PendingEscape {
    pub(crate) fn deliver(self) -> bool {
        let Some(owner) = self.owner.upgrade() else {
            return false;
        };
        if owner.stopped.load(Ordering::Acquire) {
            owner.diagnostic(DiagnosticEvent::DeliveryRejected);
            return false;
        }
        let accepted = owner.runtime.upgrade().is_some_and(|runtime| {
            runtime
                .coordinator
                .selection_token(self.generation)
                .is_some_and(|token| {
                    !owner.stopped.load(Ordering::Acquire) && runtime.native_escape(&token, true)
                })
        });
        owner.diagnostic(if accepted {
            DiagnosticEvent::DeliveryAccepted
        } else {
            DiagnosticEvent::DeliveryRejected
        });
        accepted
    }
}
thread_local! { static LISTENER: RefCell<Option<(Weak<EventRouter>, mpsc::SyncSender<()>)>> = const { RefCell::new(None) }; }

/// The live selection generation as seen by this listener thread (`0` when none or when it has no owner).
fn live_listener_generation() -> u64 {
    LISTENER.with(|slot| {
        slot.borrow()
            .as_ref()
            .and_then(|(owner, _)| owner.upgrade())
            .map_or(0, |owner| owner.live_generation())
    })
}

/// Routes one `WM_HOTKEY(VK_ESCAPE)` through the same router/mailbox as the hook's Escape.
fn route_escape_hotkey() {
    LISTENER.with(|slot| {
        if let Some((owner, send)) = slot.borrow().as_ref() {
            if let Some(owner) = owner.upgrade() {
                if let Some(pending) = owner.route_hotkey() {
                    owner.enqueue(pending, send);
                }
            }
        }
    });
}

fn warn_give_up(what: &str, outcome: ReleaseOutcome) {
    if let ReleaseOutcome::GaveUp {
        attempts,
        last_error,
    } = outcome
    {
        tracing::warn!("{what} release gave up after {attempts} attempts (error {last_error})");
    }
}

fn release_hook(hook: HHOOK) {
    let outcome = release_bounded(
        || {
            // SAFETY: `hook` came from SetWindowsHookExW on this thread and is released at most once.
            attempt_from_result(unsafe { UnhookWindowsHookEx(hook) })
        },
        pause_between_attempts,
    );
    warn_give_up("Escape hook", outcome);
}

/// Every native effect the Escape hotkey policy performs, so tests can drive it without real Win32.
/// Production is `Win32EscapeNative`; all calls happen on the listener thread.
pub(crate) trait EscapeNative {
    /// Identity (window handle, process id) of the foreground window.
    fn identity(&mut self) -> (isize, u32);
    /// True when the foreground runs at a higher integrity than this process.
    fn privilege_higher(&mut self) -> bool;
    /// Registers the thread-owned Escape hotkey; false when the OS refused.
    fn register(&mut self) -> bool;
    /// Releases the registration (bounded retries; an already-gone id counts as released).
    fn unregister(&mut self);
    /// Installs a fresh low-level hook, then releases the old one; a failed install keeps the old hook.
    fn refresh_hook(&mut self);
}

/// Production seam: the real Win32 calls. Owns the listener's low-level hook and releases it on drop
/// (so a panic unwinding the listener loop cannot leak it).
struct Win32EscapeNative {
    hook: HHOOK,
}

impl EscapeNative for Win32EscapeNative {
    fn identity(&mut self) -> (isize, u32) {
        // SAFETY: plain query with no arguments.
        let hwnd = unsafe { GetForegroundWindow() };
        let mut pid = 0_u32;
        // SAFETY: `pid` is a valid out-pointer for the call.
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        (hwnd.0 as isize, pid)
    }
    fn privilege_higher(&mut self) -> bool {
        foreground_privilege().into()
    }
    fn register(&mut self) -> bool {
        // SAFETY: registers a thread-owned hotkey (null window) on this listener thread's message queue.
        unsafe { RegisterHotKey(None, ESCAPE_HOTKEY_ID, MOD_NOREPEAT, VK_ESCAPE.0 as u32) }.is_ok()
    }
    fn unregister(&mut self) {
        let outcome = release_bounded(
            || {
                // SAFETY: unregisters the thread-owned id registered by this thread; an id that is already
                // gone classifies as released.
                attempt_from_result(unsafe { UnregisterHotKey(None, ESCAPE_HOTKEY_ID) })
            },
            pause_between_attempts,
        );
        warn_give_up("Escape hotkey", outcome);
    }
    fn refresh_hook(&mut self) {
        // SAFETY: `keyboard` is a valid LL hook procedure for the life of the process.
        match unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard), None, 0) } {
            Ok(fresh) => release_hook(std::mem::replace(&mut self.hook, fresh)),
            Err(error) => {
                tracing::warn!("Escape hook refresh failed; keeping the old hook: {error}")
            }
        }
    }
}

impl Drop for Win32EscapeNative {
    fn drop(&mut self) {
        release_hook(self.hook);
    }
}

/// Owns the Escape `RegisterHotKey` registration on the listener thread. Invariants:
/// - registered only while the selection generation is non-zero and the foreground privilege is higher;
/// - unregistered on the first tick with generation 0, when a re-evaluation finds the privilege gone, and on
///   every exit path (`Drop` runs `shutdown`, including panic unwinding of the listener loop);
/// - the privilege is evaluated only on a foreground change or at least 100 ms after the last evaluation;
/// - a failed registration latches (no retry) until the generation returns to 0;
/// - the hook is refreshed once per 0 -> non-zero generation transition.
pub(crate) struct EscapeHotkeyPolicy<N: EscapeNative> {
    native: N,
    active: bool,
    registered: bool,
    register_failed: bool,
    foreground: Option<(isize, u32)>,
    evaluated_at: Option<Instant>,
}

#[allow(dead_code)]
impl<N: EscapeNative> EscapeHotkeyPolicy<N> {
    pub(crate) fn new(native: N) -> Self {
        Self {
            native,
            active: false,
            registered: false,
            register_failed: false,
            foreground: None,
            evaluated_at: None,
        }
    }
    pub(crate) fn registered(&self) -> bool {
        self.registered
    }
    pub(crate) fn native(&self) -> &N {
        &self.native
    }
    /// One pump tick (about 25 ms) with the live selection `generation` (0 = none).
    pub(crate) fn tick(&mut self, generation: u64, now: Instant) {
        if generation == 0 {
            self.shutdown();
            self.active = false;
            self.register_failed = false;
            self.foreground = None;
            self.evaluated_at = None;
            return;
        }
        if !self.active {
            // A selection just began: a fresh hook first, so one the OS silently dropped cannot leave this
            // selection without Escape.
            self.active = true;
            self.native.refresh_hook();
        }
        let current = self.native.identity();
        let due = self
            .evaluated_at
            .is_none_or(|at| now.saturating_duration_since(at) >= ESCAPE_PRIVILEGE_REEVALUATION);
        if self.foreground == Some(current) && !due {
            return;
        }
        self.foreground = Some(current);
        self.evaluated_at = Some(now);
        let wanted = escape_hotkey_wanted(generation, self.native.privilege_higher());
        match (wanted, self.registered) {
            (true, false) if !self.register_failed => {
                self.registered = self.native.register();
                self.register_failed = !self.registered;
            }
            (false, true) => self.shutdown(),
            _ => {}
        }
    }
    /// Releases the registration if held. Idempotent; also run on drop.
    pub(crate) fn shutdown(&mut self) {
        if self.registered {
            self.registered = false;
            self.native.unregister();
        }
    }
}

impl<N: EscapeNative> Drop for EscapeHotkeyPolicy<N> {
    fn drop(&mut self) {
        self.shutdown();
    }
}
unsafe extern "system" fn keyboard(code: i32, message: WPARAM, data: LPARAM) -> LRESULT {
    if code == 0 && data.0 != 0 {
        // SAFETY: Windows supplies KBDLLHOOKSTRUCT for HC_ACTION for this callback.
        let key = unsafe { (*(data.0 as *const KBDLLHOOKSTRUCT)).vkCode };
        if key == 0x1b {
            match message.0 as u32 {
                WM_KEYDOWN | WM_SYSKEYDOWN => record_callback(CallbackEvent::EscapeDown),
                WM_KEYUP | WM_SYSKEYUP => record_callback(CallbackEvent::EscapeUp),
                _ => {}
            }
            LISTENER.with(|slot| {
                if let Some((owner, send)) = slot.borrow().as_ref() {
                    if let Some(owner) = owner.upgrade() {
                        if let Some(pending) = owner.route(message.0 as u32, key) {
                            owner.enqueue(pending, send);
                        }
                    } else {
                        record_callback(CallbackEvent::OwnerMissing);
                    }
                } else {
                    record_callback(CallbackEvent::TlsMissing);
                }
            });
        }
    }
    // Always forward, including Escape and negative hook codes.
    unsafe { CallNextHookEx(None, code, message, data) }
}
pub(crate) fn install(runtime: Weak<SnipRuntime>) -> Result<Arc<EventRouter>, SnipError> {
    // Consent marker is read once at listener startup, never on an input path.
    if let Some(directory) = std::env::var_os("LOCALAPPDATA")
        .map(|root| std::path::PathBuf::from(root).join("Temp/opencode"))
    {
        if let Some(diagnostics) = Diagnostics::start(&directory) {
            if let Some(runtime) = runtime.upgrade() {
                runtime.coordinator.set_diagnostics(diagnostics);
            }
        }
    }
    let stop = Arc::new(AtomicBool::new(false));
    let stopping = stop.clone();
    let router = EventRouter::new(runtime, move || {
        stopping.store(true, Ordering::Release);
    });
    let weak = Arc::downgrade(&router);
    let delivery_owner = weak.clone();
    let (send, receive) = mpsc::sync_channel::<()>(1);
    let (ready, registered) = mpsc::sync_channel(1);
    let hook_stop = stop.clone();
    let hook_diagnostics = router.diagnostics.clone();
    router
        .workers
        .spawn(move || {
            LISTENER.with(|slot| *slot.borrow_mut() = Some((weak, send)));
            // SAFETY: `keyboard` is a valid LL hook procedure for the life of the process.
            let hook = unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard), None, 0) };
            let Ok(hook) = hook else {
                if let Some(d) = &hook_diagnostics {
                    d.record(DiagnosticEvent::HookInstallFailed);
                }
                let _ = ready.send(false);
                LISTENER.with(|slot| *slot.borrow_mut() = None);
                return;
            };
            if let Some(d) = &hook_diagnostics {
                d.record(DiagnosticEvent::HookRegistered);
            }
            let _ = ready.send(true);
            // Dropping the policy (normal exit or unwinding) unregisters the hotkey, then releases the hook.
            let mut policy = EscapeHotkeyPolicy::new(Win32EscapeNative { hook });
            while !hook_stop.load(Ordering::Acquire) {
                if let Some(d) = &hook_diagnostics {
                    d.record(DiagnosticEvent::PumpTick);
                }
                let mut message = MSG::default();
                while unsafe { PeekMessageW(&mut message, None, 0, 0, PM_REMOVE) }.as_bool() {
                    if message.message == WM_HOTKEY && message.wParam.0 as i32 == ESCAPE_HOTKEY_ID {
                        // Never dispatched: the Escape fallback is routed like the hook's Escape.
                        route_escape_hotkey();
                        continue;
                    }
                    unsafe {
                        let _ = TranslateMessage(&message);
                        DispatchMessageW(&message);
                    }
                }
                let generation = live_listener_generation();
                policy.tick(generation, Instant::now());
                unsafe {
                    let _ = MsgWaitForMultipleObjects(None, false, 25, QS_ALLINPUT);
                }
            }
            drop(policy);
            if let Some(d) = &hook_diagnostics {
                d.record(DiagnosticEvent::HookExit);
            }
            LISTENER.with(|slot| *slot.borrow_mut() = None);
        })
        .map_err(|_| SnipError::Inactive)?;
    if registered.recv_timeout(Duration::from_secs(2)).ok() != Some(true) {
        router.shutdown();
        return Err(SnipError::Inactive);
    }
    let worker_diagnostics = router.diagnostics.clone();
    if router
        .workers
        .spawn(move || {
            while !stop.load(Ordering::Acquire) {
                match receive.recv_timeout(Duration::from_millis(25)) {
                    Ok(()) => {
                        let Some(owner) = delivery_owner.upgrade() else {
                            break;
                        };
                        owner.drain_pending();
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
            }
            if let Some(d) = &worker_diagnostics {
                d.record(DiagnosticEvent::WorkerExit);
            }
        })
        .is_err()
    {
        router.shutdown();
        return Err(SnipError::Inactive);
    }
    Ok(router)
}
