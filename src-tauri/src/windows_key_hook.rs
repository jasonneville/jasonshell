use crate::custom_hotkeys::{
    capture_action_name, native_id, slot_for_native_id, CustomHotkey, HotkeyOs, Plan, Slot,
    SlotFailure,
};
use crate::settings::{MissingHotkeys, StandardHotkeySettings};

#[cfg(windows)]
use crate::foreground_privilege::{foreground_privilege, ForegroundPrivilege};
#[cfg(windows)]
use crate::native_release::{
    attempt_from_result, pause_between_attempts, release_bounded, ReleaseAttempt, ReleaseOutcome,
};
#[cfg(windows)]
use std::sync::{mpsc, Mutex, OnceLock};
#[cfg(windows)]
use std::thread::{self, JoinHandle};
#[cfg(windows)]
use std::{
    cell::RefCell,
    sync::{
        atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, Ordering},
        Arc,
    },
};
#[cfg(windows)]
use tauri::{AppHandle, Emitter};
#[cfg(windows)]
use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
#[cfg(windows)]
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
#[cfg(windows)]
use windows::Win32::System::SystemInformation::GetTickCount;
#[cfg(windows)]
use windows::Win32::System::Threading::GetCurrentThreadId;
#[cfg(windows)]
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL,
    MOD_NOREPEAT, VK_1, VK_OEM_3, VK_SPACE,
};
#[cfg(windows)]
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetForegroundWindow, GetMessageW, IsWindowVisible, KillTimer, PeekMessageW,
    PostThreadMessageW, SetTimer, SetWindowsHookExW, UnhookWindowsHookEx, HHOOK, KBDLLHOOKSTRUCT,
    LLKHF_INJECTED, MSG, PM_NOREMOVE, PM_REMOVE, WH_KEYBOARD_LL, WM_APP, WM_HOTKEY, WM_KEYDOWN,
    WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP, WM_TIMER,
};

#[cfg(test)]
pub const SEARCH_HOTKEY_TOGGLE_SEARCH_EVENT: &str =
    crate::contracts::events::SEARCH_TOGGLE_CENTERED;
#[rustfmt::skip]
#[cfg(test)]
pub const TERMINAL_HOTKEY_TOGGLE_TERMINAL_EVENT: &str = crate::contracts::events::TERMINAL_TOGGLE_PANEL;
#[cfg(test)]
pub const STACK_BROWSER_HOTKEY_TOGGLE_STACK_BROWSER_EVENT: &str =
    crate::contracts::events::STACK_BROWSER_TOGGLE;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ConfiguredHotkeyAction {
    Search,
    Terminal,
    StackBrowser,
    Speech,
    Snipping,
    ProcessManager,
    Settings,
    QuickCommands,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum HotkeyModifier {
    Ctrl,
    Alt,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct RegistryBinding {
    modifier: HotkeyModifier,
    key: u32,
    action: ConfiguredHotkeyAction,
}

#[derive(Clone, Copy, Default)]
struct SearchModifiers {
    ctrl: bool,
    alt: bool,
    shift: bool,
    win: bool,
}

// Fixed virtual-key space; no allocation or foreground-window dependency.
// Separate held/owned bits preserve unowned cycles and releases across rebinds.
struct SearchKeyOwnership {
    binding: Option<RegistryBinding>,
    held: [bool; 256],
    owned: [bool; 256],
}

impl Default for SearchKeyOwnership {
    fn default() -> Self {
        Self {
            binding: None,
            held: [false; 256],
            owned: [false; 256],
        }
    }
}

impl SearchKeyOwnership {
    fn set_binding(&mut self, binding: Option<RegistryBinding>, trigger_preheld: bool) {
        let binding = binding.filter(|b| b.action == ConfiguredHotkeyAction::Search);
        if let Some(binding) = binding {
            if let Some(held) = self.held.get_mut(binding.key as usize) {
                *held |= trigger_preheld;
            }
        }
        self.binding = binding;
    }

    fn handle_event(
        &mut self,
        code: i32,
        key: u32,
        is_down: bool,
        modifiers: SearchModifiers,
        mut queue: impl FnMut() -> bool,
    ) -> bool {
        if code < 0 || key >= 256 {
            return false;
        }
        let index = key as usize;
        let was_held = self.held[index];
        self.held[index] = is_down;
        if self.owned[index] {
            if !is_down {
                self.owned[index] = false;
            }
            return true;
        }
        if !is_down || was_held || modifiers.shift || modifiers.win {
            return false;
        }
        let Some(binding) = self.binding else {
            return false;
        };
        let matches = binding.key == key
            && match binding.modifier {
                HotkeyModifier::Ctrl => modifiers.ctrl && !modifiers.alt,
                HotkeyModifier::Alt => modifiers.alt && !modifiers.ctrl,
            };
        if matches && queue() {
            self.owned[index] = true;
            return true;
        }
        false
    }
}

fn reconcile_search_startup_keys(
    mut snapshot: [bool; 256],
    observed: [Option<bool>; 256],
) -> [bool; 256] {
    for (sampled, transition) in snapshot.iter_mut().zip(observed) {
        if let Some(down) = transition {
            *sampled = down;
        }
    }
    snapshot
}

#[cfg(windows)]
const WM_SEARCH_TOGGLE: u32 = WM_APP + 43;

#[cfg(windows)]
struct SearchDispatch {
    id: u32,
    pending: AtomicBool,
    retired: AtomicBool,
    // Bit 0 retires admission permanently; bit 1 owns one emission permit;
    // bit 2 pauses admission while a native capture/fence is active.
    emission_gate: AtomicU8,
    // Bumped by every fence (after the gate is set, before pending is cleared). A producer snapshots it right
    // after publishing `pending`: an unchanged value proves no fence has cleared its publish since, so its
    // rollback cannot erase a later producer's pending and its `true` return is never a fence-cleared press.
    fence_epoch: AtomicU32,
}

#[cfg(windows)]
struct SearchEmissionPermit<'a>(&'a SearchDispatch);

#[cfg(windows)]
impl Drop for SearchEmissionPermit<'_> {
    fn drop(&mut self) {
        self.0.pending.store(false, Ordering::Release);
        // Never erase concurrent retirement when releasing the admitted work.
        self.0.emission_gate.fetch_and(!2, Ordering::AcqRel);
    }
}

#[cfg(windows)]
impl SearchDispatch {
    fn new(id: u32) -> Self {
        Self {
            id,
            pending: AtomicBool::new(false),
            retired: AtomicBool::new(false),
            emission_gate: AtomicU8::new(0),
            fence_epoch: AtomicU32::new(0),
        }
    }

    /// Pause admission and drop queued work: gate first, then the epoch, then pending (see `queue`).
    fn fence(&self) {
        self.emission_gate.fetch_or(4, Ordering::SeqCst);
        self.fence_epoch.fetch_add(1, Ordering::SeqCst);
        self.pending.store(false, Ordering::SeqCst);
    }

    /// Undoes a producer's own publish. A changed epoch means a fence already cleared (or is clearing) it, and
    /// `pending` may by now belong to a later producer, so it must be left alone.
    fn rollback(&self, epoch: u32) {
        if self.fence_epoch.load(Ordering::SeqCst) == epoch {
            self.pending.store(false, Ordering::SeqCst);
        }
    }

    fn try_admit_emission(&self) -> Option<SearchEmissionPermit<'_>> {
        if !self.pending.load(Ordering::Acquire) {
            return None;
        }
        self.emission_gate
            .compare_exchange(0, 2, Ordering::AcqRel, Ordering::Acquire)
            .ok()?;
        // A fence may clear queued work between the initial pending read and
        // admission. Never revive it when capture subsequently resumes.
        if !self.pending.load(Ordering::Acquire) {
            self.emission_gate.fetch_and(!2, Ordering::AcqRel);
            return None;
        }
        Some(SearchEmissionPermit(self))
    }

    fn retire(&self) {
        // Linearizes against permit acquisition, without waiting for IPC. Only
        // an emission admitted before this RMW may complete after retirement.
        self.emission_gate.fetch_or(1, Ordering::AcqRel);
        self.retired.store(true, Ordering::Release);
    }

    // One outstanding delivery. Admission failure passes the entire key cycle. Callable from the hook thread and
    // from the hotkey thread; every ordering below is sequentially consistent because the pause/fence side
    // (set the gate, THEN clear pending) must be seen in that order by this publish-then-recheck sequence.
    fn queue(&self) -> bool {
        if self.retired.load(Ordering::SeqCst)
            || self.emission_gate.load(Ordering::SeqCst) != 0
            || self
                .pending
                .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                .is_err()
        {
            return false;
        }
        let epoch = self.fence_epoch.load(Ordering::SeqCst);
        // A pause or retirement may have landed between the gate check and publishing `pending`. Its
        // pending-clear could have run before this publish, so recheck now and undo our own publish. (Bit 2 is
        // an emission permit, not a pause: an admitted emission serves this very request.)
        if self.emission_gate.load(Ordering::SeqCst) & !2 != 0
            || self.retired.load(Ordering::SeqCst)
        {
            self.rollback(epoch);
            return false;
        }
        // SAFETY: plain thread-message post to the dispatcher thread id; no pointers are passed.
        if unsafe { PostThreadMessageW(self.id, WM_SEARCH_TOGGLE, WPARAM(0), LPARAM(0)) }.is_err() {
            self.rollback(epoch);
            return false;
        }
        // A fence after our publish cleared our pending (the posted wake then finds nothing to emit), so the
        // press must pass through rather than be consumed with no emission. Unchanged epoch: our request is
        // still pending or was already emitted.
        self.fence_epoch.load(Ordering::SeqCst) == epoch
    }
}

/// Packed Search binding word shared with the hook thread: bits 0..8 key, bit 8 modifier (0 Ctrl, 1 Alt),
/// bit 9 present, bit 10 preheld trigger, bits 32..64 generation.
#[cfg(windows)]
const BINDING_PRESENT: u64 = 1 << 9;
#[cfg(windows)]
const BINDING_ALT: u64 = 1 << 8;
#[cfg(windows)]
const BINDING_PREHELD: u64 = 1 << 10;

#[cfg(windows)]
fn pack_binding(generation: u32, preheld: bool, binding: Option<RegistryBinding>) -> u64 {
    let mut word = u64::from(generation) << 32;
    if preheld {
        word |= BINDING_PREHELD;
    }
    if let Some(binding) = binding.filter(|binding| binding.key < 256) {
        word |= BINDING_PRESENT | u64::from(binding.key);
        if binding.modifier == HotkeyModifier::Alt {
            word |= BINDING_ALT;
        }
    }
    word
}

#[cfg(windows)]
fn unpack_binding(word: u64) -> (u32, bool, Option<RegistryBinding>) {
    let binding = (word & BINDING_PRESENT != 0).then_some(RegistryBinding {
        modifier: if word & BINDING_ALT != 0 {
            HotkeyModifier::Alt
        } else {
            HotkeyModifier::Ctrl
        },
        key: (word & 0xff) as u32,
        action: ConfiguredHotkeyAction::Search,
    });
    ((word >> 32) as u32, word & BINDING_PREHELD != 0, binding)
}

/// Latest fresh key-down time per virtual key, written by the hook callback and read by the hotkey thread.
/// A slot holds `RECORDED | time`; zero means never recorded (so a down at tick 0 still counts).
#[cfg(windows)]
struct SearchObservations {
    downs: [AtomicU64; 256],
    /// Latest hook-observed transition (down or up) per virtual key, same encoding as `downs`.
    changes: [AtomicU64; 256],
    /// Latest hook-observed key-up per virtual key, same encoding as `downs`.
    ups: [AtomicU64; 256],
}

#[cfg(windows)]
const OBSERVATION_RECORDED: u64 = 1 << 32;

#[cfg(windows)]
impl SearchObservations {
    fn new() -> Self {
        Self {
            downs: std::array::from_fn(|_| AtomicU64::new(0)),
            changes: std::array::from_fn(|_| AtomicU64::new(0)),
            ups: std::array::from_fn(|_| AtomicU64::new(0)),
        }
    }

    /// Records every real transition the hook handled (including late ones: their release is still real).
    fn record_change(&self, vk: u32, time: u32, down: bool) {
        let value = OBSERVATION_RECORDED | u64::from(time);
        if let Some(slot) = self.changes.get(vk as usize) {
            slot.store(value, Ordering::Relaxed);
        }
        if !down {
            if let Some(slot) = self.ups.get(vk as usize) {
                slot.store(value, Ordering::Relaxed);
            }
        }
    }

    fn last_up(&self, vk: u32) -> Option<u32> {
        let recorded = self.ups.get(vk as usize)?.load(Ordering::Relaxed);
        (recorded & OBSERVATION_RECORDED != 0).then_some(recorded as u32)
    }

    /// Keys whose last hook transition is younger than `window_ms` at `now` (a future stamp counts as recent).
    fn recent_changes(&self, now: u32, window_ms: i32) -> [bool; 256] {
        std::array::from_fn(|index| {
            let recorded = self.changes[index].load(Ordering::Relaxed);
            recorded & OBSERVATION_RECORDED != 0
                && (now.wrapping_sub(recorded as u32) as i32) < window_ms
        })
    }

    fn record_down(&self, vk: u32, time: u32) {
        if let Some(slot) = self.downs.get(vk as usize) {
            slot.store(OBSERVATION_RECORDED | u64::from(time), Ordering::Release);
        }
    }

    /// True when the hook saw a down of `vk` within `[message_time - 1000 ms, message_time + 100 ms]`
    /// (wrapping 32-bit tick arithmetic, same clock as `GetMessageTime`).
    fn observed_recently(&self, vk: u32, message_time: u32) -> bool {
        let Some(slot) = self.downs.get(vk as usize) else {
            return false;
        };
        let recorded = slot.load(Ordering::Acquire);
        if recorded & OBSERVATION_RECORDED == 0 {
            return false;
        }
        let delta = (recorded as u32).wrapping_sub(message_time) as i32;
        (-1000..=100).contains(&delta)
    }
}

/// State shared between the hook thread, the hotkey thread and the stop path. Plain atomics only: the hook
/// callback must never lock, allocate or log.
#[cfg(windows)]
struct SearchHookShared {
    binding: AtomicU64,
    any_owned: AtomicBool,
    observations: SearchObservations,
    dispatch: OnceLock<Arc<SearchDispatch>>,
    stop: AtomicBool,
    reinstall_pending: AtomicBool,
    /// Tick at which the published `preheld` flag was sampled (written before the binding word).
    sampled_at: AtomicU32,
}

#[cfg(windows)]
impl SearchHookShared {
    fn new() -> Self {
        Self {
            binding: AtomicU64::new(pack_binding(0, false, None)),
            any_owned: AtomicBool::new(false),
            observations: SearchObservations::new(),
            dispatch: OnceLock::new(),
            stop: AtomicBool::new(false),
            reinstall_pending: AtomicBool::new(false),
            sampled_at: AtomicU32::new(0),
        }
    }

    /// Publishes a binding for the hook thread, which applies it before its next event. A new generation
    /// is published only when the effective binding changes (the hotkey thread is the only writer): a
    /// republish of an unchanged binding would re-apply a stale `preheld` sample after the hook already saw
    /// the key's release. `sample` (preheld flag, tick of the sample) runs only for a real change.
    fn publish_binding(
        &self,
        binding: Option<RegistryBinding>,
        sample: impl FnOnce(Option<RegistryBinding>) -> (bool, u32),
    ) {
        let (generation, _, current) = unpack_binding(self.binding.load(Ordering::Acquire));
        let (_, _, normalized) = unpack_binding(pack_binding(0, false, binding));
        if current == normalized {
            return;
        }
        let (preheld, sampled_at) = sample(normalized);
        self.sampled_at.store(sampled_at, Ordering::Release);
        self.binding.store(
            pack_binding(generation.wrapping_add(1), preheld, normalized),
            Ordering::Release,
        );
    }
}

/// A sampled `preheld` flag is trusted only when the hook did not itself see the trigger released around the
/// sample: the asynchronous state lags LL callbacks, so a sample taken shortly after (or any time before) an
/// observed release is stale and must not mark the key held.
#[cfg(windows)]
fn preheld_still_valid(last_up: Option<u32>, sampled_at: u32) -> bool {
    const SAMPLE_LAG_SLACK_MS: i32 = 100;
    last_up.is_none_or(|up| (sampled_at.wrapping_sub(up) as i32) > SAMPLE_LAG_SLACK_MS)
}

/// Keeps `tracked` keys the hook transitioned very recently even when the (lagging) OS sample disagrees.
#[cfg(windows)]
fn keep_recent_transitions(
    sampled: [bool; 256],
    recent: [bool; 256],
    tracked: [bool; 256],
) -> [bool; 256] {
    std::array::from_fn(|index| sampled[index] || (recent[index] && tracked[index]))
}

/// Waits (bounded) until the hook thread no longer owns a trigger key, so a held Search trigger is not
/// released to another window half way through a gesture.
#[cfg(windows)]
fn wait_owned_drained(shared: &SearchHookShared, timeout: std::time::Duration) -> bool {
    let deadline = std::time::Instant::now() + timeout;
    while shared.any_owned.load(Ordering::SeqCst) {
        if std::time::Instant::now() >= deadline {
            return false;
        }
        thread::sleep(std::time::Duration::from_millis(1));
    }
    true
}

/// The LL hook can be delivered late (and Windows may already have skipped it). A callback older than 150 ms
/// must not consume or record a press; a small negative age (coarser `GetTickCount`) is fresh.
#[cfg(windows)]
fn callback_is_fresh(now: u32, event_time: u32) -> bool {
    (now.wrapping_sub(event_time) as i32) <= 150
}

/// The hotkey fallback fires only when the hook did not observe the press.
#[cfg(windows)]
fn search_hotkey_decision(observed: bool) -> bool {
    !observed
}

/// Routes a Search `WM_HOTKEY` press: through `queue` only when the hook did not observe it.
#[cfg(windows)]
fn route_search_hotkey(
    observations: &SearchObservations,
    key: u32,
    message_time: u32,
    queue: impl FnOnce() -> bool,
) -> bool {
    search_hotkey_decision(observations.observed_recently(key, message_time)) && queue()
}

#[cfg(windows)]
#[derive(Debug, PartialEq, Eq)]
enum LivenessAction {
    None,
    Reinstall,
}

/// Decides when a hook that missed a press is worth reinstalling.
#[cfg(windows)]
#[derive(Default)]
struct HookLiveness {
    last_reinstall: Option<std::time::Instant>,
}

#[cfg(windows)]
impl HookLiveness {
    const MIN_INTERVAL: std::time::Duration = std::time::Duration::from_secs(30);

    /// Called for every routed `WM_HOTKEY`. An unobserved press with a same-or-unknown-privilege foreground
    /// means the hook was silently dropped; a higher foreground is the expected UIPI blind spot.
    fn on_hotkey(
        &mut self,
        observed: bool,
        foreground: ForegroundPrivilege,
        now: std::time::Instant,
    ) -> LivenessAction {
        if observed || foreground == ForegroundPrivilege::Higher {
            return LivenessAction::None;
        }
        if self
            .last_reinstall
            .is_some_and(|last| now.saturating_duration_since(last) < Self::MIN_INTERVAL)
        {
            return LivenessAction::None;
        }
        self.last_reinstall = Some(now);
        LivenessAction::Reinstall
    }
}

/// Clears hook-tracked key state the OS reports as released (a release swallowed by an elevated window).
/// Never sets a bit and never clears a key the hook currently owns.
#[cfg(windows)]
fn resync_held(held: [bool; 256], owned: [bool; 256], sampled: [bool; 256]) -> [bool; 256] {
    let mut out = held;
    for (index, bit) in out.iter_mut().enumerate() {
        *bit = held[index] && (owned[index] || sampled[index]);
    }
    out
}

/// Owned by the hook thread and only touched there (callback and message loop).
#[cfg(windows)]
struct SearchHookState {
    ownership: SearchKeyOwnership,
    // LL callbacks run before asynchronous state updates. Seed once, then track
    // left/right modifier transitions locally, rather than querying in callback.
    pressed: [bool; 256],
    startup_observed: Option<[Option<bool>; 256]>,
    shared: Arc<SearchHookShared>,
    /// Generation of the binding word this state last applied.
    generation: u32,
    /// Number of trigger keys currently held by the hook (mirrors `shared.any_owned`).
    held_by_hook: u32,
}

#[cfg(windows)]
impl SearchHookState {
    fn new(shared: Arc<SearchHookShared>) -> Self {
        Self {
            ownership: SearchKeyOwnership::default(),
            pressed: [false; 256],
            startup_observed: Some([None; 256]),
            shared,
            generation: 0,
            held_by_hook: 0,
        }
    }
}

#[cfg(windows)]
thread_local! {
    /// Hook-thread state (the LL callback runs on the thread that installed the hook).
    static SEARCH_HOOK: RefCell<Option<SearchHookState>> = const { RefCell::new(None) };
    /// Hotkey-thread handles used to publish the binding and fence the dispatcher.
    static SEARCH_CONTROL: RefCell<Option<SearchControl>> = const { RefCell::new(None) };
}

#[cfg(windows)]
struct SearchControl {
    shared: Arc<SearchHookShared>,
    dispatch: Arc<SearchDispatch>,
}

/// Applies a binding published by the hotkey thread before the next event is handled (a changed generation
/// carries the new binding and whether its trigger key was already held).
#[cfg(windows)]
fn apply_published_binding(state: &mut SearchHookState) {
    let (generation, preheld, binding) =
        unpack_binding(state.shared.binding.load(Ordering::Acquire));
    if generation != state.generation {
        state.generation = generation;
        // The hook's own observations outrank the sample: no preheld when it saw the key released since.
        let preheld = preheld
            && binding.is_some_and(|binding| {
                preheld_still_valid(
                    state.shared.observations.last_up(binding.key),
                    state.shared.sampled_at.load(Ordering::Acquire),
                )
            });
        state.ownership.set_binding(binding, preheld);
    }
}

#[cfg(windows)]
unsafe extern "system" fn search_keyboard_hook(
    code: i32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if code < 0 {
        return CallNextHookEx(None, code, wparam, lparam);
    }
    let transition = wparam.0 as u32;
    if !matches!(
        transition,
        WM_KEYDOWN | WM_KEYUP | WM_SYSKEYDOWN | WM_SYSKEYUP
    ) {
        return CallNextHookEx(None, code, wparam, lparam);
    }
    // Windows owns this pointer for this callback only. Never retain it.
    let event = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
    if event.vkCode >= 256 {
        return CallNextHookEx(None, code, wparam, lparam);
    }
    let down = matches!(transition, WM_KEYDOWN | WM_SYSKEYDOWN);
    // A callback Windows delivered late may already have been skipped by the system: it must not start a new
    // press or be recorded, but it still updates key state below so a late release is never lost.
    let fresh = callback_is_fresh(GetTickCount(), event.time);
    // Injected input passes unchanged. It is recorded (a fresh press is real input to its WM_HOTKEY, so that
    // hotkey is not mistaken for a blind hook) but can never start or release a Search gesture.
    if event.flags.contains(LLKHF_INJECTED) {
        if fresh && down {
            SEARCH_HOOK.with(|slot| {
                if let Ok(slot) = slot.try_borrow() {
                    if let Some(state) = slot.as_ref() {
                        state
                            .shared
                            .observations
                            .record_down(event.vkCode, event.time);
                    }
                }
            });
        }
        return CallNextHookEx(None, code, wparam, lparam);
    }
    let consumed = SEARCH_HOOK.with(|slot| {
        let Ok(mut slot) = slot.try_borrow_mut() else {
            return false;
        };
        let Some(state) = slot.as_mut() else {
            return false;
        };
        apply_published_binding(state);
        let index = event.vkCode as usize;
        state.pressed[index] = down;
        state
            .shared
            .observations
            .record_change(event.vkCode, event.time, down);
        if let Some(observed) = state.startup_observed.as_mut() {
            observed[index] = Some(down);
        }
        if fresh && down {
            state
                .shared
                .observations
                .record_down(event.vkCode, event.time);
        }
        let keys = &state.pressed;
        let modifiers = SearchModifiers {
            ctrl: keys[0xa2] || keys[0xa3],
            alt: keys[0xa4] || keys[0xa5],
            shift: keys[0xa0] || keys[0xa1],
            win: keys[0x5b] || keys[0x5c],
        };
        let was_held_by_hook = state.ownership.owned[index];
        let handled = state
            .ownership
            .handle_event(code, event.vkCode, down, modifiers, || {
                fresh
                    && state
                        .shared
                        .dispatch
                        .get()
                        .is_some_and(|dispatch| dispatch.queue())
            });
        let is_held_by_hook = state.ownership.owned[index];
        if is_held_by_hook != was_held_by_hook {
            if is_held_by_hook {
                state.held_by_hook += 1;
            } else {
                state.held_by_hook = state.held_by_hook.saturating_sub(1);
            }
            state
                .shared
                .any_owned
                .store(state.held_by_hook != 0, Ordering::SeqCst);
        }
        handled
    });
    if consumed {
        LRESULT(1)
    } else {
        CallNextHookEx(None, code, wparam, lparam)
    }
}

/// Publishes the Search binding for the hook thread (called on the hotkey thread).
#[cfg(windows)]
fn refresh_search_binding(binding: Option<RegistryBinding>) {
    SEARCH_CONTROL.with(|slot| {
        if let Some(control) = slot.borrow().as_ref() {
            let binding = binding.filter(|b| b.action == ConfiguredHotkeyAction::Search);
            control.shared.publish_binding(binding, |effective| {
                // SAFETY: plain asynchronous key-state queries, off the hook callback.
                let preheld =
                    effective.is_some_and(|b| unsafe { GetAsyncKeyState(b.key as i32) } < 0);
                (preheld, unsafe { GetTickCount() })
            });
        }
    });
}

#[cfg(windows)]
fn pause_search_dispatch() {
    SEARCH_CONTROL.with(|slot| {
        if let Some(control) = slot.borrow().as_ref() {
            // Gate first, then clear pending: queue() rechecks the gate after publishing pending.
            control.dispatch.fence();
        }
    });
}

#[cfg(windows)]
fn refresh_search_state(state: &NativeState) {
    if state.capture.is_some() {
        pause_search_dispatch();
        refresh_search_binding(None);
    } else {
        // Restored/partially rolled-back native slots are the sole authority.
        refresh_search_binding(state.current[0]);
        SEARCH_CONTROL.with(|slot| {
            if let Some(control) = slot.borrow().as_ref() {
                let dispatch = &control.dispatch;
                dispatch.emission_gate.fetch_and(!4, Ordering::AcqRel);
            }
        });
    }
}

// Emission is deliberately not on the hook thread. A timer provides a bounded
// retirement wake even if posting a stop message would fail/full-queue.
#[cfg(windows)]
fn start_search_dispatch(app: AppHandle) -> Result<(Arc<SearchDispatch>, JoinHandle<()>), String> {
    let (ready, wait) = mpsc::sync_channel(1);
    let worker = thread::Builder::new()
        .name("jasonshell-search-dispatch".into())
        .spawn(move || {
            let mut message = MSG::default();
            unsafe {
                let _ = PeekMessageW(&mut message, None, 0, 0, PM_NOREMOVE);
            }
            let timer = unsafe { SetTimer(None, 0, 100, None) };
            if timer == 0 {
                let _ = ready.send(Err(
                    "failed to create Search dispatch retirement timer".to_string()
                ));
                return;
            }
            let dispatch = Arc::new(SearchDispatch::new(unsafe { GetCurrentThreadId() }));
            if ready.send(Ok(dispatch.clone())).is_ok() {
                while unsafe { GetMessageW(&mut message, None, 0, 0) }.0 > 0 {
                    if dispatch.retired.load(Ordering::Acquire) {
                        break;
                    }
                    if message.message == WM_SEARCH_TOGGLE
                        && dispatch.pending.load(Ordering::Acquire)
                    {
                        let Some(permit) = dispatch.try_admit_emission() else {
                            continue;
                        };
                        let _ = app.emit_to(
                            crate::shell_windows::TOP_BAR_LABEL,
                            crate::contracts::events::SEARCH_TOGGLE_CENTERED,
                            (),
                        );
                        drop(permit);
                    }
                }
            }
            dispatch.retire();
            dispatch.pending.store(false, Ordering::Release);
            unsafe {
                let _ = KillTimer(None, timer);
            }
        })
        .map_err(|error| format!("failed to start Search dispatcher: {error}"))?;
    match wait.recv() {
        Ok(Ok(dispatch)) => Ok((dispatch, worker)),
        result => {
            let _ = worker.join();
            Err(match result {
                Ok(Err(error)) => error,
                _ => "Search dispatcher failed to start".into(),
            })
        }
    }
}

#[cfg(windows)]
const WM_SEARCH_HOOK_REINSTALL: u32 = WM_APP + 44;
#[cfg(windows)]
const WM_SEARCH_HOOK_STOP: u32 = WM_APP + 45;
#[cfg(windows)]
const WM_SEARCH_HOOK_RESYNC: u32 = WM_APP + 46;

/// Owns how the low-level hook is created and released on the hook thread, so the thread body can be driven
/// by a fake in tests without ever touching the real keyboard.
#[cfg(windows)]
trait SearchHookInstaller: Send + 'static {
    fn install(&mut self) -> Result<isize, u32>;
    fn release(&mut self, handle: isize) -> ReleaseAttempt;
    /// Whether the thread may sample the real asynchronous key state (startup snapshot and resync).
    fn samples_keyboard(&self) -> bool {
        false
    }
}

#[cfg(windows)]
struct Win32SearchHookInstaller;

#[cfg(windows)]
impl SearchHookInstaller for Win32SearchHookInstaller {
    fn install(&mut self) -> Result<isize, u32> {
        // The callback is in the process image, whose module remains loaded until
        // process exit. Supply its handle explicitly for this desktop-wide hook.
        // SAFETY: plain query for this process's module handle.
        let module = unsafe { GetModuleHandleW(None) }
            .map_err(|error| crate::native_release::win32_code(error.code().0))?;
        // SAFETY: `search_keyboard_hook` is a valid LL hook procedure in this module; the hook belongs to the
        // calling (hook) thread, which pumps messages for it.
        unsafe {
            SetWindowsHookExW(
                WH_KEYBOARD_LL,
                Some(search_keyboard_hook),
                Some(windows::Win32::Foundation::HINSTANCE(module.0)),
                0,
            )
        }
        .map(|hook| hook.0 as isize)
        .map_err(|error| crate::native_release::win32_code(error.code().0))
    }

    fn release(&mut self, handle: isize) -> ReleaseAttempt {
        // SAFETY: `handle` came from `install` on this thread and is released at most once per success.
        attempt_from_result(unsafe { UnhookWindowsHookEx(HHOOK(handle as *mut std::ffi::c_void)) })
    }

    fn samples_keyboard(&self) -> bool {
        true
    }
}

/// Asynchronous key state of every virtual key (never called from the hook callback).
#[cfg(windows)]
fn sample_keys() -> [bool; 256] {
    let mut sampled = [false; 256];
    for (key, down) in sampled.iter_mut().enumerate() {
        // SAFETY: plain asynchronous key-state query.
        *down = unsafe { GetAsyncKeyState(key as i32) } < 0;
    }
    sampled
}

/// Drops hook-tracked key state the OS says is released (hook-thread state; never touches owned keys).
#[cfg(windows)]
fn resync_hook_keys(sampled: [bool; 256]) {
    SEARCH_HOOK.with(|slot| {
        if let Some(state) = slot.borrow_mut().as_mut() {
            let owned = state.ownership.owned;
            // The async state lags LL callbacks: a key the hook transitioned in the last 50 ms (a modifier
            // whose callback just ran) is not cleared on the strength of a sample that may predate it.
            // SAFETY: plain tick query.
            let recent = state
                .shared
                .observations
                .recent_changes(unsafe { GetTickCount() }, 50);
            let held_sample = keep_recent_transitions(sampled, recent, state.ownership.held);
            let pressed_sample = keep_recent_transitions(sampled, recent, state.pressed);
            state.ownership.held = resync_held(state.ownership.held, owned, held_sample);
            state.pressed = resync_held(state.pressed, owned, pressed_sample);
        }
    });
}

/// Body of the dedicated low-level hook thread. It owns the hook, applies nothing but atomics from other
/// threads, and has no access to the application: only install/reinstall/resync/stop messages, a coarse
/// retirement timer and the hook's own callbacks run here.
#[cfg(windows)]
fn run_search_hook_thread<I: SearchHookInstaller>(
    mut installer: I,
    shared: Arc<SearchHookShared>,
    ready: mpsc::SyncSender<Result<u32, String>>,
) {
    // Bounded release: a handle that cannot be released is logged once and abandoned.
    let release = |installer: &mut I, handle: isize| {
        let outcome = release_bounded(|| installer.release(handle), pause_between_attempts);
        if let ReleaseOutcome::GaveUp {
            attempts,
            last_error,
        } = outcome
        {
            tracing::warn!(
                "Search keyboard hook release gave up after {attempts} attempts (error {last_error})"
            );
        }
    };
    let mut message = MSG::default();
    // SAFETY: forces creation of this thread's message queue before its id is published.
    unsafe {
        let _ = PeekMessageW(&mut message, None, 0, 0, PM_NOREMOVE);
    }
    // Inactive observation first. A pre-hook sample could miss a Ctrl release in
    // the installation gap and misclassify later ordinary Space.
    SEARCH_HOOK.with(|slot| *slot.borrow_mut() = Some(SearchHookState::new(shared.clone())));
    let mut handle = match installer.install() {
        Ok(handle) => handle,
        Err(code) => {
            SEARCH_HOOK.with(|slot| *slot.borrow_mut() = None);
            let _ = ready.send(Err(format!(
                "failed to install Search keyboard hook (error {code})"
            )));
            return;
        }
    };
    let mut snapshot = [false; 256];
    if installer.samples_keyboard() {
        for (key, down) in snapshot.iter_mut().enumerate() {
            // SAFETY: plain asynchronous key-state query, outside the hook callback.
            *down = unsafe { GetAsyncKeyState(key as i32) } < 0;
        }
    }
    SEARCH_HOOK.with(|slot| {
        if let Some(state) = slot.borrow_mut().as_mut() {
            // LL callbacks precede async-state updates: their observed transitions
            // must override any older per-key sample. No Win32 calls while borrowed.
            let pressed = reconcile_search_startup_keys(
                snapshot,
                state.startup_observed.take().unwrap_or([None; 256]),
            );
            state.pressed = pressed;
            state.ownership.held = pressed;
        }
    });
    // Coarse retirement wake: ends this thread even if a stop message could not be posted.
    // SAFETY: thread-owned timer with no callback; killed before this function returns.
    let timer = unsafe { SetTimer(None, 0, 250, None) };
    if timer == 0 {
        release(&mut installer, handle);
        SEARCH_HOOK.with(|slot| *slot.borrow_mut() = None);
        let _ = ready.send(Err(
            "failed to create Search keyboard hook retirement timer".to_string(),
        ));
        return;
    }
    // SAFETY: plain query for this thread's id.
    let published = ready.send(Ok(unsafe { GetCurrentThreadId() })).is_ok();
    while published && unsafe { GetMessageW(&mut message, None, 0, 0) }.0 > 0 {
        match message.message {
            WM_SEARCH_HOOK_REINSTALL => {
                shared.reinstall_pending.store(false, Ordering::Release);
                if !shared.stop.load(Ordering::Acquire) {
                    // New hook first, then the old one: there is never a window without a hook, and a
                    // failed install keeps the hook we have.
                    match installer.install() {
                        Ok(fresh) => {
                            let old = std::mem::replace(&mut handle, fresh);
                            release(&mut installer, old);
                            if installer.samples_keyboard() {
                                resync_hook_keys(sample_keys());
                            }
                        }
                        Err(code) => tracing::warn!(
                            "Search keyboard hook reinstall failed (error {code}); keeping the current hook"
                        ),
                    }
                }
            }
            WM_SEARCH_HOOK_RESYNC => {
                if installer.samples_keyboard() {
                    resync_hook_keys(sample_keys());
                }
            }
            WM_SEARCH_HOOK_STOP => break,
            _ => {}
        }
        if shared.stop.load(Ordering::Acquire) {
            break;
        }
    }
    // SAFETY: kills the timer created above on this thread.
    unsafe {
        let _ = KillTimer(None, timer);
    }
    release(&mut installer, handle);
    shared.any_owned.store(false, Ordering::SeqCst);
    SEARCH_HOOK.with(|slot| *slot.borrow_mut() = None);
}

/// Handle to the running hook thread.
#[cfg(windows)]
struct SearchHookThread {
    id: u32,
    shared: Arc<SearchHookShared>,
    worker: JoinHandle<()>,
}

#[cfg(windows)]
fn spawn_search_hook_thread<I: SearchHookInstaller>(
    installer: I,
    shared: Arc<SearchHookShared>,
) -> Result<SearchHookThread, String> {
    let (ready, wait) = mpsc::sync_channel(1);
    let thread_shared = shared.clone();
    let worker = thread::Builder::new()
        .name("jasonshell-search-hook".into())
        .spawn(move || run_search_hook_thread(installer, thread_shared, ready))
        .map_err(|error| format!("failed to start Search keyboard hook thread: {error}"))?;
    match wait.recv() {
        Ok(Ok(id)) => Ok(SearchHookThread { id, shared, worker }),
        result => {
            let _ = worker.join();
            Err(match result {
                Ok(Err(error)) => error,
                _ => "Search keyboard hook thread failed to start".into(),
            })
        }
    }
}

#[cfg(windows)]
impl SearchHookThread {
    fn post(&self, message: u32) -> bool {
        // SAFETY: plain thread-message post to the hook thread id; no pointers are passed.
        unsafe { PostThreadMessageW(self.id, message, WPARAM(0), LPARAM(0)) }.is_ok()
    }

    /// Asks the hook thread to install a fresh hook (coalesced: one outstanding request).
    fn reinstall(&self) -> bool {
        if self.shared.stop.load(Ordering::Acquire) {
            return false;
        }
        if self.shared.reinstall_pending.swap(true, Ordering::AcqRel) {
            return true;
        }
        let posted = self.post(WM_SEARCH_HOOK_REINSTALL);
        if !posted {
            self.shared
                .reinstall_pending
                .store(false, Ordering::Release);
        }
        posted
    }

    /// Asks the hook thread to drop stale held-key state.
    fn resync(&self) -> bool {
        !self.shared.stop.load(Ordering::Acquire) && self.post(WM_SEARCH_HOOK_RESYNC)
    }

    /// Flags the stop (read by the retirement timer even when the post fails) and wakes the thread.
    fn stop(&self) -> bool {
        self.shared.stop.store(true, Ordering::Release);
        self.post(WM_SEARCH_HOOK_STOP)
    }

    fn join(self) -> thread::Result<()> {
        self.worker.join()
    }
}

/// The virtual key behind a dispatched (standard or custom) press; none for capture/discarded routes.
#[cfg(windows)]
fn routed_press_key(state: &NativeState, route: &HotkeyRoute) -> Option<u32> {
    match route {
        HotkeyRoute::Dispatch(id) => HOTKEY_IDS
            .iter()
            .position(|candidate| candidate == id)
            .and_then(|index| state.current[index])
            .map(|binding| binding.key),
        HotkeyRoute::DispatchCustom(slot) => state
            .custom_active
            .iter()
            .find(|active| active.native_id == native_id(*slot))
            .and_then(|active| {
                registry_binding(&active.binding, ConfiguredHotkeyAction::Search).ok()
            })
            .map(|binding| binding.key),
        HotkeyRoute::Discard | HotkeyRoute::Capture(_) => None,
    }
}

/// After a routed `WM_HOTKEY`: when the hook did not see the press, maybe replace it (rate limited, and not
/// for the expected higher-integrity blind spot) and always drop stale held-key state.
#[cfg(windows)]
fn watch_hook_liveness(
    liveness: &mut HookLiveness,
    hook: &SearchHookThread,
    observed: Option<bool>,
) {
    let Some(false) = observed else {
        return;
    };
    let action = liveness.on_hotkey(false, foreground_privilege(), std::time::Instant::now());
    if action == LivenessAction::Reinstall {
        hook.reinstall();
    }
    hook.resync();
}

#[cfg(windows)]
type ActiveBindings = [Option<RegistryBinding>; 8];

#[derive(Clone, Debug)]
pub struct StandardHotkeyRegistry {
    bindings: [Option<RegistryBinding>; 8],
    settings: StandardHotkeySettings,
    inferred: [bool; 8],
    /// The configured user-set shortcuts, in display order (native id = 101 + position).
    custom: Vec<CustomHotkey>,
    /// Only meaningful in a rollback snapshot: the custom slots that were verified active when it was taken.
    custom_active: Vec<Slot>,
}

impl StandardHotkeyRegistry {
    fn from_settings(settings: &StandardHotkeySettings) -> Result<Self, String> {
        Self::from_loaded_settings(settings, false)
    }
    fn from_loaded_settings(
        settings: &StandardHotkeySettings,
        missing_snipping: bool,
    ) -> Result<Self, String> {
        Self::from_migration(
            settings,
            MissingHotkeys {
                snipping: missing_snipping,
                ..Default::default()
            },
        )
    }
    fn from_migration(
        settings: &StandardHotkeySettings,
        missing: MissingHotkeys,
    ) -> Result<Self, String> {
        let settings = crate::settings::validate_hotkeys_with_missing(settings.clone(), missing)?;
        let inferred = [
            false,
            false,
            false,
            false,
            missing.snipping,
            missing.process_manager,
            missing.settings,
            missing.quick_commands,
        ];
        let mut bindings = [
            Some(registry_binding(
                &settings.search.0,
                ConfiguredHotkeyAction::Search,
            )?),
            Some(registry_binding(
                &settings.terminal.0,
                ConfiguredHotkeyAction::Terminal,
            )?),
            Some(registry_binding(
                &settings.stack_browser.0,
                ConfiguredHotkeyAction::StackBrowser,
            )?),
            Some(registry_binding(
                &settings.speech_transcription.0,
                ConfiguredHotkeyAction::Speech,
            )?),
            Some(registry_binding(
                &settings.snipping.0,
                ConfiguredHotkeyAction::Snipping,
            )?),
            Some(registry_binding(
                &settings.process_manager.0,
                ConfiguredHotkeyAction::ProcessManager,
            )?),
            Some(registry_binding(
                &settings.settings.0,
                ConfiguredHotkeyAction::Settings,
            )?),
            Some(registry_binding(
                &settings.quick_commands.0,
                ConfiguredHotkeyAction::QuickCommands,
            )?),
        ];
        for index in 4..bindings.len() {
            if inferred[index]
                && bindings.iter().enumerate().any(|(other, binding)| {
                    other != index
                        && (!inferred[other] || other < index)
                        && binding
                            .zip(bindings[index])
                            .is_some_and(|(a, b)| a.modifier == b.modifier && a.key == b.key)
                })
            {
                bindings[index] = None;
            }
        }
        Ok(Self {
            bindings,
            settings,
            inferred,
            custom: Vec::new(),
            custom_active: Vec::new(),
        })
    }
}

fn registry_binding(
    value: &str,
    action: ConfiguredHotkeyAction,
) -> Result<RegistryBinding, String> {
    let canonical = crate::settings::canonicalize_hotkey_binding(value)?.0;
    let (modifier, key) = canonical
        .split_once('+')
        .ok_or_else(|| "invalid canonical hotkey".to_string())?;
    let modifier = match modifier {
        "Ctrl" => HotkeyModifier::Ctrl,
        "Alt" => HotkeyModifier::Alt,
        _ => return Err("unsupported hotkey modifier".to_string()),
    };
    // VK_OEM_3 is layout-sensitive: Backquote means this physical Windows virtual key.
    let key = match key {
        "Space" => space_virtual_key(),
        "Backquote" => backquote_virtual_key(),
        "1" => one_virtual_key(),
        _ if key.len() == 1 && key.as_bytes()[0].is_ascii_alphanumeric() => {
            key.as_bytes()[0] as u32
        }
        _ => return Err("unsupported canonical hotkey key".to_string()),
    };
    Ok(RegistryBinding {
        modifier,
        key,
        action,
    })
}

#[cfg(windows)]
fn space_virtual_key() -> u32 {
    VK_SPACE.0 as u32
}
#[cfg(not(windows))]
fn space_virtual_key() -> u32 {
    0x20
}
#[cfg(windows)]
fn backquote_virtual_key() -> u32 {
    VK_OEM_3.0 as u32
}
#[cfg(not(windows))]
fn backquote_virtual_key() -> u32 {
    0xc0
}
#[cfg(windows)]
fn one_virtual_key() -> u32 {
    VK_1.0 as u32
}
#[cfg(not(windows))]
fn one_virtual_key() -> u32 {
    b'1' as u32
}

#[cfg(windows)]
const HOTKEY_IDS: [i32; 8] = [1, 2, 3, 4, 5, 6, 7, 8];
#[cfg(windows)]
const WM_REPLACE_HOTKEYS: u32 = WM_APP + 41;
#[cfg(windows)]
const WM_STOP_HOTKEYS: u32 = WM_APP + 42;

#[cfg(windows)]
struct HotkeyThread {
    id: u32,
    sender: mpsc::Sender<ReplaceRequest>,
    worker: JoinHandle<()>,
    stopping: bool,
}

#[cfg(windows)]
struct ReplaceRequest {
    run: Box<dyn FnOnce(&mut NativeState, &AppHandle) + Send>,
}

#[cfg(windows)]
struct CaptureLease {
    id: String,
    revision: u64,
    sequence: u64,
    deadline: std::time::Instant,
    caller: crate::snipping::coordinator::Caller,
}
#[cfg(windows)]
struct NativeState {
    current: ActiveBindings,
    /// Verified-active custom slots (native id 101..=116) and why an inactive one is not.
    custom_active: Vec<Slot>,
    custom_reasons: std::collections::BTreeMap<i32, String>,
    registry: StandardHotkeyRegistry,
    revision: u64,
    capture: Option<CaptureLease>,
    next_lease: u64,
    button_revision: u64,
    fence: u32,
    fence_time: std::time::Instant,
    button_owner: Option<crate::snipping::coordinator::Caller>,
}

#[cfg(windows)]
#[derive(Debug, PartialEq)]
enum HotkeyRoute {
    Discard,
    Capture(serde_json::Value),
    Dispatch(i32),
    /// A user-set shortcut: the position in the custom list.
    DispatchCustom(usize),
}

/// A native observation, never IPC data. The registry comparison is exact
/// instance identity; visibility/focus alone cannot authorize a matching label.
#[cfg(windows)]
fn settings_eligibility(
    caller: &crate::snipping::coordinator::Caller,
    registered: Option<&crate::snipping::coordinator::Caller>,
    visible: bool,
    focused: bool,
) -> Result<(), String> {
    if caller.label != crate::contracts::surfaces::SETTINGS_PANEL || registered != Some(caller) {
        return Err("Unauthorized Settings instance".into());
    }
    if !visible || !focused {
        return Err("Settings must be visible and focused".into());
    }
    Ok(())
}

#[cfg(windows)]
impl NativeState {
    fn new(registry: StandardHotkeyRegistry, current: ActiveBindings) -> Self {
        Self {
            current,
            custom_active: Vec::new(),
            custom_reasons: std::collections::BTreeMap::new(),
            registry,
            revision: 1,
            capture: None,
            next_lease: 0,
            button_revision: 0,
            fence: 0,
            fence_time: std::time::Instant::now(),
            button_owner: None,
        }
    }
    fn status(&self) -> serde_json::Value {
        let hotkeys = &self.registry.settings;
        let names = [
            "search",
            "terminal",
            "stackBrowser",
            "speechTranscription",
            "snipping",
            "processManager",
            "settings",
            "quickCommands",
        ];
        let bindings = [
            &hotkeys.search,
            &hotkeys.terminal,
            &hotkeys.stack_browser,
            &hotkeys.speech_transcription,
            &hotkeys.snipping,
            &hotkeys.process_manager,
            &hotkeys.settings,
            &hotkeys.quick_commands,
        ];
        let mut entries = names.iter().enumerate().map(|(i, action)| {
            let active = self.current[i].is_some();
            serde_json::json!({"action": action, "id": HOTKEY_IDS[i], "binding": bindings[i].0, "active": active,
                "state": if self.capture.is_some() { "capturePaused" } else if active { "active" } else { "inactive" },
                "reason": if active { None } else { Some("Shortcut unavailable; repair conflicts and Save shortcuts".to_string()) }})
        }).collect::<Vec<_>>();
        for (slot, custom) in self.registry.custom.iter().enumerate() {
            let id = native_id(slot);
            let active = self
                .custom_active
                .iter()
                .any(|active| active.native_id == id);
            let reason = (!active).then(|| {
                self.custom_reasons.get(&id).cloned().unwrap_or_else(|| {
                    "Shortcut unavailable; repair conflicts and Save shortcuts".to_string()
                })
            });
            entries.push(serde_json::json!({"action": capture_action_name(&custom.id), "id": id, "binding": custom.binding.0, "active": active,
                "state": if self.capture.is_some() { "capturePaused" } else if active { "active" } else { "inactive" },
                "reason": reason}));
        }
        serde_json::json!({"revision": self.revision, "bindings": entries})
    }
    fn fence(&mut self) {
        pause_search_dispatch();
        let mut queued = MSG::default();
        unsafe {
            while PeekMessageW(&mut queued, None, WM_HOTKEY, WM_HOTKEY, PM_REMOVE).as_bool() {}
        }
        self.fence = unsafe { windows::Win32::System::SystemInformation::GetTickCount() };
        self.fence_time = std::time::Instant::now();
    }
    fn retire(&mut self) {
        if self.retire_observed() {
            self.fence();
        }
    }
    fn retire_observed(&mut self) -> bool {
        if self.capture.take().is_some() {
            self.revision += 1;
            true
        } else {
            false
        }
    }
    fn expire_observed(&mut self, now: std::time::Instant, eligible: bool) -> bool {
        if self
            .capture
            .as_ref()
            .is_some_and(|lease| lease.deadline <= now || !eligible)
        {
            return self.retire_observed();
        }
        false
    }
    fn expire(&mut self, app: &AppHandle) -> bool {
        let eligible = self
            .capture
            .as_ref()
            .is_some_and(|lease| registered_settings_window(app, &lease.caller).is_ok());
        let retired = self.expire_observed(std::time::Instant::now(), eligible);
        if retired {
            self.fence();
        }
        retired
    }
    fn ack(&self) -> serde_json::Value {
        self.ack_at(std::time::Instant::now())
    }
    fn ack_at(&self, now: std::time::Instant) -> serde_json::Value {
        let lease = self.capture.as_ref().expect("ack requires admitted lease");
        let hotkeys = &self.registry.settings;
        let bindings = [
            &hotkeys.search,
            &hotkeys.terminal,
            &hotkeys.stack_browser,
            &hotkeys.speech_transcription,
            &hotkeys.snipping,
            &hotkeys.process_manager,
            &hotkeys.settings,
            &hotkeys.quick_commands,
        ];
        serde_json::json!({"leaseId": lease.id, "revision": lease.revision, "sequence": lease.sequence,
            "expiresInMs": lease.deadline.saturating_duration_since(now).as_millis() as u64,
            "registeredBindings": bindings.iter().enumerate().filter(|(i,_)| self.current[*i].is_some()).map(|(_, binding)| binding.0.clone())
                .chain(self.custom_active.iter().map(|slot| slot.binding.clone())).collect::<Vec<_>>()})
    }
    // Production reducer: injected monotonic time and native eligibility make
    // every lease transition exercisable without a window or OS registration.
    fn capture_transition(
        &mut self,
        caller: crate::snipping::coordinator::Caller,
        operation: &str,
        revision: u64,
        lease_id: Option<&str>,
        now: std::time::Instant,
        eligible: bool,
    ) -> Result<serde_json::Value, String> {
        self.expire_observed(now, true);
        if !eligible {
            // A delayed call from a retired instance must not cancel the new
            // instance's lease. Native focus loss retires only its own lease.
            if self
                .capture
                .as_ref()
                .is_some_and(|lease| lease.caller == caller)
            {
                self.retire_observed();
            }
            return Err("Settings must be visible and focused".into());
        }
        if revision == 0 || revision > 9_007_199_254_740_991 {
            return Err("Invalid capture revision".into());
        }
        if operation == "begin" {
            // A newly registered instance has its own button revision domain;
            // the globally increasing native lease ID still prevents ABA.
            if self.button_owner.as_ref() == Some(&caller) && revision <= self.button_revision {
                return Err("Stale capture revision".into());
            }
            self.retire_observed();
            self.button_revision = revision;
            self.button_owner = Some(caller.clone());
            self.next_lease = self
                .next_lease
                .checked_add(1)
                .ok_or("Capture lease exhausted")?;
            self.capture = Some(CaptureLease {
                id: self.next_lease.to_string(),
                revision,
                sequence: 0,
                deadline: now + std::time::Duration::from_secs(2),
                caller,
            });
            self.revision += 1;
            return Ok(self.ack_at(now));
        }
        let lease = self
            .capture
            .as_mut()
            .ok_or("Capture lease expired or retired")?;
        if lease.caller != caller
            || lease.revision != revision
            || lease_id != Some(lease.id.as_str())
        {
            return Err("Stale capture lease".into());
        }
        match operation {
            "renew" => {
                lease.deadline = now + std::time::Duration::from_secs(2);
                Ok(self.ack_at(now))
            }
            "end" => {
                self.retire_observed();
                Ok(serde_json::Value::Null)
            }
            _ => Err("Invalid capture operation".into()),
        }
    }
    /// A user-set shortcut: dispatched, or (during a capture lease) reported as the owner of its chord so the
    /// editor can stage it. No custom action runs during a capture.
    fn route_custom(&mut self, slot: usize, id: i32, packed: u32) -> HotkeyRoute {
        let Some(active) = self
            .custom_active
            .iter()
            .find(|active| active.native_id == id)
        else {
            return HotkeyRoute::Discard;
        };
        let Some(custom) = self.registry.custom.get(slot) else {
            return HotkeyRoute::Discard;
        };
        let Ok(binding) = registry_binding(&active.binding, ConfiguredHotkeyAction::Search) else {
            return HotkeyRoute::Discard;
        };
        let modifier = match binding.modifier {
            HotkeyModifier::Ctrl => MOD_CONTROL.0,
            HotkeyModifier::Alt => MOD_ALT.0,
        };
        if packed >> 16 != binding.key || packed & 0xffff != modifier {
            return HotkeyRoute::Discard;
        }
        let Some(lease) = self.capture.as_mut() else {
            return HotkeyRoute::DispatchCustom(slot);
        };
        lease.sequence += 1;
        HotkeyRoute::Capture(
            serde_json::json!({"leaseId": lease.id, "revision": lease.revision, "sequence": lease.sequence, "action": capture_action_name(&custom.id), "binding": active.binding}),
        )
    }

    fn route_hotkey_observed(
        &mut self,
        id: i32,
        message_time: u32,
        packed: u32,
        now: std::time::Instant,
        eligible: bool,
    ) -> HotkeyRoute {
        // Timestamp ordering is only unambiguous for half a 32-bit uptime
        // cycle. The queue was drained at the fence, so an older fence can be
        // retired rather than disabling hotkeys after 24.8 days of uptime.
        let fence_current =
            now.saturating_duration_since(self.fence_time).as_millis() < i32::MAX as u128;
        if self.expire_observed(now, eligible)
            || (fence_current && (message_time.wrapping_sub(self.fence) as i32) <= 0)
        {
            return HotkeyRoute::Discard;
        }
        if let Some(slot) = slot_for_native_id(id) {
            return self.route_custom(slot, id, packed);
        }
        let Some(index) = HOTKEY_IDS.iter().position(|candidate| *candidate == id) else {
            return HotkeyRoute::Discard;
        };
        let Some(binding) = self.current[index] else {
            return HotkeyRoute::Discard;
        };
        let modifier = match binding.modifier {
            HotkeyModifier::Ctrl => MOD_CONTROL.0,
            HotkeyModifier::Alt => MOD_ALT.0,
        };
        if packed >> 16 != binding.key || packed & 0xffff != modifier {
            return HotkeyRoute::Discard;
        }
        let Some(lease) = self.capture.as_mut() else {
            return HotkeyRoute::Dispatch(id);
        };
        lease.sequence += 1;
        let names = [
            "search",
            "terminal",
            "stackBrowser",
            "speechTranscription",
            "snipping",
            "processManager",
            "settings",
            "quickCommands",
        ];
        let hotkeys = &self.registry.settings;
        let bindings = [
            &hotkeys.search,
            &hotkeys.terminal,
            &hotkeys.stack_browser,
            &hotkeys.speech_transcription,
            &hotkeys.snipping,
            &hotkeys.process_manager,
            &hotkeys.settings,
            &hotkeys.quick_commands,
        ];
        HotkeyRoute::Capture(
            serde_json::json!({"leaseId": lease.id, "revision": lease.revision, "sequence": lease.sequence, "action": names[index], "binding": bindings[index].0}),
        )
    }
}

#[cfg(windows)]
fn registered_settings_window(
    app: &AppHandle,
    caller: &crate::snipping::coordinator::Caller,
) -> Result<tauri::WebviewWindow, String> {
    if caller.label != crate::contracts::surfaces::SETTINGS_PANEL {
        return Err("Unauthorized Settings instance".into());
    }
    // A dismissed Settings panel may still be on screen for its exit motion, visible and focused: it
    // takes no new capture, update or exit request.
    if crate::lazy_windows::is_dismissed(app, crate::contracts::surfaces::SETTINGS_PANEL) {
        return Err("Settings must be visible and focused".into());
    }
    let runtime = app
        .try_state::<std::sync::Arc<crate::snipping::runtime::SnipRuntime>>()
        .ok_or("Settings registry unavailable")?;
    let entry = runtime
        .registry
        .entry(&crate::snipping::coordinator::WindowRef {
            caller: caller.clone(),
            monitor_id: None,
        })
        .map_err(|_| "Unauthorized Settings instance")?;
    let window = entry
        .window()
        .map_err(|_| "Unauthorized Settings instance")?;
    let hwnd = window.hwnd().map_err(|_| "Settings window unavailable")?;
    let hwnd = windows::Win32::Foundation::HWND(hwnd.0);
    settings_eligibility(
        caller,
        Some(&entry.reference.caller),
        unsafe { IsWindowVisible(hwnd) }.as_bool(),
        unsafe { GetForegroundWindow() } == hwnd,
    )?;
    Ok(window)
}

#[cfg(windows)]
pub(crate) fn authorize_settings_instance(
    window: &tauri::WebviewWindow,
    app: &AppHandle,
) -> Result<crate::snipping::coordinator::Caller, String> {
    if window.label() != crate::contracts::surfaces::SETTINGS_PANEL {
        return Err("Unauthorized Settings instance".into());
    }
    let runtime = app
        .try_state::<std::sync::Arc<crate::snipping::runtime::SnipRuntime>>()
        .ok_or("Settings registry unavailable")?;
    let caller = runtime
        .registry
        .resolve(window)
        .map_err(|_| "Unauthorized Settings instance")?;
    registered_settings_window(app, &caller)?;
    Ok(caller)
}

#[cfg(windows)]
static HOTKEY_THREAD: OnceLock<Mutex<Option<HotkeyThread>>> = OnceLock::new();
#[cfg(windows)]
static EXIT_RETIRED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
#[cfg(windows)]
static EXIT_DRAIN_FAILED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
// Separate short-held wake handle: UI lifecycle callbacks never contend with a
// command holding HOTKEY_THREAD while it waits for the owning native thread.
#[cfg(windows)]
static LIFECYCLE_WAKE: OnceLock<Mutex<Option<(u32, mpsc::Sender<ReplaceRequest>)>>> =
    OnceLock::new();

#[cfg(windows)]
fn hotkey_thread() -> &'static Mutex<Option<HotkeyThread>> {
    HOTKEY_THREAD.get_or_init(|| Mutex::new(None))
}

// Serialize lifecycle operations without retaining a global mutex during native
// registration, worker startup, IPC dispatch, or bounded shutdown waits.
#[cfg(windows)]
static HOTKEY_OPERATION: AtomicBool = AtomicBool::new(false);
#[cfg(windows)]
struct HotkeyAccess {
    state: Option<HotkeyThread>,
}
#[cfg(windows)]
impl std::ops::Deref for HotkeyAccess {
    type Target = Option<HotkeyThread>;
    fn deref(&self) -> &Self::Target {
        &self.state
    }
}
#[cfg(windows)]
impl std::ops::DerefMut for HotkeyAccess {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.state
    }
}
#[cfg(windows)]
impl Drop for HotkeyAccess {
    fn drop(&mut self) {
        *hotkey_thread()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = self.state.take();
        HOTKEY_OPERATION.store(false, Ordering::Release);
    }
}
#[cfg(windows)]
fn hotkey_access() -> Result<HotkeyAccess, String> {
    HOTKEY_OPERATION
        .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
        .map_err(|_| "hotkey lifecycle operation is already in progress".to_string())?;
    let mut access = HotkeyAccess { state: None };
    access.state = hotkey_thread()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .take();
    Ok(access)
}

#[cfg(windows)]
fn modifiers(binding: RegistryBinding) -> HOT_KEY_MODIFIERS {
    MOD_NOREPEAT
        | match binding.modifier {
            HotkeyModifier::Ctrl => MOD_CONTROL,
            HotkeyModifier::Alt => MOD_ALT,
        }
}

#[cfg(windows)]
fn register_binding(index: usize, binding: RegistryBinding) -> Result<(), String> {
    unsafe { RegisterHotKey(None, HOTKEY_IDS[index], modifiers(binding), binding.key) }
        .map_err(|error| format!("failed to register {:?} hotkey: {error}", binding.action))
}

#[cfg(windows)]
fn unregister_binding(index: usize) {
    let _ = unsafe { UnregisterHotKey(None, HOTKEY_IDS[index]) };
}

/// The Win32 side of the shared registration planner: user-set shortcuts register on the same message thread
/// as the standard ones, under native ids outside the standard range.
#[cfg(windows)]
struct Win32HotkeyOs;

#[cfg(windows)]
impl HotkeyOs for Win32HotkeyOs {
    fn register(&mut self, native_id: i32, binding: &str) -> Result<(), String> {
        let binding = registry_binding(binding, ConfiguredHotkeyAction::Search)?;
        unsafe { RegisterHotKey(None, native_id, modifiers(binding), binding.key) }.map_err(
            |error| {
                if error.code()
                    == windows::core::HRESULT::from_win32(
                        windows::Win32::Foundation::ERROR_HOTKEY_ALREADY_REGISTERED.0,
                    )
                {
                    "already in use by another application".to_string()
                } else {
                    error.to_string()
                }
            },
        )
    }

    fn unregister(&mut self, native_id: i32) {
        let _ = unsafe { UnregisterHotKey(None, native_id) };
    }
}

#[cfg(windows)]
fn custom_slots(custom: &[CustomHotkey]) -> Vec<Slot> {
    custom
        .iter()
        .enumerate()
        .map(|(position, hotkey)| Slot {
            native_id: native_id(position),
            binding: hotkey.binding.0.clone(),
        })
        .collect()
}

/// The previous slots minus those a rollback could not bring back.
#[cfg(windows)]
fn surviving(previous: &[Slot], lost: &[SlotFailure]) -> Vec<Slot> {
    previous
        .iter()
        .filter(|slot| {
            !lost
                .iter()
                .any(|failure| failure.native_id == slot.native_id)
        })
        .cloned()
        .collect()
}

#[cfg(windows)]
fn describe_lost(lost: &[SlotFailure]) -> String {
    lost.iter()
        .map(|failure| failure.binding.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

/// Best-effort: puts the custom slots back to `previous` (a rollback snapshot) and reports what stayed vacant.
#[cfg(windows)]
fn restore_custom_slots(state: &mut NativeState, previous: &[Slot]) -> Vec<SlotFailure> {
    let mut os = Win32HotkeyOs;
    let mut plan = Plan::release(&mut os, &state.custom_active, previous);
    let failed = plan.register(&mut os);
    state.custom_active = surviving(previous, &failed);
    failed
}

// All OS registrations and their rollback live on the owning message thread.
// Unchanged chords stay registered, avoiding needless conflicts with other apps.
fn replace_registrations(
    current: &mut ActiveBindings,
    next: StandardHotkeyRegistry,
    mut register: impl FnMut(usize, RegistryBinding) -> Result<(), String>,
    mut unregister: impl FnMut(usize),
) -> Result<(), String> {
    let changed: Vec<usize> = (0..HOTKEY_IDS.len())
        .filter(|&index| current[index] != next.bindings[index])
        .collect();
    let previous = *current;
    for &index in &changed {
        if current[index].is_some() {
            unregister(index);
            current[index] = None;
        }
    }
    for &index in &changed {
        let Some(binding) = next.bindings[index] else {
            continue;
        };
        if let Err(error) = register(index, binding) {
            for &registered_index in &changed {
                if current[registered_index].is_some() {
                    unregister(registered_index);
                    current[registered_index] = None;
                }
            }
            let mut restore_errors = Vec::new();
            for &old_index in &changed {
                if let Some(binding) = previous[old_index] {
                    if let Err(restore_error) = register(old_index, binding) {
                        restore_errors.push(restore_error);
                    } else {
                        current[old_index] = Some(binding);
                    }
                }
            }
            if !restore_errors.is_empty() {
                return Err(format!(
                    "{error}; rollback failed; remaining hotkeys retained: {}",
                    restore_errors.join("; ")
                ));
            }
            return Err(error);
        }
        current[index] = Some(binding);
    }
    Ok(())
}

// Startup alone tolerates OS rejection of inferred additions. Existing and
// explicit owners retain strict registration semantics; no duplicate is tried.
fn install_migrated_registrations(
    current: &mut ActiveBindings,
    registry: &StandardHotkeyRegistry,
    mut register: impl FnMut(usize, RegistryBinding) -> Result<(), String>,
    mut unregister: impl FnMut(usize),
) -> Result<(), String> {
    for index in 0..HOTKEY_IDS.len() {
        let Some(binding) = registry.bindings[index] else {
            continue;
        };
        match register(index, binding) {
            Ok(()) => current[index] = Some(binding),
            Err(_) if registry.inferred[index] => {}
            Err(error) => {
                for (slot, binding) in current.iter_mut().enumerate() {
                    if binding.take().is_some() {
                        unregister(slot);
                    }
                }
                return Err(error);
            }
        }
    }
    Ok(())
}

// Persistence rollback restores verified slots, not inferred configured wishes.
// Failed old slots stay vacant; never roll a failed restore back to the draft.
fn restore_registrations(
    current: &mut ActiveBindings,
    previous: &StandardHotkeyRegistry,
    mut register: impl FnMut(usize, RegistryBinding) -> Result<(), String>,
    mut unregister: impl FnMut(usize),
) -> Result<(), String> {
    let changed: Vec<_> = (0..HOTKEY_IDS.len())
        .filter(|i| current[*i] != previous.bindings[*i])
        .collect();
    for &i in &changed {
        if current[i].take().is_some() {
            unregister(i);
        }
    }
    let mut errors = Vec::new();
    for i in changed {
        if let Some(binding) = previous.bindings[i] {
            match register(i, binding) {
                Ok(()) => current[i] = Some(binding),
                Err(error) => errors.push(error),
            }
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "previous hotkeys only partially restored: {}",
            errors.join("; ")
        ))
    }
}

#[cfg(windows)]
fn native_request<T: Send + 'static>(
    run: impl FnOnce(&mut NativeState, &AppHandle) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let mut guard = hotkey_access()?;
    reap_finished_thread(&mut guard)?;
    let thread = guard
        .as_ref()
        .filter(|thread| !thread.stopping)
        .ok_or("hotkey message thread is not running")?;
    request_on_thread(thread, run)
}

#[cfg(windows)]
pub(crate) fn standard_hotkey_status(
    caller: crate::snipping::coordinator::Caller,
) -> Result<serde_json::Value, String> {
    native_request(move |state, app| {
        registered_settings_window(app, &caller)?;
        state.expire(app);
        Ok(state.status())
    })
}

/// Trusted post-commit response only, never a renderer command. Save already
/// authorized its exact caller before mutation; losing focus after disk commit
/// cannot revoke that successful result. Public status reads remain authorized.
#[cfg(windows)]
pub(crate) fn committed_standard_hotkey_status() -> Result<serde_json::Value, String> {
    native_request(|state, app| {
        state.expire(app);
        Ok(state.status())
    })
}

#[cfg(windows)]
pub(crate) fn register_standard_hotkeys(
    caller: crate::snipping::coordinator::Caller,
    hotkeys: StandardHotkeySettings,
    custom: Vec<CustomHotkey>,
    revision: u64,
) -> Result<StandardHotkeyRegistry, String> {
    let mut next = StandardHotkeyRegistry::from_settings(&hotkeys)?;
    next.custom = custom;
    native_request(move |state, app| {
        registered_settings_window(app, &caller)?;
        state.expire(app);
        if state.revision != revision {
            return Err("Shortcut status changed; refresh and retry Save".into());
        }
        if state.capture.is_some() {
            return Err("End shortcut capture before saving".into());
        }
        let mut previous = state.registry.clone();
        previous.bindings = state.current;
        previous.custom_active = state.custom_active.clone();
        state.fence();
        // One transaction on this thread: release the custom slots that change (so chords can swap between
        // standard and custom bindings), replace the standard slots, then register the new custom ones.
        // Any failure rolls every phase back and reports each failing binding.
        let desired = custom_slots(&next.custom);
        let mut os = Win32HotkeyOs;
        let mut plan = Plan::release(&mut os, &state.custom_active, &desired);
        let standard = replace_registrations(
            &mut state.current,
            next.clone(),
            register_binding,
            unregister_binding,
        );
        state.revision += 1;
        if let Err(error) = standard {
            let lost = plan.rollback(&mut os);
            state.custom_active = surviving(&previous.custom_active, &lost);
            return Err(if lost.is_empty() {
                error
            } else {
                format!(
                    "{error}; could not restore custom shortcut {}; refresh shortcut status",
                    describe_lost(&lost)
                )
            });
        }
        let failed = plan.register(&mut os);
        if !failed.is_empty() {
            let rollback_failed = plan.rollback(&mut os);
            state.custom_active = surviving(&previous.custom_active, &rollback_failed);
            let restored = restore_registrations(
                &mut state.current,
                &previous,
                register_binding,
                unregister_binding,
            );
            let failure = crate::custom_hotkeys::RegistrationFailure {
                failed,
                rollback_failed,
            };
            return Err(match restored {
                Ok(()) => failure.message(),
                Err(error) => format!("{} {error}; refresh shortcut status", failure.message()),
            });
        }
        state.custom_active = plan.active();
        state.custom_reasons.clear();
        state.registry = next;
        Ok(previous)
    })
}

#[cfg(windows)]
pub(crate) fn restore_standard_hotkey_snapshot(
    previous: StandardHotkeyRegistry,
) -> Result<(), String> {
    native_request(move |state, _| {
        state.retire();
        state.fence();
        let result = restore_registrations(
            &mut state.current,
            &previous,
            register_binding,
            unregister_binding,
        );
        let lost = restore_custom_slots(state, &previous.custom_active);
        state.registry = previous;
        state.revision += 1;
        match (result, lost.is_empty()) {
            (result, true) => result,
            (Ok(()), false) => Err(format!(
                "previous custom shortcuts only partially restored: {}",
                describe_lost(&lost)
            )),
            (Err(error), false) => Err(format!(
                "{error}; custom shortcuts only partially restored: {}",
                describe_lost(&lost)
            )),
        }
    })
}

#[cfg(windows)]
pub(crate) fn capture_command(
    caller: crate::snipping::coordinator::Caller,
    operation: &'static str,
    revision: u64,
    lease_id: Option<String>,
) -> Result<serde_json::Value, String> {
    native_request(move |state, app| {
        state.expire(app);
        let eligible = registered_settings_window(app, &caller).is_ok();
        let previous_revision = state.revision;
        let result = state.capture_transition(
            caller,
            operation,
            revision,
            lease_id.as_deref(),
            std::time::Instant::now(),
            eligible,
        );
        if state.revision != previous_revision {
            state.fence();
        }
        result
    })
}

/// Lifecycle callbacks only enqueue retirement: never wait on the UI thread.
#[cfg(windows)]
pub(crate) fn retire_settings_capture() {
    let wake = LIFECYCLE_WAKE
        .get()
        .and_then(|wake| wake.lock().ok()?.clone());
    if let Some((id, sender)) = wake {
        let _ = sender.send(ReplaceRequest {
            run: Box::new(|state, _| state.retire()),
        });
        let _ = unsafe {
            PostThreadMessageW(
                id,
                WM_REPLACE_HOTKEYS,
                Default::default(),
                Default::default(),
            )
        };
    }
}

#[cfg(windows)]
use tauri::Manager;

#[cfg(windows)]
#[rustfmt::skip]
fn dispatch_hotkey(app_handle: &AppHandle, id: i32, registry: &ActiveBindings, search_press: impl FnOnce() -> bool) {
    let Ok(_admission) = crate::graceful_exit::admit_mutation(app_handle) else { return; };
    let Some(index) = HOTKEY_IDS
        .iter()
        .position(|registered_id| *registered_id == id)
    else {
        return;
    };
    let Some(binding) = registry[index] else { return; };
    match binding.action {
        ConfiguredHotkeyAction::Search => {
            // Fallback only: the press reaches SearchDispatch::queue solely when the hook did not observe it
            // (the closure decides), never an emission of its own. Observed presses are never double-toggled.
            let _ = search_press();
        }
        ConfiguredHotkeyAction::Terminal => {
            let _ = app_handle.emit_to(crate::shell_windows::TOP_BAR_LABEL, crate::contracts::events::TERMINAL_TOGGLE_PANEL, ());
        }
        ConfiguredHotkeyAction::StackBrowser => {
            let _ = app_handle.emit_to(
                crate::shell_windows::TOP_BAR_LABEL,
                crate::contracts::events::STACK_BROWSER_TOGGLE,
                (),
            );
        }
        ConfiguredHotkeyAction::Speech => {
            // Capture on the hotkey message thread, before UI delivery can change focus.
            let _ = crate::speech_runtime::toggle_dictation_from_native(app_handle);
        }
        ConfiguredHotkeyAction::Snipping => {
            // Bind foreground intent on the WM_HOTKEY thread, before scheduling
            // can change focus. Capture and the renderer barrier stay off-thread.
            let Some(runtime) = app_handle.try_state::<std::sync::Arc<crate::snipping::runtime::SnipRuntime>>() else { return; };
            let runtime = runtime.inner().clone();
            let Ok(ticket) = runtime.reserve_native_start() else { return; };
            // The runtime owns the blocking task; the RAII ticket releases its
            // reservation on completion or if task creation drops the closure.
            tauri::async_runtime::spawn_blocking(move || { let _ = runtime.run_native_start(ticket); });
        }
        ConfiguredHotkeyAction::ProcessManager => {
            let _ = app_handle.emit_to(tauri::EventTarget::webview_window(crate::contracts::surfaces::BOTTOM_BAR), crate::contracts::events::PROCESS_MANAGER_OPEN_REQUESTED, ());
        }
        ConfiguredHotkeyAction::Settings => {
            let _ = app_handle.emit_to(tauri::EventTarget::webview_window(crate::contracts::surfaces::TOP_BAR), crate::contracts::events::SETTINGS_OPEN_REQUESTED, ());
        }
        ConfiguredHotkeyAction::QuickCommands => {
            let _ = app_handle.emit_to(tauri::EventTarget::webview_window(crate::contracts::surfaces::TOP_BAR), crate::contracts::events::QUICK_COMMANDS_TOGGLE, ());
        }
    }
}

#[cfg(windows)]
fn run_hotkey_thread(
    app_handle: AppHandle,
    requests: mpsc::Receiver<ReplaceRequest>,
    ready: mpsc::SyncSender<Result<u32, String>>,
) {
    let mut message = MSG::default();
    // Force creation of this thread's message queue before publishing its ID.
    unsafe {
        let _ = PeekMessageW(&mut message, None, 0, 0, PM_NOREMOVE);
    }
    let (dispatch, dispatch_worker) = match start_search_dispatch(app_handle.clone()) {
        Ok(dispatcher) => dispatcher,
        Err(error) => {
            let _ = ready.send(Err(error));
            return;
        }
    };
    // The low-level hook lives on its own thread so a slow message loop here (IPC, registration, capture
    // requests) can never make Windows skip the hook; that thread reports ready after its startup reconcile.
    let shared = Arc::new(SearchHookShared::new());
    let _ = shared.dispatch.set(dispatch.clone());
    let hook = match spawn_search_hook_thread(Win32SearchHookInstaller, shared.clone()) {
        Ok(hook) => hook,
        Err(error) => {
            dispatch.retire();
            let _ = dispatch_worker.join();
            let _ = ready.send(Err(error));
            return;
        }
    };
    SEARCH_CONTROL.with(|slot| {
        *slot.borrow_mut() = Some(SearchControl {
            shared: shared.clone(),
            dispatch: dispatch.clone(),
        })
    });
    let mut liveness = HookLiveness::default();
    let mut state = NativeState::new(
        StandardHotkeyRegistry::from_settings(&StandardHotkeySettings::default())
            .expect("valid defaults"),
        [None; 8],
    );
    // Thread-owned timer also drains capture/lifecycle requests when a renderer
    // stalls or a notification post fails. Do not publish readiness without it.
    let timer = unsafe { SetTimer(None, 0, 100, None) };
    if timer == 0 {
        dispatch.retire();
        let _ = hook.stop();
        let hook_panicked = hook.join().is_err();
        SEARCH_CONTROL.with(|slot| *slot.borrow_mut() = None);
        if dispatch_worker.join().is_err() || hook_panicked {
            EXIT_DRAIN_FAILED.store(true, std::sync::atomic::Ordering::Release);
        }
        let _ = ready.send(Err(
            "failed to create hotkey capture retirement timer".into()
        ));
        return;
    }
    let published = ready.send(Ok(unsafe { GetCurrentThreadId() })).is_ok();
    let mut stopping_at: Option<std::time::Instant> = None;
    while published && unsafe { GetMessageW(&mut message, None, 0, 0) }.0 > 0 {
        let expired = state.expire(&app_handle);
        refresh_search_state(&state);
        match message.message {
            WM_REPLACE_HOTKEYS | WM_TIMER => {
                while let Ok(request) = requests.try_recv() {
                    refresh_search_binding(None);
                    (request.run)(&mut state, &app_handle);
                    refresh_search_state(&state);
                }
            }
            WM_HOTKEY => {
                if stopping_at.is_none() && !expired {
                    // A queued event predating capture/retirement/remap is consumed,
                    // never replayed as a later action. Wrapping subtraction handles
                    // Windows' 32-bit uptime rollover.
                    let window = state.capture.as_ref().and_then(|lease| {
                        registered_settings_window(&app_handle, &lease.caller).ok()
                    });
                    let previous_revision = state.revision;
                    let route = state.route_hotkey_observed(
                        message.wParam.0 as i32,
                        message.time,
                        message.lParam.0 as u32,
                        std::time::Instant::now(),
                        window.is_some(),
                    );
                    if state.revision != previous_revision {
                        state.fence();
                    }
                    // Every dispatched (not captured) press tells whether the hook saw it. Search from
                    // WM_HOTKEY is only the fallback for a press the hook never saw: it still goes through
                    // SearchDispatch::queue and the exit admission inside dispatch_hotkey.
                    let press_key = routed_press_key(&state, &route);
                    let observed = press_key
                        .map(|key| shared.observations.observed_recently(key, message.time));
                    watch_hook_liveness(&mut liveness, &hook, observed);
                    match route {
                        HotkeyRoute::Discard => {}
                        HotkeyRoute::Capture(payload) => {
                            if let Some(window) = window {
                                if window
                                    .emit_to(
                                        tauri::EventTarget::webview_window(window.label()),
                                        crate::contracts::events::STANDARD_HOTKEYS_CAPTURE,
                                        payload,
                                    )
                                    .is_err()
                                {
                                    state.retire();
                                }
                            } else {
                                state.retire();
                            }
                        }
                        HotkeyRoute::Dispatch(id) => {
                            dispatch_hotkey(&app_handle, id, &state.current, || {
                                press_key.is_some_and(|key| {
                                    route_search_hotkey(
                                        &shared.observations,
                                        key,
                                        message.time,
                                        || dispatch.queue(),
                                    )
                                })
                            })
                        }
                        HotkeyRoute::DispatchCustom(slot) => {
                            // The press is handed to a blocking worker; the message thread never waits. The
                            // executor takes the exit admission itself.
                            if let Some(custom) = state.registry.custom.get(slot) {
                                crate::shell_executor::spawn_hotkey_action(
                                    app_handle.clone(),
                                    custom.action,
                                    custom.target.clone(),
                                );
                            }
                        }
                    }
                    refresh_search_state(&state);
                }
            }
            WM_STOP_HOTKEYS => {
                stopping_at = Some(std::time::Instant::now());
                dispatch.retire();
                refresh_search_binding(None);
                break;
            }
            _ => {}
        }
    }
    // Opaque requests still queued are dropped, so their callers fail rather than
    // mutating native state after stop.
    drop(requests);
    state.retire();
    let _ = unsafe { KillTimer(None, timer) };
    // Stop order: retire the dispatcher, clear the binding, give a held trigger key a bounded chance to be
    // released through the hook, then stop and join the hook thread before the dispatcher is finished.
    dispatch.retire();
    refresh_search_binding(None);
    // The 250 ms drain budget counts from the stop request, not from when this thread got here.
    let budget = std::time::Duration::from_millis(250)
        .saturating_sub(stopping_at.map_or(std::time::Duration::ZERO, |at| at.elapsed()));
    if !wait_owned_drained(&shared, budget) {
        tracing::warn!(
            "Search trigger key still held at hook shutdown; releasing it with the hook"
        );
    }
    // If the stop post fails, the hook thread's retirement timer and stop flag still end it.
    let _ = hook.stop();
    let hook_panicked = hook.join().is_err();
    SEARCH_CONTROL.with(|slot| *slot.borrow_mut() = None);
    for slot in std::mem::take(&mut state.custom_active) {
        Win32HotkeyOs.unregister(slot.native_id);
    }
    for (index, binding) in state.current.iter().enumerate() {
        if binding.is_some() {
            let outcome = release_bounded(
                || {
                    // SAFETY: unregisters an id this thread registered; an already-gone id counts as released.
                    attempt_from_result(unsafe { UnregisterHotKey(None, HOTKEY_IDS[index]) })
                },
                pause_between_attempts,
            );
            if let ReleaseOutcome::GaveUp {
                attempts,
                last_error,
            } = outcome
            {
                tracing::warn!(
                    "hotkey {} release gave up after {attempts} attempts (error {last_error})",
                    HOTKEY_IDS[index]
                );
            }
        }
    }
    // Retired queued work cannot be admitted; a pre-retirement permit may
    // finish before this thread is reaped and another install can begin.
    if dispatch_worker.join().is_err() || hook_panicked {
        EXIT_DRAIN_FAILED.store(true, std::sync::atomic::Ordering::Release);
    }
}

#[cfg(windows)]
fn request_replacement(
    thread: &HotkeyThread,
    registry: StandardHotkeyRegistry,
) -> Result<(), String> {
    request_on_thread(thread, move |state, _| {
        state.retire();
        state.fence();
        let mut registry = registry;
        registry.custom = state.registry.custom.clone();
        let result = replace_registrations(
            &mut state.current,
            registry.clone(),
            register_binding,
            unregister_binding,
        );
        if result.is_ok() {
            state.registry = registry;
        }
        state.revision += 1;
        result
    })
}

#[cfg(windows)]
fn request_on_thread<T: Send + 'static>(
    thread: &HotkeyThread,
    run: impl FnOnce(&mut NativeState, &AppHandle) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let (result_tx, result_rx) = mpsc::sync_channel(1);
    let cancelled = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let request_cancelled = cancelled.clone();
    thread
        .sender
        .send(ReplaceRequest {
            run: Box::new(move |state, app| {
                if request_cancelled.load(std::sync::atomic::Ordering::Acquire) {
                    return;
                }
                let result = run(state, app);
                // Refresh before publishing capture/save ACKs, on failure too.
                refresh_search_state(state);
                if result_tx.send(result).is_err() {
                    state.retire();
                    refresh_search_state(state);
                }
            }),
        })
        .map_err(|_| "hotkey message thread stopped".to_string())?;
    let notified = unsafe {
        PostThreadMessageW(
            thread.id,
            WM_REPLACE_HOTKEYS,
            Default::default(),
            Default::default(),
        )
    };
    if let Err(error) = notified {
        cancelled.store(true, std::sync::atomic::Ordering::Release);
        // The independent timer also drains requests if notification fails.
        let _ = thread.sender.send(ReplaceRequest {
            run: Box::new(|state, _| state.retire()),
        });
        return Err(format!("failed to notify hotkey message thread: {error}"));
    }
    result_rx
        .recv()
        .map_err(|_| "hotkey message thread stopped".to_string())?
}

#[cfg(windows)]
pub fn install_windows_key_hook(
    app_handle: AppHandle,
    hotkeys: StandardHotkeySettings,
) -> Result<(), String> {
    install_loaded_windows_key_hook(app_handle, hotkeys, MissingHotkeys::default(), Vec::new())
}
#[cfg(windows)]
pub(crate) fn install_loaded_windows_key_hook(
    app_handle: AppHandle,
    hotkeys: StandardHotkeySettings,
    missing: MissingHotkeys,
    custom: Vec<CustomHotkey>,
) -> Result<(), String> {
    if EXIT_RETIRED.load(std::sync::atomic::Ordering::Acquire) {
        return Err("Hotkeys are retired for shutdown".into());
    }
    let mut registry = StandardHotkeyRegistry::from_migration(&hotkeys, missing)?;
    registry.custom = custom;
    let mut guard = hotkey_access()?;
    reap_finished_thread(&mut guard)?;
    if let Some(state) = guard.as_ref() {
        return if state.stopping {
            Err("hotkey message thread is still stopping; cannot install".into())
        } else {
            Ok(())
        };
    }
    let (sender, requests) = mpsc::channel();
    let (ready_tx, ready_rx) = mpsc::sync_channel(1);
    let worker = thread::Builder::new()
        .name("jasonshell-hotkeys".into())
        .spawn(move || run_hotkey_thread(app_handle, requests, ready_tx))
        .map_err(|error| format!("failed to start hotkey thread: {error}"))?;
    let id = match ready_rx.recv() {
        Ok(Ok(id)) => id,
        result => {
            let _ = worker.join();
            return Err(match result {
                Ok(Err(error)) => error,
                _ => "hotkey message thread failed to start".into(),
            });
        }
    };
    let state = HotkeyThread {
        id,
        sender,
        worker,
        stopping: false,
    };
    if let Err(error) = request_on_thread(&state, move |state, _| {
        let result = install_migrated_registrations(
            &mut state.current,
            &registry,
            register_binding,
            unregister_binding,
        );
        if result.is_ok() {
            // At startup a chord another application owns leaves that one shortcut inactive with a reason;
            // only an explicit Save is all-or-nothing.
            let mut os = Win32HotkeyOs;
            for slot in custom_slots(&registry.custom) {
                match os.register(slot.native_id, &slot.binding) {
                    Ok(()) => state.custom_active.push(slot),
                    Err(reason) => {
                        state.custom_reasons.insert(slot.native_id, reason);
                    }
                }
            }
        }
        state.registry = registry;
        state.fence();
        state.revision += 1;
        result
    }) {
        *guard = Some(state);
        let cleanup = stop_hotkey_thread(&mut guard);
        return Err(match cleanup {
            Ok(()) => error,
            Err(cleanup_error) => format!("{error}; {cleanup_error}"),
        });
    }
    *guard = Some(state);
    if let Some(state) = guard.as_ref() {
        *LIFECYCLE_WAKE
            .get_or_init(|| Mutex::new(None))
            .lock()
            .map_err(|_| "hotkey lifecycle lock is poisoned")? =
            Some((state.id, state.sender.clone()));
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn install_windows_key_hook(
    _app_handle: (),
    hotkeys: StandardHotkeySettings,
) -> Result<(), String> {
    StandardHotkeyRegistry::from_settings(&hotkeys).map(|_| ())
}

#[cfg(windows)]
pub fn configure_standard_hotkeys(
    _app_handle: &AppHandle,
    hotkeys: &StandardHotkeySettings,
) -> Result<(), String> {
    let registry = StandardHotkeyRegistry::from_settings(hotkeys)?;
    configure_registry(registry)
}
/// Only trusted transaction rollback invokes the legacy exception; normal updates
/// always build a strict registry before requesting any native registration.
#[cfg(windows)]
pub(crate) fn restore_loaded_standard_hotkeys(
    _app: &AppHandle,
    hotkeys: &StandardHotkeySettings,
) -> Result<(), String> {
    configure_registry(StandardHotkeyRegistry::from_loaded_settings(hotkeys, true)?)
}
#[cfg(windows)]
fn configure_registry(registry: StandardHotkeyRegistry) -> Result<(), String> {
    let mut guard = hotkey_access()?;
    reap_finished_thread(&mut guard)?;
    let thread = guard
        .as_ref()
        .ok_or_else(|| "hotkey message thread is not running".to_string())?;
    if thread.stopping {
        return Err("hotkey message thread is stopping".into());
    }
    request_replacement(thread, registry)
}
#[cfg(not(windows))]
pub(crate) fn restore_loaded_standard_hotkeys(
    _app: &tauri::AppHandle,
    hotkeys: &StandardHotkeySettings,
) -> Result<(), String> {
    StandardHotkeyRegistry::from_loaded_settings(hotkeys, true).map(|_| ())
}

#[cfg(test)]
include!("../tests/fixtures/snipping_registry_acceptance.rs");

#[cfg(test)]
include!("../tests/fixtures/seven_hotkey_registry_acceptance.rs");

#[cfg(test)]
include!("../tests/fixtures/search_hotkey_ownership.rs");

#[cfg(test)]
include!("../tests/fixtures/custom_hotkey_registry_acceptance.rs");

#[cfg(all(test, windows))]
#[path = "search_hook_watchdog_tests.rs"]
mod search_hook_watchdog_tests;

#[cfg(not(windows))]
pub fn configure_standard_hotkeys(
    _app_handle: &tauri::AppHandle,
    hotkeys: &StandardHotkeySettings,
) -> Result<(), String> {
    StandardHotkeyRegistry::from_settings(hotkeys).map(|_| ())
}

#[cfg(windows)]
fn reap_finished_thread(guard: &mut Option<HotkeyThread>) -> Result<(), String> {
    if guard
        .as_ref()
        .is_some_and(|state| state.worker.is_finished())
    {
        let state = guard.take().expect("finished worker was present");
        state
            .worker
            .join()
            .map_err(|_| "hotkey message thread panicked".to_string())?;
    }
    Ok(())
}

#[cfg(windows)]
fn stop_hotkey_thread(guard: &mut Option<HotkeyThread>) -> Result<(), String> {
    reap_finished_thread(guard)?;
    let Some(state) = guard.as_mut() else {
        return Ok(());
    };
    // On post failure or timeout, retain ownership for another attempt. Joining an
    // unnotified GetMessageW thread would hang shutdown indefinitely.
    unsafe {
        PostThreadMessageW(
            state.id,
            WM_STOP_HOTKEYS,
            Default::default(),
            Default::default(),
        )
    }
    .map_err(|error| format!("failed to stop hotkey message thread: {error}"))?;
    state.stopping = true;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while !state.worker.is_finished() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    if !state.worker.is_finished() {
        return Err(
            "hotkey message thread did not stop within two seconds; retaining handle for retry"
                .into(),
        );
    }
    reap_finished_thread(guard)
}

#[cfg(windows)]
pub fn uninstall_windows_key_hook() {
    match hotkey_access() {
        Ok(mut guard) => {
            if let Some(wake) = LIFECYCLE_WAKE.get() {
                if let Ok(mut wake) = wake.lock() {
                    *wake = None;
                }
            }
            if let Err(error) = stop_hotkey_thread(&mut guard) {
                tracing::warn!("{}", crate::observability::one_line(&error));
            }
        }
        Err(error) => tracing::warn!(
            "cannot stop hotkey message thread: {}",
            crate::observability::one_line(&error)
        ),
    }
}

#[cfg(windows)]
pub(crate) fn stop_and_drain_hotkeys() -> Result<crate::graceful_exit::DrainReceipt, String> {
    EXIT_RETIRED.store(true, std::sync::atomic::Ordering::Release);
    retire_settings_capture();
    let mut guard = hotkey_access()?;
    if let Some(wake) = LIFECYCLE_WAKE.get() {
        *wake
            .lock()
            .map_err(|_| "Hotkey lifecycle ownership unavailable")? = None;
    }
    if let Err(error) = stop_hotkey_thread(&mut guard) {
        if guard.is_none() {
            EXIT_DRAIN_FAILED.store(true, std::sync::atomic::Ordering::Release);
        }
        return Err(error);
    }
    if EXIT_DRAIN_FAILED.load(std::sync::atomic::Ordering::Acquire) {
        return Err("Hotkey worker completion failed".into());
    }
    Ok(crate::graceful_exit::DrainReceipt { finished: true })
}

#[cfg(not(windows))]
pub fn uninstall_windows_key_hook() {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::CanonicalHotkeyBinding;

    #[test]
    fn defaults_map_all_five_distinct_actions_and_virtual_keys() {
        let registry =
            StandardHotkeyRegistry::from_settings(&StandardHotkeySettings::default()).unwrap();
        assert_eq!(registry.bindings[0].unwrap().key, space_virtual_key());
        assert_eq!(registry.bindings[1].unwrap().key, backquote_virtual_key());
        assert_eq!(registry.bindings[2].unwrap().key, one_virtual_key());
        assert_eq!(registry.bindings[3].unwrap().key, b'D' as u32);
        assert_eq!(
            registry.bindings[3].unwrap().action,
            ConfiguredHotkeyAction::Speech
        );
        assert_eq!(registry.bindings[4].unwrap().key, b'S' as u32);
        assert_eq!(
            registry.bindings[4].unwrap().action,
            ConfiguredHotkeyAction::Snipping
        );
    }

    #[test]
    fn remaps_ascii_keys_and_rejects_duplicate_chords() {
        let mut settings = StandardHotkeySettings::default();
        settings.search = CanonicalHotkeyBinding("ctrl+k".into());
        assert_eq!(
            StandardHotkeyRegistry::from_settings(&settings)
                .unwrap()
                .bindings[0]
                .unwrap()
                .key,
            b'K' as u32
        );
        settings.speech_transcription = CanonicalHotkeyBinding("CONTROL+K".into());
        assert!(StandardHotkeyRegistry::from_settings(&settings).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn failed_replacement_preserves_verified_restored_bindings_and_reports_missing_one() {
        let old =
            StandardHotkeyRegistry::from_settings(&StandardHotkeySettings::default()).unwrap();
        let mut next_settings = StandardHotkeySettings::default();
        next_settings.search = CanonicalHotkeyBinding("Ctrl+K".into());
        next_settings.terminal = CanonicalHotkeyBinding("Alt+9".into());
        let next = StandardHotkeyRegistry::from_settings(&next_settings).unwrap();
        let mut active = old.bindings;
        let mut attempts = 0;
        let error = replace_registrations(
            &mut active,
            next,
            |_, _| {
                attempts += 1;
                match attempts {
                    2 => Err("new chord occupied".into()),
                    3 => Err("old chord claimed during rollback".into()),
                    _ => Ok(()),
                }
            },
            |_| {},
        )
        .unwrap_err();
        assert!(error.contains("new chord occupied"));
        assert!(error.contains("old chord claimed during rollback"));
        assert_eq!(active[0], None);
        assert_eq!(active[1], old.bindings[1]);
        assert_eq!(active[2], old.bindings[2]);
        assert_eq!(active[3], old.bindings[3]);
        assert_eq!(active[4], old.bindings[4]);
    }

    #[cfg(windows)]
    #[test]
    fn timed_out_stop_followed_by_late_finish_is_reaped_before_reinstall() {
        let (release, wait) = mpsc::sync_channel::<()>(0);
        let (sender, _) = mpsc::channel();
        let worker = thread::spawn(move || {
            let _ = wait.recv();
        });
        let mut state = Some(HotkeyThread {
            id: 0,
            sender,
            worker,
            stopping: true,
        });
        assert!(reap_finished_thread(&mut state).is_ok());
        assert!(state.as_ref().is_some_and(|thread| thread.stopping));
        release.send(()).unwrap();
        // Synchronize without a sleep: join availability is observed by the same
        // predicate used in production before accepting a retained worker.
        while !state.as_ref().unwrap().worker.is_finished() {
            thread::yield_now();
        }
        reap_finished_thread(&mut state).unwrap();
        assert!(state.is_none(), "a new install must now spawn a worker");
    }
}
