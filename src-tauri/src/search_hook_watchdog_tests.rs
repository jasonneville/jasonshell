//! WIN-11 / WIN-12 RED contract for the Search keyboard-hook watchdog.
//! Included from windows_key_hook.rs as `#[cfg(all(test, windows))] #[path = "search_hook_watchdog_tests.rs"] mod
//! search_hook_watchdog_tests;`, so every item below must be nameable through `use super::*` (private items of
//! windows_key_hook.rs, or `use`-re-exports of a new submodule).
//!
//! SAFETY OF THIS FILE: never installs a real hook, never creates windows, never reads/injects keyboard input.
//! The only OS objects are plain test threads with a message queue (PostThreadMessageW to a private thread id).
//!
//! Required API (names and signatures are the contract):
//!   fn pack_binding(generation: u32, preheld: bool, binding: Option<RegistryBinding>) -> u64
//!   fn unpack_binding(word: u64) -> (u32, bool, Option<RegistryBinding>)       // action is always Search
//!   struct SearchObservations; ::new(); record_down(&self, vk: u32, time: u32); observed_recently(&self, vk, message_time) -> bool
//!   struct SearchHookShared; ::new() -> Self; pub observations: SearchObservations; pub any_owned: AtomicBool
//!   fn wait_owned_drained(shared: &SearchHookShared, timeout: Duration) -> bool
//!   fn callback_is_fresh(now: u32, event_time: u32) -> bool
//!   fn search_hotkey_decision(observed: bool) -> bool
//!   fn route_search_hotkey(obs: &SearchObservations, key: u32, message_time: u32, queue: impl FnOnce() -> bool) -> bool
//!   enum LivenessAction { None, Reinstall }; struct HookLiveness: Default;
//!       on_hotkey(&mut self, observed: bool, fg: ForegroundPrivilege, now: Instant) -> LivenessAction
//!   fn resync_held(held: [bool; 256], owned: [bool; 256], sampled: [bool; 256]) -> [bool; 256]
//!   SearchDispatch::new(id: u32) -> SearchDispatch   (fields pending/retired/emission_gate keep their meaning)
//!   trait SearchHookInstaller: Send + 'static { fn install(&mut self) -> Result<isize, u32>; fn release(&mut self, handle: isize) -> ReleaseAttempt; }
//!   fn spawn_search_hook_thread<I: SearchHookInstaller>(installer: I, shared: Arc<SearchHookShared>) -> Result<SearchHookThread, String>
//!   SearchHookThread::{reinstall(&self) -> bool, stop(&self) -> bool, join(self) -> std::thread::Result<()>}
use super::*;
use crate::foreground_privilege::ForegroundPrivilege as Fg;
use crate::native_release::{ReleaseAttempt, RELEASE_ATTEMPTS};
use std::sync::atomic::{AtomicU32, AtomicUsize};
use std::time::{Duration, Instant};

fn wait_until(what: &str, limit: Duration, mut cond: impl FnMut() -> bool) {
    let deadline = Instant::now() + limit;
    while !cond() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(1));
    }
}

fn search_binding(chord: &str) -> RegistryBinding {
    registry_binding(chord, ConfiguredHotkeyAction::Search).unwrap()
}

// ---------------------------------------------------------------------------------------------------------
// Packed binding word
// ---------------------------------------------------------------------------------------------------------
mod binding_word {
    use super::*;

    #[test]
    fn roundtrips_every_modifier_key_preheld_and_generation_extreme() {
        for modifier in [HotkeyModifier::Ctrl, HotkeyModifier::Alt] {
            for key in [0_u32, 1, 0x20, 0x41, 0x5a, 0xdc, 0xff] {
                for preheld in [false, true] {
                    for generation in [0_u32, 1, 0x7fff_ffff, u32::MAX] {
                        let binding = RegistryBinding {
                            modifier,
                            key,
                            action: ConfiguredHotkeyAction::Search,
                        };
                        let word = pack_binding(generation, preheld, Some(binding));
                        assert_eq!(
                            unpack_binding(word),
                            (generation, preheld, Some(binding)),
                            "{modifier:?} key={key:#x} preheld={preheld} gen={generation}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn absent_binding_roundtrips_and_keeps_generation_and_preheld() {
        for generation in [0_u32, 9, u32::MAX] {
            let word = pack_binding(generation, true, None);
            assert_eq!(unpack_binding(word), (generation, true, None));
            let word = pack_binding(generation, false, None);
            assert_eq!(unpack_binding(word), (generation, false, None));
        }
    }

    #[test]
    fn a_new_generation_always_changes_the_word_even_for_the_same_binding() {
        let binding = Some(search_binding("Ctrl+Space"));
        assert_ne!(
            pack_binding(1, false, binding),
            pack_binding(2, false, binding)
        );
        assert_ne!(
            pack_binding(1, false, binding),
            pack_binding(1, true, binding)
        );
        assert_ne!(
            pack_binding(1, false, binding),
            pack_binding(1, false, None)
        );
    }
}

// ---------------------------------------------------------------------------------------------------------
// Observations and the 1000 ms before / 100 ms after window (wrapping)
// ---------------------------------------------------------------------------------------------------------
mod observations {
    use super::*;
    const SPACE: u32 = 0x20;

    #[test]
    fn never_recorded_key_is_not_observed_even_at_time_zero() {
        let obs = SearchObservations::new();
        assert!(!obs.observed_recently(SPACE, 0));
        assert!(!obs.observed_recently(SPACE, 5_000));
    }

    #[test]
    fn window_boundaries_are_1000_before_and_100_after() {
        let obs = SearchObservations::new();
        obs.record_down(SPACE, 5_000);
        // message_time - 1000 <= down <= message_time + 100
        assert!(obs.observed_recently(SPACE, 5_000), "same tick");
        assert!(
            obs.observed_recently(SPACE, 6_000),
            "down 1000 ms before the message"
        );
        assert!(
            !obs.observed_recently(SPACE, 6_001),
            "down 1001 ms before the message"
        );
        assert!(
            obs.observed_recently(SPACE, 4_900),
            "down 100 ms after the message"
        );
        assert!(
            !obs.observed_recently(SPACE, 4_899),
            "down 101 ms after the message"
        );
    }

    #[test]
    fn window_is_correct_across_the_32_bit_tick_rollover() {
        let obs = SearchObservations::new();
        // Down just before rollover, message just after it.
        obs.record_down(SPACE, u32::MAX - 99); // 100 ms before wrap
        assert!(
            obs.observed_recently(SPACE, 0),
            "message 100 ms after, across the wrap"
        );
        assert!(obs.observed_recently(SPACE, 900), "1000 ms after the down");
        assert!(!obs.observed_recently(SPACE, 901), "1001 ms after the down");
        // Down just after rollover, message just before it (down is 'in the future' by <= 100 ms).
        let obs = SearchObservations::new();
        obs.record_down(SPACE, 50);
        assert!(
            obs.observed_recently(SPACE, u32::MAX - 49),
            "down 100 ms after the message"
        );
        assert!(
            !obs.observed_recently(SPACE, u32::MAX - 50),
            "down 101 ms after the message"
        );
        // Down at exactly 0 must still count as recorded.
        let obs = SearchObservations::new();
        obs.record_down(SPACE, 0);
        assert!(obs.observed_recently(SPACE, 0));
    }

    #[test]
    fn latest_down_wins_and_keys_are_independent() {
        let obs = SearchObservations::new();
        obs.record_down(SPACE, 100);
        obs.record_down(SPACE, 90_000);
        assert!(
            !obs.observed_recently(SPACE, 1_050),
            "older down was replaced"
        );
        assert!(obs.observed_recently(SPACE, 90_050));
        assert!(
            !obs.observed_recently(b'K' as u32, 90_050),
            "another key is unaffected"
        );
    }

    #[test]
    fn out_of_range_virtual_keys_are_ignored_without_panicking() {
        let obs = SearchObservations::new();
        obs.record_down(256, 10);
        obs.record_down(u32::MAX, 10);
        assert!(!obs.observed_recently(256, 10));
        assert!(!obs.observed_recently(u32::MAX, 10));
    }

    #[test]
    fn recording_is_visible_across_threads_without_locks() {
        let obs = Arc::new(SearchObservations::new());
        let writer = {
            let obs = obs.clone();
            thread::spawn(move || obs.record_down(SPACE, 777))
        };
        writer.join().unwrap();
        assert!(obs.observed_recently(SPACE, 777));
    }
}

// ---------------------------------------------------------------------------------------------------------
// Late-callback freshness (149/150/151 ms, wrapping)
// ---------------------------------------------------------------------------------------------------------
mod freshness {
    use super::*;

    #[test]
    fn boundary_is_150_ms() {
        assert!(callback_is_fresh(10_000, 10_000));
        assert!(callback_is_fresh(10_149, 10_000), "149 ms");
        assert!(callback_is_fresh(10_150, 10_000), "150 ms");
        assert!(!callback_is_fresh(10_151, 10_000), "151 ms");
        assert!(!callback_is_fresh(20_000, 10_000));
    }

    #[test]
    fn wrapping_arithmetic_across_rollover() {
        // event 49 ms before the wrap, now 101 ms after it => 150 ms old.
        assert!(callback_is_fresh(100, u32::MAX - 49));
        assert!(!callback_is_fresh(101, u32::MAX - 49));
        assert!(callback_is_fresh(0, u32::MAX), "1 ms old across the wrap");
    }

    #[test]
    fn an_event_stamped_slightly_in_the_future_is_fresh_not_stale() {
        // GetTickCount is coarser than the hook time stamp; a small negative age must not be treated as 4 billion ms.
        assert!(callback_is_fresh(1_000, 1_005));
        assert!(callback_is_fresh(0, 15));
    }
}

// ---------------------------------------------------------------------------------------------------------
// WIN-12 Search via WM_HOTKEY decision and message-thread routing
// ---------------------------------------------------------------------------------------------------------
mod search_via_hotkey {
    use super::*;
    const SPACE: u32 = 0x20;

    #[test]
    fn decision_dispatches_only_when_the_hook_did_not_observe_the_press() {
        assert!(search_hotkey_decision(false));
        assert!(!search_hotkey_decision(true));
    }

    #[test]
    fn observed_press_is_never_double_toggled_even_when_the_hook_passed_it() {
        // Hook observed (and deliberately passed: pending delivery, preheld trigger, wrong modifiers, injected).
        let obs = SearchObservations::new();
        obs.record_down(SPACE, 5_000);
        let mut queued = 0;
        assert!(!route_search_hotkey(&obs, SPACE, 5_020, || {
            queued += 1;
            true
        }));
        assert_eq!(
            queued, 0,
            "observed press must not reach SearchDispatch::queue"
        );
    }

    #[test]
    fn unobserved_press_queues_exactly_once_through_the_same_dispatch() {
        let obs = SearchObservations::new();
        let mut queued = 0;
        assert!(route_search_hotkey(&obs, SPACE, 5_020, || {
            queued += 1;
            true
        }));
        assert_eq!(queued, 1);
        // A rejected queue (paused/retired/pending) is reported, not retried or forced.
        assert!(!route_search_hotkey(&obs, SPACE, 5_020, || false));
    }

    #[test]
    fn a_stale_observation_outside_the_window_does_not_suppress_a_later_press() {
        let obs = SearchObservations::new();
        obs.record_down(SPACE, 1_000);
        let mut queued = 0;
        assert!(route_search_hotkey(&obs, SPACE, 2_001, || {
            queued += 1;
            true
        }));
        assert_eq!(queued, 1, "down 1001 ms earlier is outside the window");
    }

    #[test]
    fn observation_is_per_bound_key() {
        let obs = SearchObservations::new();
        obs.record_down(b'K' as u32, 5_000);
        let mut queued = 0;
        route_search_hotkey(&obs, SPACE, 5_010, || {
            queued += 1;
            true
        });
        assert_eq!(queued, 1, "a K press must not mask a Space hotkey");
    }

    #[test]
    fn queue_rules_hold_for_a_hotkey_sourced_press_paused_retired_and_single_pending() {
        let harness = DispatchHarness::start();
        let dispatch = harness.dispatch.clone();
        let obs = SearchObservations::new();

        // Paused (capture lease): rejected, nothing pending.
        dispatch.emission_gate.fetch_or(4, Ordering::SeqCst);
        assert!(!route_search_hotkey(&obs, SPACE, 100, || dispatch.queue()));
        assert!(!dispatch.pending.load(Ordering::SeqCst));
        dispatch.emission_gate.fetch_and(!4, Ordering::SeqCst);

        // Normal: one delivery; a second hotkey before delivery is single-pending.
        assert!(route_search_hotkey(&obs, SPACE, 100, || dispatch.queue()));
        assert!(!route_search_hotkey(&obs, SPACE, 100, || dispatch.queue()));
        harness.sync();
        assert_eq!(harness.emitted.load(Ordering::SeqCst), 1);
        assert!(!dispatch.pending.load(Ordering::SeqCst));

        // Retired: rejected for good.
        dispatch.retire();
        assert!(!route_search_hotkey(&obs, SPACE, 100, || dispatch.queue()));
        harness.sync();
        assert_eq!(harness.emitted.load(Ordering::SeqCst), 1);
        harness.stop();
    }
}

// ---------------------------------------------------------------------------------------------------------
// Liveness: reinstall policy
// ---------------------------------------------------------------------------------------------------------
mod liveness {
    use super::*;

    fn at(base: Instant, ms: u64) -> Instant {
        base + Duration::from_millis(ms)
    }

    #[test]
    fn observed_press_never_triggers_reinstall() {
        let mut live = HookLiveness::default();
        let base = Instant::now();
        for fg in [Fg::Same, Fg::Higher, Fg::Unknown] {
            assert_eq!(
                live.on_hotkey(true, fg, base),
                LivenessAction::None,
                "{fg:?}"
            );
        }
    }

    #[test]
    fn unobserved_with_higher_foreground_is_expected_uipi_blindness() {
        let mut live = HookLiveness::default();
        let base = Instant::now();
        assert_eq!(
            live.on_hotkey(false, Fg::Higher, base),
            LivenessAction::None
        );
        assert_eq!(
            live.on_hotkey(false, Fg::Higher, at(base, 120_000)),
            LivenessAction::None
        );
    }

    #[test]
    fn unobserved_with_same_or_unknown_foreground_reinstalls_immediately_the_first_time() {
        for fg in [Fg::Same, Fg::Unknown] {
            let mut live = HookLiveness::default();
            assert_eq!(
                live.on_hotkey(false, fg, Instant::now()),
                LivenessAction::Reinstall,
                "{fg:?}"
            );
        }
    }

    #[test]
    fn reinstall_is_rate_limited_to_once_per_30_seconds() {
        let mut live = HookLiveness::default();
        let t0 = Instant::now();
        assert_eq!(
            live.on_hotkey(false, Fg::Same, t0),
            LivenessAction::Reinstall
        );
        assert_eq!(
            live.on_hotkey(false, Fg::Same, at(t0, 1)),
            LivenessAction::None
        );
        assert_eq!(
            live.on_hotkey(false, Fg::Unknown, at(t0, 29_999)),
            LivenessAction::None,
            "29.999 s"
        );
        assert_eq!(
            live.on_hotkey(false, Fg::Same, at(t0, 30_000)),
            LivenessAction::Reinstall,
            "30 s"
        );
        // The limiter restarts from the last reinstall, not from the suppressed attempts.
        assert_eq!(
            live.on_hotkey(false, Fg::Same, at(t0, 59_999)),
            LivenessAction::None
        );
        assert_eq!(
            live.on_hotkey(false, Fg::Same, at(t0, 60_000)),
            LivenessAction::Reinstall
        );
    }

    #[test]
    fn higher_and_observed_presses_do_not_consume_the_reinstall_budget() {
        let mut live = HookLiveness::default();
        let t0 = Instant::now();
        assert_eq!(live.on_hotkey(false, Fg::Higher, t0), LivenessAction::None);
        assert_eq!(live.on_hotkey(true, Fg::Same, t0), LivenessAction::None);
        assert_eq!(
            live.on_hotkey(false, Fg::Same, t0),
            LivenessAction::Reinstall,
            "budget untouched by Higher/observed presses"
        );
    }
}

// ---------------------------------------------------------------------------------------------------------
// Stuck-key resync
// ---------------------------------------------------------------------------------------------------------
mod resync {
    use super::*;
    const CTRL: usize = 0xa2;
    const SPACE: usize = 0x20;

    fn keys(down: &[usize]) -> [bool; 256] {
        let mut set = [false; 256];
        for key in down {
            set[*key] = true;
        }
        set
    }

    #[test]
    fn clears_a_held_modifier_the_os_reports_up() {
        // Ctrl-up swallowed by an elevated window: hook still thinks Ctrl is down.
        let out = resync_held(keys(&[CTRL]), keys(&[]), keys(&[]));
        assert!(!out[CTRL]);
    }

    #[test]
    fn keeps_a_held_key_the_os_still_reports_down() {
        let out = resync_held(keys(&[CTRL]), keys(&[]), keys(&[CTRL]));
        assert!(out[CTRL]);
    }

    #[test]
    fn never_clears_an_owned_key_even_when_sampled_up() {
        let out = resync_held(keys(&[SPACE]), keys(&[SPACE]), keys(&[]));
        assert!(
            out[SPACE],
            "owned release must still be consumed by the hook"
        );
    }

    #[test]
    fn never_sets_a_bit() {
        let out = resync_held(keys(&[]), keys(&[]), keys(&[CTRL, SPACE]));
        assert_eq!(out, [false; 256]);
        let out = resync_held(keys(&[]), keys(&[SPACE]), keys(&[SPACE]));
        assert_eq!(out, [false; 256]);
    }

    #[test]
    fn mixed_state_changes_only_stale_unowned_bits() {
        let held = keys(&[CTRL, SPACE, 0x41]);
        let owned = keys(&[SPACE]);
        let sampled = keys(&[0x41]);
        let out = resync_held(held, owned, sampled);
        assert_eq!(out, keys(&[SPACE, 0x41]));
    }
}

// ---------------------------------------------------------------------------------------------------------
// Owned-key drain wait on stop
// ---------------------------------------------------------------------------------------------------------
mod drain {
    use super::*;

    #[test]
    fn returns_true_at_once_when_nothing_is_owned() {
        let shared = SearchHookShared::new();
        let start = Instant::now();
        assert!(wait_owned_drained(&shared, Duration::from_millis(250)));
        assert!(start.elapsed() < Duration::from_millis(200));
    }

    #[test]
    fn returns_true_as_soon_as_an_owned_key_is_released() {
        let shared = Arc::new(SearchHookShared::new());
        shared.any_owned.store(true, Ordering::SeqCst);
        let releaser = {
            let shared = shared.clone();
            thread::spawn(move || {
                thread::sleep(Duration::from_millis(20));
                shared.any_owned.store(false, Ordering::SeqCst);
            })
        };
        let start = Instant::now();
        assert!(wait_owned_drained(&shared, Duration::from_millis(250)));
        assert!(
            start.elapsed() < Duration::from_millis(240),
            "must not run the full timeout"
        );
        releaser.join().unwrap();
    }

    #[test]
    fn gives_up_after_the_timeout_instead_of_blocking_shutdown() {
        let shared = SearchHookShared::new();
        shared.any_owned.store(true, Ordering::SeqCst);
        let start = Instant::now();
        assert!(!wait_owned_drained(&shared, Duration::from_millis(100)));
        let waited = start.elapsed();
        assert!(waited >= Duration::from_millis(90), "waited {waited:?}");
        assert!(
            waited < Duration::from_millis(1_000),
            "bounded, waited {waited:?}"
        );
    }
}

// ---------------------------------------------------------------------------------------------------------
// SearchDispatch: queue vs pause/resume/admit interleavings
// ---------------------------------------------------------------------------------------------------------
const WM_TEST_SYNC: u32 = WM_APP + 90;
const WM_TEST_STOP: u32 = WM_APP + 91;

/// A real message thread that plays the Search dispatcher worker: it admits and "emits" (counts) on
/// WM_SEARCH_TOGGLE exactly like start_search_dispatch does, without a Tauri app.
struct DispatchHarness {
    dispatch: Arc<SearchDispatch>,
    emitted: Arc<AtomicUsize>,
    synced: Arc<AtomicU32>,
    thread_id: u32,
    worker: Option<JoinHandle<()>>,
}

impl DispatchHarness {
    fn start() -> Self {
        let emitted = Arc::new(AtomicUsize::new(0));
        let synced = Arc::new(AtomicU32::new(0));
        let (ready, wait) = mpsc::channel();
        let (e, s) = (emitted.clone(), synced.clone());
        let worker = thread::spawn(move || {
            let mut message = MSG::default();
            unsafe {
                let _ = PeekMessageW(&mut message, None, 0, 0, PM_NOREMOVE);
            }
            let id = unsafe { GetCurrentThreadId() };
            let dispatch = Arc::new(SearchDispatch::new(id));
            ready.send((id, dispatch.clone())).unwrap();
            while unsafe { GetMessageW(&mut message, None, 0, 0) }.0 > 0 {
                match message.message {
                    WM_SEARCH_TOGGLE => {
                        if let Some(permit) = dispatch.try_admit_emission() {
                            e.fetch_add(1, Ordering::SeqCst);
                            drop(permit);
                        }
                    }
                    WM_TEST_SYNC => {
                        s.fetch_add(1, Ordering::SeqCst);
                    }
                    WM_TEST_STOP => break,
                    _ => {}
                }
            }
        });
        let (thread_id, dispatch) = wait.recv_timeout(Duration::from_secs(5)).unwrap();
        Self {
            dispatch,
            emitted,
            synced,
            thread_id,
            worker: Some(worker),
        }
    }

    /// Returns once every message posted before this call has been processed (FIFO message queue).
    fn sync(&self) {
        let target = self.synced.load(Ordering::SeqCst) + 1;
        unsafe { PostThreadMessageW(self.thread_id, WM_TEST_SYNC, WPARAM(0), LPARAM(0)) }.unwrap();
        wait_until("dispatcher drain", Duration::from_secs(5), || {
            self.synced.load(Ordering::SeqCst) >= target
        });
    }

    fn stop(mut self) {
        let _ = unsafe { PostThreadMessageW(self.thread_id, WM_TEST_STOP, WPARAM(0), LPARAM(0)) };
        if let Some(worker) = self.worker.take() {
            worker.join().unwrap();
        }
    }
}

mod dispatch_interleavings {
    use super::*;

    #[test]
    fn single_pending_delivery_then_next_cycle_works() {
        let h = DispatchHarness::start();
        assert!(h.dispatch.queue());
        assert!(!h.dispatch.queue(), "one outstanding delivery");
        h.sync();
        assert_eq!(h.emitted.load(Ordering::SeqCst), 1);
        assert!(!h.dispatch.pending.load(Ordering::SeqCst));
        assert!(h.dispatch.queue(), "next cycle must not be stuck");
        h.sync();
        assert_eq!(h.emitted.load(Ordering::SeqCst), 2);
        h.stop();
    }

    #[test]
    fn queue_while_paused_is_rejected_and_leaves_pending_false() {
        let h = DispatchHarness::start();
        h.dispatch.emission_gate.fetch_or(4, Ordering::SeqCst);
        for _ in 0..100 {
            assert!(!h.dispatch.queue());
            assert!(
                !h.dispatch.pending.load(Ordering::SeqCst),
                "paused queue must not leave pending set"
            );
        }
        h.dispatch.emission_gate.fetch_and(!4, Ordering::SeqCst);
        assert!(h.dispatch.queue(), "resume re-enables Search");
        h.sync();
        assert_eq!(h.emitted.load(Ordering::SeqCst), 1);
        h.stop();
    }

    #[test]
    fn queue_after_retire_is_rejected_and_leaves_pending_false() {
        let h = DispatchHarness::start();
        h.dispatch.retire();
        assert!(!h.dispatch.queue());
        assert!(!h.dispatch.pending.load(Ordering::SeqCst));
        h.sync();
        assert_eq!(h.emitted.load(Ordering::SeqCst), 0);
        h.stop();
    }

    #[test]
    fn work_queued_before_a_fence_is_never_emitted_after_resume() {
        let h = DispatchHarness::start();
        assert!(h.dispatch.queue());
        // Fence before the dispatcher thread can run: pause + clear pending (what pause_search_dispatch does).
        h.dispatch.emission_gate.fetch_or(4, Ordering::SeqCst);
        h.dispatch.pending.store(false, Ordering::SeqCst);
        h.sync();
        let after_fence = h.emitted.load(Ordering::SeqCst);
        h.dispatch.emission_gate.fetch_and(!4, Ordering::SeqCst);
        h.sync();
        assert_eq!(
            h.emitted.load(Ordering::SeqCst),
            after_fence,
            "queued-before-fence work must not be revived by resume"
        );
        assert!(h.dispatch.queue(), "and Search still works afterwards");
        h.stop();
    }

    /// Stress/interleaving proof. Each round races a burst of `queue()` calls against a fence (pause). After both
    /// finish (and the dispatcher drained its FIFO) the invariants must hold for EVERY schedule:
    ///   1. pending is false: a queue() that lost the race to the fence rolled itself back (never stuck true).
    ///   2. nothing queued before/while the fence is emitted after resume.
    ///   3. Search is alive: the next queue() succeeds and emits exactly once.
    #[test]
    fn queue_racing_a_fence_never_sticks_pending_and_never_emits_after_resume() {
        const ROUNDS: usize = 3_000;
        let h = DispatchHarness::start();
        let barrier = Arc::new(std::sync::Barrier::new(3));
        let go = Arc::new(AtomicUsize::new(0));
        let (queuer, fencer);
        {
            let (d, b, g) = (h.dispatch.clone(), barrier.clone(), go.clone());
            queuer = thread::spawn(move || {
                for round in 0..ROUNDS {
                    b.wait();
                    let spins = (round * 7) % 13;
                    for _ in 0..spins {
                        std::hint::spin_loop();
                    }
                    for _ in 0..48 {
                        let _ = d.queue();
                        std::hint::spin_loop();
                    }
                    g.fetch_add(1, Ordering::SeqCst);
                    b.wait();
                }
            });
            let (d, b) = (h.dispatch.clone(), barrier.clone());
            fencer = thread::spawn(move || {
                for round in 0..ROUNDS {
                    b.wait();
                    for _ in 0..((round * 5) % 17) {
                        std::hint::spin_loop();
                    }
                    // What pause_search_dispatch does.
                    d.emission_gate.fetch_or(4, Ordering::SeqCst);
                    d.pending.store(false, Ordering::SeqCst);
                    b.wait();
                }
            });
        }
        for round in 0..ROUNDS {
            barrier.wait(); // start
            barrier.wait(); // both finished their round
            h.sync();
            let at_fence = h.emitted.load(Ordering::SeqCst);
            assert!(
                !h.dispatch.pending.load(Ordering::SeqCst),
                "round {round}: pending stuck true after a fence (queue lost the race and did not roll back)"
            );
            assert_eq!(
                h.dispatch.emission_gate.load(Ordering::SeqCst),
                4,
                "round {round}: gate must be exactly 'paused', no leaked permit/retire bit"
            );
            h.dispatch.emission_gate.fetch_and(!4, Ordering::SeqCst); // resume
            h.sync();
            assert_eq!(
                h.emitted.load(Ordering::SeqCst),
                at_fence,
                "round {round}: work from before the fence was emitted after resume"
            );
            assert!(
                h.dispatch.queue(),
                "round {round}: Search is dead (pending stuck)"
            );
            h.sync();
            assert_eq!(
                h.emitted.load(Ordering::SeqCst),
                at_fence + 1,
                "round {round}: exactly one emission"
            );
        }
        queuer.join().unwrap();
        fencer.join().unwrap();
        h.stop();
    }

    #[test]
    fn queue_racing_retire_emits_nothing_once_retirement_settles_and_refuses_afterwards() {
        for round in 0..500 {
            let h = DispatchHarness::start();
            let d = h.dispatch.clone();
            let queuer = thread::spawn(move || {
                for _ in 0..64 {
                    let _ = d.queue();
                    std::hint::spin_loop();
                }
            });
            for _ in 0..(round % 11) {
                std::hint::spin_loop();
            }
            h.dispatch.retire();
            queuer.join().unwrap();
            h.sync();
            let settled = h.emitted.load(Ordering::SeqCst);
            h.sync();
            assert_eq!(h.emitted.load(Ordering::SeqCst), settled, "round {round}");
            assert!(
                !h.dispatch.queue(),
                "round {round}: retired dispatcher must refuse"
            );
            h.stop();
        }
    }
}

// ---------------------------------------------------------------------------------------------------------
// Hook thread body with a fake installer (no real hook, no Tauri, no keyboard)
// ---------------------------------------------------------------------------------------------------------
#[derive(Clone, Default)]
struct EventLog(Arc<Mutex<Vec<String>>>);

impl EventLog {
    fn push(&self, line: String) {
        self.0.lock().unwrap().push(line);
    }
    fn count(&self, line: &str) -> usize {
        self.0.lock().unwrap().iter().filter(|l| *l == line).count()
    }
    fn position(&self, line: &str) -> Option<usize> {
        self.0.lock().unwrap().iter().position(|l| l == line)
    }
    fn lines(&self) -> Vec<String> {
        self.0.lock().unwrap().clone()
    }
}

#[derive(Clone, Copy)]
enum FakeRelease {
    AlwaysFail,
    Released,
    Gone,
}

struct FakeInstaller {
    log: EventLog,
    installs: usize,
    failing_installs: Vec<usize>,
    release: FakeRelease,
}

impl FakeInstaller {
    fn new(log: &EventLog, release: FakeRelease) -> Self {
        Self {
            log: log.clone(),
            installs: 0,
            failing_installs: Vec::new(),
            release,
        }
    }
}

impl SearchHookInstaller for FakeInstaller {
    fn install(&mut self) -> Result<isize, u32> {
        self.installs += 1;
        if self.failing_installs.contains(&self.installs) {
            self.log.push(format!("install-fail:{}", self.installs));
            return Err(1428);
        }
        self.log.push(format!("install:{}", self.installs));
        Ok(self.installs as isize)
    }
    fn release(&mut self, handle: isize) -> ReleaseAttempt {
        self.log.push(format!("release:{handle}"));
        match self.release {
            FakeRelease::AlwaysFail => ReleaseAttempt::Failed(5),
            FakeRelease::Released => ReleaseAttempt::Released,
            FakeRelease::Gone => ReleaseAttempt::AlreadyGone,
        }
    }
}

fn join_within(hook: SearchHookThread, limit: Duration) -> Duration {
    let (done, wait) = mpsc::channel();
    let start = Instant::now();
    thread::spawn(move || {
        let _ = done.send(hook.join().is_ok());
    });
    let joined = wait.recv_timeout(limit).unwrap_or_else(|_| {
        panic!("hook thread did not exit within {limit:?} (unbounded release loop?)")
    });
    assert!(joined, "hook thread panicked");
    start.elapsed()
}

mod hook_thread {
    use super::*;

    fn spawn(log: &EventLog, release: FakeRelease) -> SearchHookThread {
        spawn_search_hook_thread(
            FakeInstaller::new(log, release),
            Arc::new(SearchHookShared::new()),
        )
        .unwrap()
    }

    #[test]
    fn starts_installs_once_and_stops_and_joins_promptly_even_when_release_always_fails() {
        let log = EventLog::default();
        let hook = spawn(&log, FakeRelease::AlwaysFail);
        assert_eq!(log.count("install:1"), 1, "installed before spawn returned");
        assert!(hook.stop());
        let took = join_within(hook, Duration::from_secs(3));
        assert_eq!(
            log.count("release:1"),
            RELEASE_ATTEMPTS as usize,
            "bounded: exactly {RELEASE_ATTEMPTS} attempts then give up; log={:?}",
            log.lines()
        );
        assert!(took < Duration::from_secs(2), "took {took:?}");
    }

    #[test]
    fn reinstall_installs_the_new_hook_before_releasing_the_old_one() {
        let log = EventLog::default();
        let hook = spawn(&log, FakeRelease::Released);
        assert!(hook.reinstall());
        wait_until("second install", Duration::from_secs(3), || {
            log.count("install:2") == 1
        });
        wait_until("old hook release", Duration::from_secs(3), || {
            log.count("release:1") == 1
        });
        assert!(
            log.position("install:2").unwrap() < log.position("release:1").unwrap(),
            "no window without a hook: install new, THEN release old; log={:?}",
            log.lines()
        );
        hook.stop();
        join_within(hook, Duration::from_secs(3));
        assert_eq!(
            log.count("release:2"),
            1,
            "the current hook is released at stop"
        );
        assert_eq!(
            log.count("release:1"),
            1,
            "the old hook is not released twice"
        );
    }

    #[test]
    fn failed_release_of_the_old_hook_on_reinstall_is_bounded_and_does_not_wedge_the_thread() {
        let log = EventLog::default();
        let hook = spawn(&log, FakeRelease::AlwaysFail);
        assert!(hook.reinstall());
        wait_until("old hook gave up", Duration::from_secs(3), || {
            log.count("release:1") == RELEASE_ATTEMPTS as usize
        });
        // Still responsive afterwards.
        assert!(hook.reinstall());
        wait_until("third install", Duration::from_secs(3), || {
            log.count("install:3") == 1
        });
        hook.stop();
        join_within(hook, Duration::from_secs(5));
        for handle in 1..=3 {
            assert_eq!(
                log.count(&format!("release:{handle}")),
                RELEASE_ATTEMPTS as usize,
                "handle {handle} gets exactly one bounded release; log={:?}",
                log.lines()
            );
        }
    }

    #[test]
    fn failed_reinstall_keeps_the_old_handle_and_releases_it_only_at_stop() {
        let log = EventLog::default();
        let mut installer = FakeInstaller::new(&log, FakeRelease::Released);
        installer.failing_installs = vec![2];
        let hook = spawn_search_hook_thread(installer, Arc::new(SearchHookShared::new())).unwrap();
        assert!(hook.reinstall());
        wait_until("failed install attempt", Duration::from_secs(3), || {
            log.count("install-fail:2") == 1
        });
        assert_eq!(
            log.count("release:1"),
            0,
            "old hook must stay installed after a failed reinstall"
        );
        // A later reinstall works and then retires the old one.
        assert!(hook.reinstall());
        wait_until("recovered install", Duration::from_secs(3), || {
            log.count("install:3") == 1
        });
        wait_until("old release", Duration::from_secs(3), || {
            log.count("release:1") == 1
        });
        hook.stop();
        join_within(hook, Duration::from_secs(3));
        assert_eq!(log.count("release:3"), 1);
    }

    #[test]
    fn already_gone_release_is_a_single_attempt() {
        let log = EventLog::default();
        let hook = spawn(&log, FakeRelease::Gone);
        hook.stop();
        join_within(hook, Duration::from_secs(3));
        assert_eq!(log.count("release:1"), 1);
    }

    #[test]
    fn first_install_failure_reports_an_error_and_leaves_no_thread_behind() {
        let log = EventLog::default();
        let mut installer = FakeInstaller::new(&log, FakeRelease::Released);
        installer.failing_installs = vec![1];
        let result = spawn_search_hook_thread(installer, Arc::new(SearchHookShared::new()));
        assert!(result.is_err());
        assert_eq!(log.count("install-fail:1"), 1);
        assert_eq!(log.count("release:1"), 0);
    }

    #[test]
    fn a_burst_of_reinstall_requests_cannot_prevent_stop_and_every_handle_is_released_boundedly() {
        let log = EventLog::default();
        let hook = spawn(&log, FakeRelease::AlwaysFail);
        for _ in 0..20 {
            let _ = hook.reinstall();
        }
        assert!(hook.stop());
        let took = join_within(hook, Duration::from_secs(15));
        let installs = log
            .lines()
            .iter()
            .filter(|l| l.starts_with("install:"))
            .count();
        let releases = log
            .lines()
            .iter()
            .filter(|l| l.starts_with("release:"))
            .count();
        assert!(installs >= 1);
        assert_eq!(
            releases,
            installs * RELEASE_ATTEMPTS as usize,
            "every installed handle is released with at most the attempt budget; took {took:?}"
        );
    }
}

#[path = "search_hook_callback_tests.rs"]
mod callback_tests;
