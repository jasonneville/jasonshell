//! EscapeHotkeyPolicy driven by a fake native: no Win32, no hook, no hotkey registration, no input.
//! Child module of snipping_escape_hotkey_tests.rs.
use crate::snipping::escape::{EscapeHotkeyPolicy, EscapeNative};
use std::{cell::RefCell, rc::Rc, time::Duration, time::Instant};

#[derive(Default)]
struct World {
    identity: (isize, u32),
    higher: bool,
    register_ok: bool,
    registered_now: bool,
    registers: usize,
    unregisters: usize,
    refreshes: usize,
    privilege_queries: usize,
    /// Double register, or unregister while nothing is registered.
    violations: usize,
}

#[derive(Clone)]
struct Fake(Rc<RefCell<World>>);

impl EscapeNative for Fake {
    fn identity(&mut self) -> (isize, u32) {
        self.0.borrow().identity
    }
    fn privilege_higher(&mut self) -> bool {
        let mut w = self.0.borrow_mut();
        w.privilege_queries += 1;
        w.higher
    }
    fn register(&mut self) -> bool {
        let mut w = self.0.borrow_mut();
        w.registers += 1;
        if w.registered_now {
            w.violations += 1;
        }
        if w.register_ok {
            w.registered_now = true;
        }
        w.register_ok
    }
    fn unregister(&mut self) {
        let mut w = self.0.borrow_mut();
        w.unregisters += 1;
        if !w.registered_now {
            w.violations += 1;
        }
        w.registered_now = false;
    }
    fn refresh_hook(&mut self) {
        self.0.borrow_mut().refreshes += 1;
    }
}

fn world(higher: bool) -> (Fake, Rc<RefCell<World>>) {
    let state = Rc::new(RefCell::new(World {
        identity: (100, 1),
        higher,
        register_ok: true,
        ..World::default()
    }));
    (Fake(state.clone()), state)
}

fn ms(base: Instant, millis: u64) -> Instant {
    base + Duration::from_millis(millis)
}

#[test]
fn registers_only_for_a_live_generation_with_a_higher_foreground() {
    let t0 = Instant::now();
    let (fake, w) = world(true);
    let mut p = EscapeHotkeyPolicy::new(fake);
    p.tick(1, t0);
    assert!(p.registered());
    assert_eq!((w.borrow().registers, w.borrow().violations), (1, 0));

    let (fake, w) = world(false);
    let mut p = EscapeHotkeyPolicy::new(fake);
    p.tick(1, t0);
    assert!(!p.registered(), "not higher: never registers");
    assert_eq!(w.borrow().registers, 0);

    let (fake, w) = world(true);
    let mut p = EscapeHotkeyPolicy::new(fake);
    p.tick(0, t0);
    assert!(!p.registered(), "no generation: never registers");
    assert_eq!((w.borrow().registers, w.borrow().privilege_queries), (0, 0));
}

#[test]
fn unregisters_on_the_first_tick_with_generation_zero() {
    let t0 = Instant::now();
    let (fake, w) = world(true);
    let mut p = EscapeHotkeyPolicy::new(fake);
    p.tick(1, t0);
    assert!(p.registered());
    p.tick(0, ms(t0, 25));
    assert!(!p.registered());
    assert_eq!(w.borrow().unregisters, 1);
    p.tick(0, ms(t0, 50));
    p.tick(0, ms(t0, 75));
    assert_eq!(
        w.borrow().unregisters,
        1,
        "no repeated unregister once released"
    );
    assert_eq!(w.borrow().violations, 0);
}

#[test]
fn privilege_loss_with_a_foreground_change_unregisters_immediately() {
    let t0 = Instant::now();
    let (fake, w) = world(true);
    let mut p = EscapeHotkeyPolicy::new(fake);
    p.tick(1, t0);
    assert!(p.registered());
    {
        let mut s = w.borrow_mut();
        s.higher = false;
        s.identity = (200, 2); // user switched to a normal window
    }
    p.tick(1, ms(t0, 10));
    assert!(
        !p.registered(),
        "foreground changed: re-evaluated without waiting 100 ms"
    );
    assert_eq!(w.borrow().unregisters, 1);
}

#[test]
fn privilege_loss_without_a_foreground_change_is_noticed_at_exactly_100_ms() {
    let t0 = Instant::now();
    let (fake, w) = world(true);
    let mut p = EscapeHotkeyPolicy::new(fake);
    p.tick(1, t0);
    w.borrow_mut().higher = false; // same window, privilege gone
    p.tick(1, ms(t0, 99));
    assert!(p.registered(), "99 ms: not re-evaluated yet");
    assert_eq!(w.borrow().privilege_queries, 1);
    p.tick(1, ms(t0, 100));
    assert!(!p.registered(), "100 ms: re-evaluated");
    assert_eq!(w.borrow().privilege_queries, 2);
    assert_eq!(w.borrow().unregisters, 1);
}

#[test]
fn no_privilege_query_when_nothing_changed_inside_100_ms() {
    let t0 = Instant::now();
    let (fake, w) = world(true);
    let mut p = EscapeHotkeyPolicy::new(fake);
    for step in 0..4 {
        p.tick(1, ms(t0, step * 25)); // 0, 25, 50, 75
    }
    assert_eq!(w.borrow().privilege_queries, 1);
    p.tick(1, ms(t0, 100));
    assert_eq!(
        w.borrow().privilege_queries,
        2,
        "periodic re-check at 100 ms"
    );
    p.tick(1, ms(t0, 150));
    assert_eq!(
        w.borrow().privilege_queries,
        2,
        "the window restarts at the last evaluation"
    );
    assert_eq!(
        w.borrow().registers,
        1,
        "still registered, never re-registered"
    );
}

#[test]
fn a_foreground_change_inside_the_window_forces_exactly_one_query() {
    let t0 = Instant::now();
    let (fake, w) = world(true);
    let mut p = EscapeHotkeyPolicy::new(fake);
    p.tick(1, t0);
    w.borrow_mut().identity = (300, 3);
    p.tick(1, ms(t0, 5));
    p.tick(1, ms(t0, 10));
    assert_eq!(w.borrow().privilege_queries, 2);
    assert!(p.registered());
    assert_eq!(w.borrow().registers, 1);
}

#[test]
fn a_failed_register_latches_until_generation_zero_then_retries() {
    let t0 = Instant::now();
    let (fake, w) = world(true);
    w.borrow_mut().register_ok = false;
    let mut p = EscapeHotkeyPolicy::new(fake);
    p.tick(1, t0);
    assert!(!p.registered());
    assert_eq!(w.borrow().registers, 1);
    // The OS would accept it now, but the latch holds for this selection, across periodic re-checks and a
    // foreground change.
    w.borrow_mut().register_ok = true;
    p.tick(1, ms(t0, 100));
    w.borrow_mut().identity = (9, 9);
    p.tick(1, ms(t0, 110));
    p.tick(1, ms(t0, 400));
    assert_eq!(
        w.borrow().registers,
        1,
        "latched: no retry within the same selection"
    );
    assert!(!p.registered());
    // Selection ends, a new one starts: retried.
    p.tick(0, ms(t0, 425));
    p.tick(2, ms(t0, 450));
    assert_eq!(w.borrow().registers, 2);
    assert!(p.registered());
    assert_eq!(w.borrow().violations, 0);
    assert_eq!(
        w.borrow().unregisters,
        0,
        "nothing was registered when the latch cleared"
    );
}

#[test]
fn a_latched_failure_is_not_cleared_by_privilege_flapping() {
    let t0 = Instant::now();
    let (fake, w) = world(true);
    w.borrow_mut().register_ok = false;
    let mut p = EscapeHotkeyPolicy::new(fake);
    p.tick(1, t0);
    w.borrow_mut().higher = false;
    w.borrow_mut().identity = (2, 2);
    p.tick(1, ms(t0, 10));
    w.borrow_mut().higher = true;
    w.borrow_mut().register_ok = true;
    w.borrow_mut().identity = (3, 3);
    p.tick(1, ms(t0, 20));
    assert_eq!(w.borrow().registers, 1, "still latched for this selection");
    assert!(!p.registered());
}

#[test]
fn the_hook_is_refreshed_once_per_zero_to_nonzero_transition() {
    let t0 = Instant::now();
    let (fake, w) = world(false);
    let mut p = EscapeHotkeyPolicy::new(fake);
    p.tick(0, t0);
    assert_eq!(w.borrow().refreshes, 0, "no selection, no refresh");
    p.tick(1, ms(t0, 25));
    p.tick(1, ms(t0, 50));
    p.tick(1, ms(t0, 500));
    assert_eq!(
        w.borrow().refreshes,
        1,
        "once for the selection, not per tick"
    );
    p.tick(0, ms(t0, 525));
    p.tick(3, ms(t0, 550));
    assert_eq!(
        w.borrow().refreshes,
        2,
        "a new 0 -> nonzero transition refreshes again"
    );
}

/// Documents current behaviour: a jump straight from one live generation to another (the old selection ended
/// and a new one began between two ~25 ms ticks) is NOT a 0 -> nonzero transition, so the hook is not
/// refreshed and an unchanged registration is kept. Acceptable: a selection outlives a tick so a 0 tick is the
/// norm, and registration depends on privilege only; the cost is that the hook refresh is skipped for that
/// second selection.
#[test]
fn a_direct_nonzero_to_other_nonzero_change_neither_refreshes_nor_reregisters() {
    let t0 = Instant::now();
    let (fake, w) = world(true);
    let mut p = EscapeHotkeyPolicy::new(fake);
    p.tick(1, t0);
    p.tick(2, ms(t0, 25));
    p.tick(3, ms(t0, 50));
    let s = w.borrow();
    assert_eq!(
        (s.refreshes, s.registers, s.unregisters, s.privilege_queries),
        (1, 1, 0, 1)
    );
    assert!(p.registered());
}

#[test]
fn rapid_toggles_never_double_register_or_double_unregister() {
    let t0 = Instant::now();
    let (fake, w) = world(true);
    let mut p = EscapeHotkeyPolicy::new(fake);
    let mut now = t0;
    for round in 0..50_u64 {
        now += Duration::from_millis(25);
        p.tick(1 + round, now);
        now += Duration::from_millis(25);
        p.tick(1 + round, now);
        now += Duration::from_millis(25);
        p.tick(0, now);
        now += Duration::from_millis(25);
        p.tick(0, now);
        assert!(!p.registered(), "round {round}");
    }
    let s = w.borrow();
    assert_eq!(s.violations, 0);
    assert_eq!(s.registers, 50);
    assert_eq!(
        s.unregisters, 50,
        "every registration released exactly once"
    );
    assert_eq!(s.refreshes, 50);
    assert!(!s.registered_now);
}

#[test]
fn privilege_flapping_within_one_selection_stays_balanced() {
    let t0 = Instant::now();
    let (fake, w) = world(true);
    let mut p = EscapeHotkeyPolicy::new(fake);
    let mut now = t0;
    for step in 0..20_u64 {
        now += Duration::from_millis(100);
        w.borrow_mut().higher = step % 2 == 0;
        w.borrow_mut().identity = (1000 + step as isize, 1);
        p.tick(1, now);
        assert_eq!(p.registered(), step % 2 == 0, "step {step}");
    }
    p.tick(0, now + Duration::from_millis(25));
    let s = w.borrow();
    assert_eq!(s.violations, 0);
    assert_eq!(s.registers, s.unregisters);
    assert!(!s.registered_now);
}

#[test]
fn shutdown_is_idempotent_and_releases_only_what_is_held() {
    let t0 = Instant::now();
    let (fake, w) = world(true);
    let mut p = EscapeHotkeyPolicy::new(fake);
    p.shutdown();
    assert_eq!(w.borrow().unregisters, 0, "nothing registered yet");
    p.tick(1, t0);
    assert!(p.registered());
    p.shutdown();
    p.shutdown();
    assert!(!p.registered());
    assert_eq!(w.borrow().unregisters, 1);
    assert_eq!(w.borrow().violations, 0);
}

#[test]
fn drop_unregisters_a_held_registration_exactly_once() {
    let t0 = Instant::now();
    let (fake, w) = world(true);
    {
        let mut p = EscapeHotkeyPolicy::new(fake);
        p.tick(1, t0);
        assert!(w.borrow().registered_now);
    }
    assert!(!w.borrow().registered_now);
    assert_eq!(w.borrow().unregisters, 1);

    // Explicit shutdown followed by drop does not release twice.
    let (fake, w) = world(true);
    {
        let mut p = EscapeHotkeyPolicy::new(fake);
        p.tick(1, t0);
        p.shutdown();
    }
    assert_eq!((w.borrow().unregisters, w.borrow().violations), (1, 0));

    // Dropping an idle policy releases nothing.
    let (fake, w) = world(true);
    drop(EscapeHotkeyPolicy::new(fake));
    assert_eq!(w.borrow().unregisters, 0);
}

#[test]
fn drop_unregisters_during_panic_unwinding() {
    let t0 = Instant::now();
    let (fake, w) = world(true);
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut p = EscapeHotkeyPolicy::new(fake);
        p.tick(1, t0);
        assert!(w.borrow().registered_now);
        panic!("listener loop panicked");
    }));
    assert!(unwound.is_err());
    assert!(
        !w.borrow().registered_now,
        "the hotkey must not leak when the loop unwinds"
    );
    assert_eq!((w.borrow().unregisters, w.borrow().violations), (1, 0));
}
