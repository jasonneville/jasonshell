//! Callback-level and new-production-piece tests for the Search hook (WIN-11 review round 1).
//! Child module of search_hook_watchdog_tests.rs (reuses its DispatchHarness / search_binding helpers).
//!
//! SAFETY: no hook is installed and no input is sent. `search_keyboard_hook` is called directly with
//! stack-owned KBDLLHOOKSTRUCT values on the test thread, against that thread's own thread-local SEARCH_HOOK
//! state; CallNextHookEx outside a hook chain just returns 0 ("forwarded"). The binding sampler is always a
//! fake, so nothing here reads the physical keyboard.
use super::*;

mod callback_behaviour {
    use super::*;

    const SPACE: u32 = 0x20;
    const K: u32 = b'K' as u32;
    const CTRL: u32 = 0xa2;
    const FORWARDED: isize = 0;
    const CONSUMED: isize = 1;

    fn now() -> u32 {
        unsafe { GetTickCount() }
    }

    fn drain_toggles() -> usize {
        let mut count = 0;
        let mut message = MSG::default();
        while unsafe {
            PeekMessageW(
                &mut message,
                None,
                WM_SEARCH_TOGGLE,
                WM_SEARCH_TOGGLE,
                PM_REMOVE,
            )
        }
        .as_bool()
        {
            count += 1;
        }
        count
    }

    struct Rig {
        shared: Arc<SearchHookShared>,
        dispatch: Arc<SearchDispatch>,
    }

    impl Drop for Rig {
        fn drop(&mut self) {
            SEARCH_HOOK.with(|slot| *slot.borrow_mut() = None);
            drain_toggles();
        }
    }

    /// Hook state on this thread, dispatcher posting to this thread's own queue, binding not yet published.
    fn rig() -> Rig {
        let mut message = MSG::default();
        unsafe {
            let _ = PeekMessageW(&mut message, None, 0, 0, PM_NOREMOVE);
        }
        let shared = Arc::new(SearchHookShared::new());
        let dispatch = Arc::new(SearchDispatch::new(unsafe { GetCurrentThreadId() }));
        let _ = shared.dispatch.set(dispatch.clone());
        SEARCH_HOOK.with(|slot| {
            assert!(slot.borrow().is_none());
            *slot.borrow_mut() = Some(SearchHookState::new(shared.clone()));
        });
        Rig { shared, dispatch }
    }

    /// Publishes like the hotkey thread does, with a fake sampler (never reads the real keyboard).
    fn publish(rig: &Rig, chord: Option<&str>) {
        rig.shared
            .publish_binding(chord.map(search_binding), |_| (false, now()));
    }

    fn fire_raw(vk: u32, message: u32, time: u32, injected: bool) -> isize {
        let input = KBDLLHOOKSTRUCT {
            vkCode: vk,
            time,
            flags: if injected {
                LLKHF_INJECTED
            } else {
                Default::default()
            },
            ..KBDLLHOOKSTRUCT::default()
        };
        let pointer = LPARAM((&input as *const KBDLLHOOKSTRUCT) as isize);
        // SAFETY: stack-owned callback data; not registered with Windows.
        unsafe { search_keyboard_hook(0, WPARAM(message as usize), pointer) }.0
    }

    fn down(vk: u32) -> isize {
        fire_raw(vk, WM_KEYDOWN, now(), false)
    }
    fn up(vk: u32) -> isize {
        fire_raw(vk, WM_KEYUP, now(), false)
    }
    fn stale(ms: u32) -> u32 {
        now().wrapping_sub(ms)
    }

    fn with_state<R>(f: impl FnOnce(&SearchHookState) -> R) -> R {
        SEARCH_HOOK.with(|slot| f(slot.borrow().as_ref().unwrap()))
    }

    /// Ctrl+Space bound and Ctrl held (through the callback itself, which also exercises forwarding).
    fn ctrl_space_with_ctrl_down() -> Rig {
        let rig = rig();
        publish(&rig, Some("Ctrl+Space"));
        assert_eq!(down(CTRL), FORWARDED, "a modifier press is never consumed");
        rig
    }

    #[test]
    fn fresh_unmatched_press_is_forwarded_and_recorded_but_not_dispatched() {
        let rig = ctrl_space_with_ctrl_down();
        let time = now();
        assert_eq!(fire_raw(K, WM_KEYDOWN, time, false), FORWARDED);
        assert!(
            rig.shared.observations.observed_recently(K, time),
            "fresh real down is recorded"
        );
        assert!(!rig.dispatch.pending.load(Ordering::SeqCst));
        assert_eq!(drain_toggles(), 0);
        assert!(!rig.shared.any_owned.load(Ordering::SeqCst));
        assert_eq!(up(K), FORWARDED);
    }

    #[test]
    fn stale_down_is_neither_consumed_nor_recorded_but_still_updates_held_and_pressed() {
        let rig = ctrl_space_with_ctrl_down();
        let late = stale(200);
        assert_eq!(
            fire_raw(SPACE, WM_KEYDOWN, late, false),
            FORWARDED,
            "late press must not be consumed"
        );
        assert_eq!(drain_toggles(), 0, "late press must not queue Search");
        assert!(!rig.dispatch.pending.load(Ordering::SeqCst));
        assert!(
            !rig.shared.observations.observed_recently(SPACE, late),
            "late press is not recorded as a down"
        );
        assert!(!rig.shared.any_owned.load(Ordering::SeqCst));
        with_state(|state| {
            assert!(
                state.pressed[SPACE as usize],
                "pressed tracks the real transition"
            );
            assert!(
                state.ownership.held[SPACE as usize],
                "held tracks it too: a repeat is not a fresh press"
            );
            assert!(!state.ownership.owned[SPACE as usize]);
        });
        // The real transition is still recorded for resync purposes (even though it is not a down observation).
        assert!(
            rig.shared
                .observations
                .recent_changes(late.wrapping_add(10), 50)[SPACE as usize]
        );
        // A fresh repeat of the same held key must not start Search either (it is a repeat, not a press).
        assert_eq!(down(SPACE), FORWARDED);
        assert_eq!(drain_toggles(), 0);
    }

    #[test]
    fn stale_up_of_an_owned_key_is_still_consumed_and_releases_ownership() {
        let rig = ctrl_space_with_ctrl_down();
        assert_eq!(down(SPACE), CONSUMED);
        assert_eq!(drain_toggles(), 1);
        assert!(rig.shared.any_owned.load(Ordering::SeqCst));
        assert_eq!(
            fire_raw(SPACE, WM_KEYUP, stale(200), false),
            CONSUMED,
            "owned release is never lost to lateness"
        );
        assert!(
            !rig.shared.any_owned.load(Ordering::SeqCst),
            "any_owned follows the release"
        );
        with_state(|state| {
            assert!(!state.ownership.owned[SPACE as usize]);
            assert!(!state.pressed[SPACE as usize]);
        });
        // Search is not wedged: the next fresh cycle works (pending cleared as the dispatcher would).
        rig.dispatch.pending.store(false, Ordering::SeqCst);
        assert_eq!(down(SPACE), CONSUMED);
        assert_eq!(drain_toggles(), 1);
        assert_eq!(up(SPACE), CONSUMED);
    }

    #[test]
    fn stale_repeat_of_an_owned_key_is_still_consumed() {
        let rig = ctrl_space_with_ctrl_down();
        assert_eq!(down(SPACE), CONSUMED);
        assert_eq!(fire_raw(SPACE, WM_KEYDOWN, stale(500), false), CONSUMED);
        assert!(rig.shared.any_owned.load(Ordering::SeqCst));
        assert_eq!(up(SPACE), CONSUMED);
        assert!(!rig.shared.any_owned.load(Ordering::SeqCst));
    }

    #[test]
    fn injected_fresh_down_is_recorded_forwarded_and_never_handled() {
        let rig = ctrl_space_with_ctrl_down();
        let time = now();
        assert_eq!(fire_raw(SPACE, WM_KEYDOWN, time, true), FORWARDED);
        assert!(
            rig.shared.observations.observed_recently(SPACE, time),
            "fresh injected down is recorded"
        );
        assert_eq!(drain_toggles(), 0, "injected input never triggers Search");
        assert!(!rig.dispatch.pending.load(Ordering::SeqCst));
        assert!(!rig.shared.any_owned.load(Ordering::SeqCst));
        with_state(|state| {
            assert!(
                !state.pressed[SPACE as usize],
                "injected input never updates tracked physical state"
            );
            assert!(!state.ownership.held[SPACE as usize]);
            assert!(!state.ownership.owned[SPACE as usize]);
        });
        // A real press afterwards is still a fresh press (the injected one did not poison held).
        assert_eq!(down(SPACE), CONSUMED);
        assert_eq!(drain_toggles(), 1);
        assert_eq!(up(SPACE), CONSUMED);
    }

    #[test]
    fn injected_stale_down_is_not_recorded() {
        let rig = ctrl_space_with_ctrl_down();
        let late = stale(200);
        assert_eq!(fire_raw(SPACE, WM_KEYDOWN, late, true), FORWARDED);
        assert!(!rig.shared.observations.observed_recently(SPACE, late));
    }

    #[test]
    fn injected_up_never_releases_ownership() {
        let rig = ctrl_space_with_ctrl_down();
        assert_eq!(down(SPACE), CONSUMED);
        assert_eq!(
            fire_raw(SPACE, WM_KEYUP, now(), true),
            FORWARDED,
            "injected up passes unchanged"
        );
        assert!(
            rig.shared.any_owned.load(Ordering::SeqCst),
            "injected up cannot release physical ownership"
        );
        with_state(|state| assert!(state.ownership.owned[SPACE as usize]));
        assert_eq!(fire_raw(SPACE, WM_KEYUP, now(), false), CONSUMED);
        assert!(!rig.shared.any_owned.load(Ordering::SeqCst));
    }

    #[test]
    fn injected_events_never_become_recent_changes_or_observed_releases() {
        let rig = ctrl_space_with_ctrl_down();
        let time = now();
        assert_eq!(fire_raw(K, WM_KEYUP, time, true), FORWARDED);
        assert!(!rig.shared.observations.recent_changes(time, 50)[K as usize]);
        assert_eq!(rig.shared.observations.last_up(K), None);
    }

    #[test]
    fn any_owned_follows_owned_transitions_across_cycles() {
        let rig = ctrl_space_with_ctrl_down();
        assert!(!rig.shared.any_owned.load(Ordering::SeqCst));
        for cycle in 0..3 {
            rig.dispatch.pending.store(false, Ordering::SeqCst);
            assert_eq!(down(SPACE), CONSUMED, "cycle {cycle}");
            assert!(
                rig.shared.any_owned.load(Ordering::SeqCst),
                "cycle {cycle}: owned"
            );
            for _ in 0..3 {
                assert_eq!(down(SPACE), CONSUMED, "cycle {cycle}: repeat");
                assert!(rig.shared.any_owned.load(Ordering::SeqCst));
            }
            assert_eq!(up(SPACE), CONSUMED, "cycle {cycle}");
            assert!(
                !rig.shared.any_owned.load(Ordering::SeqCst),
                "cycle {cycle}: released"
            );
            with_state(|state| assert_eq!(state.held_by_hook, 0, "cycle {cycle}"));
        }
        assert_eq!(drain_toggles(), 3);
    }

    #[test]
    fn a_published_binding_applies_before_the_next_event_is_handled() {
        let rig = rig();
        assert_eq!(down(CTRL), FORWARDED);
        // No binding yet: Space passes through.
        assert_eq!(down(SPACE), FORWARDED);
        assert_eq!(up(SPACE), FORWARDED);
        publish(&rig, Some("Ctrl+Space"));
        assert_eq!(
            down(SPACE),
            CONSUMED,
            "the very first event after publication uses the new binding"
        );
        with_state(|state| assert_eq!(state.generation, 1));
        assert_eq!(drain_toggles(), 1);
        assert_eq!(up(SPACE), CONSUMED);
    }

    #[test]
    fn publishing_none_while_a_key_is_owned_takes_effect_on_the_next_event_without_losing_the_release(
    ) {
        let rig = ctrl_space_with_ctrl_down();
        assert_eq!(down(SPACE), CONSUMED);
        assert_eq!(drain_toggles(), 1);
        publish(&rig, None);
        assert_eq!(
            down(SPACE),
            CONSUMED,
            "an owned repeat is still swallowed after the binding is withdrawn"
        );
        assert!(rig.shared.any_owned.load(Ordering::SeqCst));
        assert_eq!(up(SPACE), CONSUMED, "and so is the release");
        assert!(!rig.shared.any_owned.load(Ordering::SeqCst));
        with_state(|state| assert_eq!(state.ownership.binding, None));
        // Search no longer acquires.
        rig.dispatch.pending.store(false, Ordering::SeqCst);
        assert_eq!(down(SPACE), FORWARDED);
        assert_eq!(up(SPACE), FORWARDED);
        assert_eq!(drain_toggles(), 0);
    }

    #[test]
    fn rebinding_while_a_key_is_owned_applies_to_the_next_cycle_only() {
        let rig = ctrl_space_with_ctrl_down();
        assert_eq!(down(SPACE), CONSUMED);
        publish(&rig, Some("Ctrl+K"));
        assert_eq!(down(SPACE), CONSUMED, "owned Space repeat still swallowed");
        assert_eq!(up(SPACE), CONSUMED, "owned Space release still swallowed");
        assert!(!rig.shared.any_owned.load(Ordering::SeqCst));
        drain_toggles();
        rig.dispatch.pending.store(false, Ordering::SeqCst);
        assert_eq!(down(SPACE), FORWARDED, "old chord no longer acquires");
        assert_eq!(up(SPACE), FORWARDED);
        assert_eq!(down(K), CONSUMED, "new chord acquires");
        assert_eq!(drain_toggles(), 1);
        assert!(rig.shared.any_owned.load(Ordering::SeqCst));
        assert_eq!(up(K), CONSUMED);
        assert!(!rig.shared.any_owned.load(Ordering::SeqCst));
    }

    #[test]
    fn paused_dispatcher_passes_the_press_through_and_a_retired_one_never_consumes() {
        let rig = ctrl_space_with_ctrl_down();
        rig.dispatch.fence();
        assert_eq!(
            down(SPACE),
            FORWARDED,
            "queue() rejected: the press must not be consumed"
        );
        assert_eq!(up(SPACE), FORWARDED);
        assert!(!rig.shared.any_owned.load(Ordering::SeqCst));
        rig.dispatch.emission_gate.fetch_and(!4, Ordering::SeqCst);
        rig.dispatch.retire();
        assert_eq!(down(SPACE), FORWARDED);
        assert_eq!(up(SPACE), FORWARDED);
        assert_eq!(drain_toggles(), 0);
    }

    #[test]
    fn non_action_hook_codes_and_other_messages_do_not_touch_state() {
        let rig = ctrl_space_with_ctrl_down();
        let input = KBDLLHOOKSTRUCT {
            vkCode: SPACE,
            time: now(),
            ..KBDLLHOOKSTRUCT::default()
        };
        let pointer = LPARAM((&input as *const KBDLLHOOKSTRUCT) as isize);
        // SAFETY: stack-owned callback data.
        assert_eq!(
            unsafe { search_keyboard_hook(-1, WPARAM(WM_KEYDOWN as usize), pointer) }.0,
            FORWARDED
        );
        assert_eq!(
            unsafe { search_keyboard_hook(0, WPARAM(0x0200), pointer) }.0,
            FORWARDED
        );
        with_state(|state| assert!(!state.pressed[SPACE as usize]));
        assert_eq!(drain_toggles(), 0);
        assert!(!rig.shared.any_owned.load(Ordering::SeqCst));
    }

    #[test]
    fn resync_keeps_a_just_transitioned_modifier_and_clears_a_stale_one_but_never_owned_keys() {
        let rig = rig();
        publish(&rig, Some("Ctrl+Space"));
        // Stale Ctrl (200 ms old) and a fresh Alt.
        assert_eq!(fire_raw(CTRL, WM_KEYDOWN, stale(200), false), FORWARDED);
        assert_eq!(down(0xa4), FORWARDED);
        // Own Space via a fresh right Ctrl.
        assert_eq!(down(0xa3), FORWARDED);
        // Left Ctrl is still (stale) down, Alt is down: Ctrl+Alt is not Ctrl-only, so release Alt first.
        assert_eq!(up(0xa4), FORWARDED);
        assert_eq!(down(SPACE), CONSUMED);
        resync_hook_keys([false; 256]);
        with_state(|state| {
            assert!(
                !state.pressed[CTRL as usize],
                "stale modifier the OS reports up is cleared"
            );
            assert!(!state.ownership.held[CTRL as usize]);
            assert!(
                state.pressed[0xa3],
                "modifier the hook transitioned <50 ms ago is kept despite a lagging sample"
            );
            assert!(
                state.ownership.owned[SPACE as usize],
                "owned trigger key is never cleared"
            );
            assert!(state.ownership.held[SPACE as usize]);
        });
        assert_eq!(up(SPACE), CONSUMED);
        assert!(!rig.shared.any_owned.load(Ordering::SeqCst));
    }
}

mod publication {
    use super::*;

    #[test]
    fn publishing_the_current_binding_is_a_no_op_and_never_samples() {
        let shared = SearchHookShared::new();
        let samples = std::cell::Cell::new(0);
        let mut sampler = |b: Option<RegistryBinding>| {
            samples.set(samples.get() + 1);
            let _ = b;
            (true, 1234)
        };
        shared.publish_binding(None, &mut sampler);
        assert_eq!(samples.get(), 0, "None over None is unchanged");
        assert_eq!(unpack_binding(shared.binding.load(Ordering::SeqCst)).0, 0);

        let ctrl_space = Some(search_binding("Ctrl+Space"));
        shared.publish_binding(ctrl_space, &mut sampler);
        assert_eq!(samples.get(), 1);
        let (generation, preheld, binding) = unpack_binding(shared.binding.load(Ordering::SeqCst));
        assert_eq!((generation, preheld, binding), (1, true, ctrl_space));
        assert_eq!(shared.sampled_at.load(Ordering::SeqCst), 1234);

        let word = shared.binding.load(Ordering::SeqCst);
        shared.sampled_at.store(777, Ordering::SeqCst);
        shared.publish_binding(ctrl_space, &mut sampler);
        assert_eq!(
            samples.get(),
            1,
            "unchanged binding must not call the sampler"
        );
        assert_eq!(
            shared.binding.load(Ordering::SeqCst),
            word,
            "generation and word untouched"
        );
        assert_eq!(
            shared.sampled_at.load(Ordering::SeqCst),
            777,
            "sample time untouched"
        );
    }

    #[test]
    fn a_real_change_bumps_the_generation_once_and_hands_the_sampler_the_normalized_binding() {
        let shared = SearchHookShared::new();
        let mut seen: Vec<Option<RegistryBinding>> = Vec::new();
        let first = Some(search_binding("Ctrl+Space"));
        let second = Some(search_binding("Alt+K"));
        let mut sampler = |b: Option<RegistryBinding>| {
            seen.push(b);
            (false, 5)
        };
        shared.publish_binding(first, &mut sampler);
        shared.publish_binding(second, &mut sampler);
        shared.publish_binding(second, &mut sampler);
        shared.publish_binding(None, &mut sampler);
        shared.publish_binding(None, &mut sampler);
        assert_eq!(seen, vec![first, second, None]);
        assert_eq!(
            unpack_binding(shared.binding.load(Ordering::SeqCst)),
            (3, false, None)
        );
    }
}

mod preheld_validity {
    use super::*;

    #[test]
    fn no_observed_release_keeps_the_sample() {
        assert!(preheld_still_valid(None, 0));
        assert!(preheld_still_valid(None, u32::MAX));
    }

    #[test]
    fn release_must_be_more_than_100_ms_before_the_sample_to_trust_it() {
        let sampled_at = 10_000;
        assert!(
            preheld_still_valid(Some(sampled_at - 101), sampled_at),
            "101 ms before"
        );
        assert!(
            !preheld_still_valid(Some(sampled_at - 100), sampled_at),
            "100 ms before: within lag slack"
        );
        assert!(!preheld_still_valid(Some(sampled_at - 1), sampled_at));
        assert!(
            !preheld_still_valid(Some(sampled_at), sampled_at),
            "same tick"
        );
        assert!(
            !preheld_still_valid(Some(sampled_at + 1), sampled_at),
            "release after the sample"
        );
        assert!(!preheld_still_valid(Some(sampled_at + 5_000), sampled_at));
    }

    #[test]
    fn boundaries_hold_across_the_tick_rollover() {
        assert!(
            preheld_still_valid(Some(u32::MAX - 50), 50),
            "101 ms before, across the wrap"
        );
        assert!(
            !preheld_still_valid(Some(u32::MAX - 49), 50),
            "100 ms before, across the wrap"
        );
        assert!(
            !preheld_still_valid(Some(10), u32::MAX - 5),
            "release after the sample, across the wrap"
        );
    }
}

mod recent_transitions {
    use super::*;
    const CTRL: u32 = 0xa2;

    #[test]
    fn a_transition_is_recent_below_50_ms_and_not_at_or_beyond_it() {
        let obs = SearchObservations::new();
        obs.record_change(CTRL, 1_000, true);
        assert!(obs.recent_changes(1_000, 50)[CTRL as usize], "0 ms");
        assert!(obs.recent_changes(1_049, 50)[CTRL as usize], "49 ms");
        assert!(!obs.recent_changes(1_050, 50)[CTRL as usize], "50 ms");
        assert!(!obs.recent_changes(1_051, 50)[CTRL as usize], "51 ms");
    }

    #[test]
    fn future_stamps_wrap_and_never_recorded_keys_behave() {
        let obs = SearchObservations::new();
        obs.record_change(CTRL, 1_020, false);
        assert!(
            obs.recent_changes(1_000, 50)[CTRL as usize],
            "a future stamp counts as recent"
        );
        assert!(!obs.recent_changes(1_000, 50)[0x41], "never recorded");
        let obs = SearchObservations::new();
        obs.record_change(CTRL, u32::MAX - 20, true);
        assert!(
            obs.recent_changes(28, 50)[CTRL as usize],
            "49 ms across the wrap"
        );
        assert!(
            !obs.recent_changes(29, 50)[CTRL as usize],
            "50 ms across the wrap"
        );
        let obs = SearchObservations::new();
        obs.record_change(CTRL, 0, true);
        assert!(
            obs.recent_changes(10, 50)[CTRL as usize],
            "tick 0 still counts as recorded"
        );
    }

    #[test]
    fn only_releases_feed_last_up_and_it_keeps_the_latest() {
        let obs = SearchObservations::new();
        assert_eq!(obs.last_up(CTRL), None);
        obs.record_change(CTRL, 100, true);
        assert_eq!(obs.last_up(CTRL), None, "a down is not an up");
        obs.record_change(CTRL, 200, false);
        obs.record_change(CTRL, 300, true);
        assert_eq!(obs.last_up(CTRL), Some(200));
        obs.record_change(CTRL, 0, false);
        assert_eq!(obs.last_up(CTRL), Some(0), "tick 0 is a recorded up");
        assert_eq!(obs.last_up(300), None);
    }

    #[test]
    fn keep_recent_transitions_keeps_only_tracked_recent_keys_and_never_sets_untracked_ones() {
        let mut sampled = [false; 256];
        let mut recent = [false; 256];
        let mut tracked = [false; 256];
        sampled[1] = true; // OS says down
        recent[2] = true;
        tracked[2] = true; // recent + tracked => kept
        recent[3] = true; // recent but not tracked => not set
        tracked[4] = true; // tracked but not recent => follows the sample (false)
        let out = keep_recent_transitions(sampled, recent, tracked);
        assert!(out[1] && out[2]);
        assert!(!out[3] && !out[4]);
        assert_eq!(out.iter().filter(|b| **b).count(), 2);
    }
}

mod fence_epoch {
    use super::*;

    #[test]
    fn fence_pauses_bumps_the_epoch_every_time_and_clears_pending() {
        let dispatch = SearchDispatch::new(0);
        dispatch.pending.store(true, Ordering::SeqCst);
        let before = dispatch.fence_epoch.load(Ordering::SeqCst);
        dispatch.fence();
        assert_eq!(dispatch.fence_epoch.load(Ordering::SeqCst), before + 1);
        assert_eq!(dispatch.emission_gate.load(Ordering::SeqCst) & 4, 4);
        assert!(!dispatch.pending.load(Ordering::SeqCst));
        dispatch.fence();
        assert_eq!(
            dispatch.fence_epoch.load(Ordering::SeqCst),
            before + 2,
            "idempotent pause, still a new epoch"
        );
    }

    #[test]
    fn rollback_with_a_stale_epoch_never_clears_another_producers_pending() {
        let dispatch = SearchDispatch::new(0);
        let epoch = dispatch.fence_epoch.load(Ordering::SeqCst);
        dispatch.fence(); // fence ran after our publish ...
        dispatch.pending.store(true, Ordering::SeqCst); // ... and another producer published since
        dispatch.rollback(epoch);
        assert!(
            dispatch.pending.load(Ordering::SeqCst),
            "rollback after a fence must leave the later pending alone"
        );
        let current = dispatch.fence_epoch.load(Ordering::SeqCst);
        dispatch.rollback(current);
        assert!(
            !dispatch.pending.load(Ordering::SeqCst),
            "rollback with an unchanged epoch undoes our own publish"
        );
    }

    #[test]
    fn queue_during_a_fence_returns_false_and_leaves_existing_pending_alone() {
        let dispatch = SearchDispatch::new(0);
        dispatch.fence();
        dispatch.pending.store(true, Ordering::SeqCst); // someone else's publish
        for _ in 0..50 {
            assert!(!dispatch.queue());
        }
        assert!(
            dispatch.pending.load(Ordering::SeqCst),
            "a rejected queue never clears another producer's pending"
        );
    }

    #[test]
    fn a_fence_after_a_publish_discards_it_and_the_next_press_after_resume_works() {
        let h = DispatchHarness::start();
        assert!(h.dispatch.queue());
        let epoch = h.dispatch.fence_epoch.load(Ordering::SeqCst);
        h.dispatch.fence();
        h.dispatch.emission_gate.fetch_and(!4, Ordering::SeqCst);
        assert_ne!(h.dispatch.fence_epoch.load(Ordering::SeqCst), epoch);
        h.sync();
        assert!(h.emitted.load(Ordering::SeqCst) <= 1);
        let after_fence = h.emitted.load(Ordering::SeqCst);
        assert!(h.dispatch.queue(), "next press after resume works");
        h.sync();
        assert_eq!(h.emitted.load(Ordering::SeqCst), after_fence + 1);
        h.stop();
    }

    #[test]
    fn queue_failing_to_post_rolls_back_only_its_own_publish() {
        // Thread id 0 cannot receive messages: the post fails.
        let dispatch = SearchDispatch::new(0);
        assert!(!dispatch.queue());
        assert!(!dispatch.pending.load(Ordering::SeqCst));
        assert_eq!(dispatch.emission_gate.load(Ordering::SeqCst), 0);
    }

    /// Hook-thread-like and hotkey-thread-like producers racing with NO fence/retire: every `true` is exactly
    /// one emission, pending always settles to false.
    #[test]
    fn two_producers_without_fences_every_true_is_exactly_one_emission() {
        const ROUNDS: usize = 600;
        let h = DispatchHarness::start();
        let trues = Arc::new(AtomicUsize::new(0));
        let barrier = Arc::new(std::sync::Barrier::new(3));
        let producers: Vec<_> = (0..2)
            .map(|which| {
                let (d, t, b) = (h.dispatch.clone(), trues.clone(), barrier.clone());
                thread::spawn(move || {
                    for round in 0..ROUNDS {
                        b.wait();
                        for _ in 0..(round * (3 + which * 4)) % 11 {
                            std::hint::spin_loop();
                        }
                        for _ in 0..32 {
                            if d.queue() {
                                t.fetch_add(1, Ordering::SeqCst);
                            }
                            std::hint::spin_loop();
                        }
                        b.wait();
                    }
                })
            })
            .collect();
        for round in 0..ROUNDS {
            barrier.wait();
            barrier.wait();
            h.sync();
            assert!(
                !h.dispatch.pending.load(Ordering::SeqCst),
                "round {round}: stuck pending"
            );
            assert_eq!(
                h.dispatch.emission_gate.load(Ordering::SeqCst),
                0,
                "round {round}: leaked gate bits"
            );
            assert_eq!(
                h.emitted.load(Ordering::SeqCst),
                trues.load(Ordering::SeqCst),
                "round {round}: a queue() returned true without a matching emission (or emitted twice)"
            );
        }
        for p in producers {
            p.join().unwrap();
        }
        h.stop();
    }

    /// Two producers racing a fence: after every round pending is false, the gate is exactly 'paused', nothing
    /// from the fenced period is emitted after resume, a producer that began after the fence completed was
    /// rejected, and Search works afterwards.
    #[test]
    fn two_producers_racing_fences_never_stick_pending_or_revive_fenced_work() {
        const ROUNDS: usize = 1_500;
        let h = DispatchHarness::start();
        let barrier = Arc::new(std::sync::Barrier::new(4));
        let fence_done = Arc::new(AtomicBool::new(false));
        let late_true = Arc::new(AtomicUsize::new(0));
        let mut threads = Vec::new();
        for which in 0..2 {
            let (d, b, done, late) = (
                h.dispatch.clone(),
                barrier.clone(),
                fence_done.clone(),
                late_true.clone(),
            );
            threads.push(thread::spawn(move || {
                for round in 0..ROUNDS {
                    b.wait();
                    for _ in 0..(round * (2 + which * 3)) % 13 {
                        std::hint::spin_loop();
                    }
                    for _ in 0..40 {
                        let began_after_fence = done.load(Ordering::SeqCst);
                        if d.queue() && began_after_fence {
                            late.fetch_add(1, Ordering::SeqCst);
                        }
                        std::hint::spin_loop();
                    }
                    b.wait();
                }
            }));
        }
        {
            let (d, b, done) = (h.dispatch.clone(), barrier.clone(), fence_done.clone());
            threads.push(thread::spawn(move || {
                for round in 0..ROUNDS {
                    b.wait();
                    for _ in 0..(round * 5) % 17 {
                        std::hint::spin_loop();
                    }
                    d.fence();
                    done.store(true, Ordering::SeqCst);
                    b.wait();
                }
            }));
        }
        for round in 0..ROUNDS {
            fence_done.store(false, Ordering::SeqCst);
            barrier.wait();
            barrier.wait();
            h.sync();
            assert!(
                !h.dispatch.pending.load(Ordering::SeqCst),
                "round {round}: pending stuck true"
            );
            assert_eq!(
                h.dispatch.emission_gate.load(Ordering::SeqCst),
                4,
                "round {round}: gate must be exactly paused"
            );
            let at_fence = h.emitted.load(Ordering::SeqCst);
            h.dispatch.emission_gate.fetch_and(!4, Ordering::SeqCst);
            h.sync();
            assert_eq!(
                h.emitted.load(Ordering::SeqCst),
                at_fence,
                "round {round}: fenced work emitted after resume"
            );
            assert_eq!(
                late_true.load(Ordering::SeqCst),
                0,
                "round {round}: queue() returned true after the fence completed"
            );
            assert!(h.dispatch.queue(), "round {round}: Search is dead");
            h.sync();
            assert_eq!(
                h.emitted.load(Ordering::SeqCst),
                at_fence + 1,
                "round {round}"
            );
        }
        for t in threads {
            t.join().unwrap();
        }
        h.stop();
    }

    #[test]
    fn two_producers_racing_retire_emit_nothing_once_retirement_settles() {
        for round in 0..300 {
            let h = DispatchHarness::start();
            let trues = Arc::new(AtomicUsize::new(0));
            let producers: Vec<_> = (0..2)
                .map(|_| {
                    let (d, t) = (h.dispatch.clone(), trues.clone());
                    thread::spawn(move || {
                        for _ in 0..64 {
                            if d.queue() {
                                t.fetch_add(1, Ordering::SeqCst);
                            }
                            std::hint::spin_loop();
                        }
                    })
                })
                .collect();
            for _ in 0..(round % 9) {
                std::hint::spin_loop();
            }
            h.dispatch.retire();
            for p in producers {
                p.join().unwrap();
            }
            h.sync();
            let settled = h.emitted.load(Ordering::SeqCst);
            assert!(
                settled <= trues.load(Ordering::SeqCst),
                "round {round}: more emissions than accepted queues"
            );
            h.sync();
            assert_eq!(h.emitted.load(Ordering::SeqCst), settled, "round {round}");
            assert!(!h.dispatch.queue(), "round {round}");
            h.stop();
        }
    }
}
