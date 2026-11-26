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
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
        mpsc, Arc, Mutex, Weak,
    },
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::{LPARAM, LRESULT, WPARAM},
    System::Threading::{GetCurrentThreadId, INFINITE},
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

/// Production listener: starts hook-free; the hook is acquired per snip generation.
pub(crate) fn install(runtime: Weak<SnipRuntime>) -> Result<Arc<EventRouter>, SnipError> {
    install_with(runtime, Box::new(Win32HookApi))
}

pub(crate) struct EventRouter {
    runtime: Weak<SnipRuntime>,
    stopped: AtomicBool,
    pressed: AtomicBool,
    mailbox: AtomicU64,
    diagnostics: Option<Arc<Diagnostics>>,
    cleanup: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    workers: super::shutdown_workers::WorkerGroup,
    /// Channel to the listener thread, the only thread that ever touches the hook. Locked only to clone.
    hook_commands: Mutex<Option<mpsc::Sender<HookCommand>>>,
    /// Listener thread id, used to wake its message pump after a command.
    hook_thread: AtomicU32,
    /// True while the listener holds a live hook handle.
    hook_live: Arc<AtomicBool>,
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
            hook_commands: Mutex::new(None),
            hook_thread: AtomicU32::new(0),
            hook_live: Arc::new(AtomicBool::new(false)),
        })
    }
    /// True while the listener holds a live low-level hook.
    pub(crate) fn hook_installed(&self) -> bool {
        self.hook_live.load(Ordering::Acquire)
    }
    fn hook_sender(&self) -> Option<mpsc::Sender<HookCommand>> {
        self.hook_commands.lock().ok()?.clone()
    }
    fn wake_listener(&self) {
        let thread = self.hook_thread.load(Ordering::Acquire);
        if thread != 0 {
            // SAFETY: posting a null message to a thread id; failure only delays the 25 ms pump.
            let _ = unsafe { PostThreadMessageW(thread, WM_NULL, WPARAM(0), LPARAM(0)) };
        }
    }
    /// Installs the hook for `generation` on the listener thread and returns once it is live (bounded wait).
    /// The latest acquiring generation owns the hook. Never holds a lock across the round trip.
    pub(crate) fn acquire_hook(&self, generation: u64) -> Result<(), SnipError> {
        if self.stopped.load(Ordering::Acquire) {
            return Err(SnipError::Inactive);
        }
        let sender = self.hook_sender().ok_or(SnipError::Inactive)?;
        let (reply, answer) = mpsc::sync_channel(1);
        sender
            .send(HookCommand::Acquire(generation, reply))
            .map_err(|_| SnipError::Inactive)?;
        self.wake_listener();
        match answer.recv_timeout(HOOK_ACQUIRE_TIMEOUT) {
            Ok(result) => result,
            Err(_) => {
                // The listener may still install later: queue the matching release behind the acquire.
                let _ = sender.send(HookCommand::Release(generation));
                self.wake_listener();
                Err(SnipError::Inactive)
            }
        }
    }
    /// Generation-owned asynchronous release: a stale, duplicate or unknown generation is a no-op.
    pub(crate) fn release_hook(&self, generation: u64) {
        if let Some(sender) = self.hook_sender() {
            if sender.send(HookCommand::Release(generation)).is_ok() {
                self.wake_listener();
            }
        }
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
        // The idle listener sleeps without a timeout: wake it so it sees the stop flag.
        self.wake_listener();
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

/// The single low-level keyboard hook seam. Every call happens on the listener thread (the hook's message
/// pump), so the production hook is created and removed on the thread that dispatches its callbacks.
pub(crate) trait HookApi: Send + 'static {
    /// Installs the hook; `Err` carries the OS error code.
    fn install(&mut self) -> Result<isize, u32>;
    /// Removes a hook previously returned by `install`.
    fn uninstall(&mut self, handle: isize);
}

/// Production hook API: the real Win32 install and bounded removal.
struct Win32HookApi;

impl HookApi for Win32HookApi {
    fn install(&mut self) -> Result<isize, u32> {
        // SAFETY: `keyboard` is a valid LL hook procedure for the life of the process.
        unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard), None, 0) }
            .map(|hook| hook.0 as isize)
            .map_err(|error| error.code().0 as u32)
    }
    fn uninstall(&mut self, handle: isize) {
        let hook = HHOOK(handle as *mut std::ffi::c_void);
        let outcome = release_bounded(
            || {
                // SAFETY: `hook` came from `install` on this thread and is released at most once.
                attempt_from_result(unsafe { UnhookWindowsHookEx(hook) })
            },
            pause_between_attempts,
        );
        warn_give_up("Escape hook", outcome);
    }
}

/// Bounded wait for the listener to confirm a hook install at snip start.
const HOOK_ACQUIRE_TIMEOUT: Duration = Duration::from_secs(2);

enum HookCommand {
    Acquire(u64, mpsc::SyncSender<Result<(), SnipError>>),
    Release(u64),
}

/// Listener-owned hook state: at most one live handle, owned by the latest acquiring generation.
struct HookSlot {
    api: Box<dyn HookApi>,
    handle: Option<isize>,
    owner: u64,
    live: Arc<AtomicBool>,
    diagnostics: Option<Arc<Diagnostics>>,
}

impl HookSlot {
    fn acquire(&mut self, generation: u64) -> Result<(), SnipError> {
        if self.handle.is_some() {
            self.owner = generation;
            return Ok(());
        }
        match self.api.install() {
            Ok(handle) => {
                self.handle = Some(handle);
                self.owner = generation;
                self.live.store(true, Ordering::Release);
                if let Some(d) = &self.diagnostics {
                    d.record(DiagnosticEvent::HookRegistered);
                }
                Ok(())
            }
            Err(_) => {
                if let Some(d) = &self.diagnostics {
                    d.record(DiagnosticEvent::HookInstallFailed);
                }
                Err(SnipError::Inactive)
            }
        }
    }
    /// Generation-owned: only the generation that last acquired the hook can remove it.
    fn release(&mut self, generation: u64) {
        if self.handle.is_some() && self.owner == generation {
            self.release_all();
        }
    }
    fn release_all(&mut self) {
        if let Some(handle) = self.handle.take() {
            self.owner = 0;
            self.api.uninstall(handle);
            self.live.store(false, Ordering::Release);
            if let Some(d) = &self.diagnostics {
                d.record(DiagnosticEvent::HookReleased);
            }
        }
    }
    fn handle_command(&mut self, command: HookCommand) {
        match command {
            HookCommand::Acquire(generation, reply) => {
                let _ = reply.send(self.acquire(generation));
            }
            HookCommand::Release(generation) => self.release(generation),
        }
    }
}

impl Drop for HookSlot {
    fn drop(&mut self) {
        self.release_all();
    }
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
}

/// Production seam: the real Win32 hotkey and foreground calls. The keyboard hook is owned by `HookSlot`.
struct Win32EscapeNative;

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
}

/// Owns the Escape `RegisterHotKey` registration on the listener thread. Invariants:
/// - registered only while the selection generation is non-zero and the foreground privilege is higher;
/// - unregistered on the first tick with generation 0, when a re-evaluation finds the privilege gone, and on
///   every exit path (`Drop` runs `shutdown`, including panic unwinding of the listener loop);
/// - the privilege is evaluated only on a foreground change or at least 100 ms after the last evaluation;
/// - a failed registration latches (no retry) until the generation returns to 0.
///
/// The low-level hook is not managed here: it is acquired per snip generation (see `EventRouter::acquire_hook`).
pub(crate) struct EscapeHotkeyPolicy<N: EscapeNative> {
    native: N,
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
            self.register_failed = false;
            self.foreground = None;
            self.evaluated_at = None;
            return;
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
/// Starts the listener thread (message pump, hotkey fallback, delivery worker) without any keyboard hook.
pub(crate) fn install_with(
    runtime: Weak<SnipRuntime>,
    api: Box<dyn HookApi>,
) -> Result<Arc<EventRouter>, SnipError> {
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
    let (ready, started) = mpsc::sync_channel::<()>(1);
    let (commands_tx, commands) = mpsc::channel::<HookCommand>();
    if let Ok(mut slot) = router.hook_commands.lock() {
        *slot = Some(commands_tx);
    }
    let hook_stop = stop.clone();
    let hook_diagnostics = router.diagnostics.clone();
    let hook_live = router.hook_live.clone();
    let runtime_owner = router.runtime.clone();
    let router_for_thread = Arc::downgrade(&router);
    router
        .workers
        .spawn(move || {
            LISTENER.with(|slot| *slot.borrow_mut() = Some((weak, send)));
            // Create this thread's message queue before announcing its id, so wake-up posts cannot be lost.
            let mut message = MSG::default();
            let _ = unsafe { PeekMessageW(&mut message, None, WM_USER, WM_USER, PM_NOREMOVE) };
            if let Some(owner) = router_for_thread.upgrade() {
                // SAFETY: plain query with no arguments.
                owner
                    .hook_thread
                    .store(unsafe { GetCurrentThreadId() }, Ordering::Release);
            }
            let _ = ready.send(());
            // Dropping the policy (normal exit or unwinding) unregisters the hotkey; dropping the slot removes
            // any live hook on this same thread.
            let mut slot = HookSlot {
                api,
                handle: None,
                owner: 0,
                live: hook_live,
                diagnostics: hook_diagnostics.clone(),
            };
            let mut policy = EscapeHotkeyPolicy::new(Win32EscapeNative);
            while !hook_stop.load(Ordering::Acquire) {
                if let Some(d) = &hook_diagnostics {
                    d.record(DiagnosticEvent::PumpTick);
                }
                while let Ok(command) = commands.try_recv() {
                    slot.handle_command(command);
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
                // The runtime names the generation that last acquired the hook once no snip is active; the
                // owner check inside `release` keeps a newer generation's hook safe.
                if slot.handle.is_some() {
                    if let Some(epoch) = runtime_owner
                        .upgrade()
                        .and_then(|runtime| runtime.idle_hook_epoch())
                    {
                        slot.release(epoch);
                    }
                }
                let generation = live_listener_generation();
                policy.tick(generation, Instant::now());
                // Poll at 25 ms only while a snip needs it (hook live or hotkey still registered); otherwise
                // sleep until a posted message (command, shutdown wake, input) arrives.
                //
                // Lost-wakeup invariant: a sender stores its command / the stop flag FIRST and posts WM_NULL
                // SECOND. A post consumed by the Peek loop above therefore happened after its command was
                // queued, so the re-check below (after the last Peek, before waiting) sees it. A post landing
                // after the last Peek sets the queue's wake bit, so the wait returns at once.
                let mut pending = hook_stop.load(Ordering::Acquire);
                while let Ok(command) = commands.try_recv() {
                    slot.handle_command(command);
                    pending = true;
                }
                if pending {
                    continue;
                }
                let wait = if slot.handle.is_some() || policy.registered() {
                    25
                } else {
                    INFINITE
                };
                unsafe {
                    let _ = MsgWaitForMultipleObjects(None, false, wait, QS_ALLINPUT);
                }
            }
            drop(policy);
            drop(slot);
            if let Some(d) = &hook_diagnostics {
                d.record(DiagnosticEvent::HookExit);
            }
            LISTENER.with(|slot| *slot.borrow_mut() = None);
        })
        .map_err(|_| SnipError::Inactive)?;
    if started.recv_timeout(Duration::from_secs(2)).is_err() {
        router.shutdown();
        return Err(SnipError::Inactive);
    }
    let worker_diagnostics = router.diagnostics.clone();
    if router
        .workers
        .spawn(move || {
            while !stop.load(Ordering::Acquire) {
                // Blocks until an Escape wakeup; the listener dropping its sender on exit ends the wait.
                match receive.recv() {
                    Ok(()) => {
                        let Some(owner) = delivery_owner.upgrade() else {
                            break;
                        };
                        owner.drain_pending();
                    }
                    Err(_) => break,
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
