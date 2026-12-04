//! Unit tests for `planner` (split out to keep the module readable).

use super::*;
use LifecycleEvent as E;

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

fn drain(planner: &mut Planner, now: Instant) -> Vec<Action> {
    planner
        .poll(now)
        .map(|plan| plan.actions)
        .unwrap_or_default()
}

#[test]
fn display_burst_coalesces_into_one_relayout_after_quiet_period() {
    let t0 = Instant::now();
    let mut planner = Planner::new();
    for step in 0..5 {
        planner.push(E::DisplayChange, t0 + ms(step * 40));
        planner.push(E::DpiChanged, t0 + ms(step * 40 + 5));
        planner.push(E::WorkAreaChanged, t0 + ms(step * 40 + 10));
    }
    // Last event at 170 ms: nothing is due before the 250 ms quiet period.
    assert!(drain(&mut planner, t0 + ms(300)).is_empty());
    assert_eq!(
        drain(&mut planner, t0 + ms(170 + 250)),
        vec![Action::RehideTaskbar, Action::Relayout],
        "display/DPI changes rebase the owned taskbar snapshots before the bars move"
    );
    assert!(drain(&mut planner, t0 + ms(2000)).is_empty());
    assert_eq!(planner.next_deadline(t0 + ms(2000)), None);
}

#[test]
fn continuous_stream_is_capped_by_max_wait() {
    let t0 = Instant::now();
    let mut planner = Planner::new();
    let mut fired_at = None;
    for step in 0..40u64 {
        let now = t0 + ms(step * 100);
        planner.push(E::AppBarPosChanged, now);
        if !drain(&mut planner, now).is_empty() {
            fired_at = Some(now);
            break;
        }
    }
    let fired_at = fired_at.expect("relayout must fire despite the steady stream");
    assert!(fired_at - t0 <= DISPLAY_MAX_WAIT + ms(100));
}

#[test]
fn explorer_restart_plans_ordered_recovery_after_delay() {
    let t0 = Instant::now();
    let mut planner = Planner::new();
    planner.push(E::TaskbarCreated, t0);
    planner.push(E::TaskbarCreated, t0 + ms(100)); // duplicate broadcast coalesces
    assert!(drain(&mut planner, t0 + ms(400)).is_empty());
    assert_eq!(
        drain(&mut planner, t0 + ms(100) + EXPLORER_RESTART_DELAY),
        vec![
            Action::RehideTaskbar,
            Action::ReregisterAppBars,
            Action::RediscoverTray,
            Action::ReregisterShellHook,
        ],
        "stale registrations are re-created (no ABM_REMOVE planned) and the plain relayout is subsumed"
    );
}

#[test]
fn reregister_subsumes_pending_relayout() {
    let t0 = Instant::now();
    let mut planner = Planner::new();
    planner.push(E::DisplayChange, t0);
    planner.push(E::TaskbarCreated, t0);
    let plan = drain(&mut planner, t0 + EXPLORER_RESTART_DELAY);
    assert!(plan.contains(&Action::ReregisterAppBars));
    assert!(!plan.contains(&Action::Relayout));
    assert_eq!(planner.next_deadline(t0 + ms(5000)), None);
}

#[test]
fn retry_uses_backoff_and_gives_up_after_the_attempt_cap() {
    let t0 = Instant::now();
    let mut planner = Planner::new();
    planner.push(E::TaskbarCreated, t0);
    let mut now = t0 + EXPLORER_RESTART_DELAY;
    let mut attempts = 0;
    while let Some(plan) = planner.poll(now) {
        attempts += 1;
        let results: Vec<_> = plan
            .actions
            .iter()
            .map(|action| {
                let result = if *action == Action::ReregisterAppBars {
                    ActionResult::Retry
                } else {
                    ActionResult::Done
                };
                (*action, result)
            })
            .collect();
        planner.report(&results, now);
        let Some(next) = planner.next_deadline(now) else {
            break;
        };
        assert!(next > now, "a retry must be delayed, never immediate");
        now = next;
        assert!(attempts <= MAX_ATTEMPTS, "retries must be bounded");
    }
    assert_eq!(attempts, MAX_ATTEMPTS);
    assert_eq!(planner.gave_up(), 1);
    assert_eq!(planner.next_deadline(now), None);
}

#[test]
fn retry_backoff_grows_then_plateaus() {
    let t0 = Instant::now();
    let mut planner = Planner::new();
    planner.push(E::AppBarPosChanged, t0);
    let mut now = t0 + DISPLAY_DEBOUNCE;
    let mut gaps = Vec::new();
    for _ in 0..4 {
        let plan = planner.poll(now).expect("due");
        assert_eq!(plan.actions, vec![Action::Relayout]);
        planner.report(&[(Action::Relayout, ActionResult::Retry)], now);
        let next = planner.next_deadline(now).expect("retry scheduled");
        gaps.push(next - now);
        now = next;
    }
    assert_eq!(gaps, vec![ms(500), ms(1000), ms(2000), ms(4000)]);
}

#[test]
fn newer_event_beats_a_pending_retry() {
    let t0 = Instant::now();
    let mut planner = Planner::new();
    planner.push(E::DisplayChange, t0);
    let now = t0 + DISPLAY_DEBOUNCE;
    planner.poll(now).expect("due");
    planner.push(E::DisplayChange, now + ms(10));
    planner.report(&[(Action::Relayout, ActionResult::Retry)], now + ms(20));
    let next = planner.next_deadline(now).expect("scheduled");
    assert_eq!(next, now + ms(10) + DISPLAY_DEBOUNCE);
}

#[test]
fn fullscreen_hint_is_immediate_and_keeps_only_the_latest_value() {
    let t0 = Instant::now();
    let mut planner = Planner::new();
    planner.push(E::AppBarFullscreen(true), t0);
    planner.push(E::AppBarFullscreen(false), t0);
    assert_eq!(planner.next_deadline(t0), Some(t0));
    assert_eq!(drain(&mut planner, t0), vec![Action::FullscreenHint(false)]);
    assert!(drain(&mut planner, t0).is_empty());
}

#[test]
fn lock_pauses_once_ignores_noise_and_unlock_resyncs() {
    let t0 = Instant::now();
    let mut planner = Planner::new();
    planner.push(E::SessionLock, t0);
    planner.push(E::SessionLock, t0 + ms(1));
    assert_eq!(drain(&mut planner, t0 + ms(2)), vec![Action::PausePollers]);
    assert!(planner.is_paused());

    planner.push(E::DisplayChange, t0 + ms(10));
    planner.push(E::AppBarFullscreen(true), t0 + ms(10));
    planner.push(E::BarWindowPosChanged { hwnd: 5 }, t0 + ms(10));
    assert!(drain(&mut planner, t0 + ms(5000)).is_empty());
    assert_eq!(planner.next_deadline(t0 + ms(5000)), None);

    let unlock = t0 + ms(6000);
    planner.push(E::SessionUnlock, unlock);
    assert_eq!(drain(&mut planner, unlock), vec![Action::ResumePollers]);
    assert_eq!(
        drain(&mut planner, unlock + RESUME_DELAY),
        vec![
            Action::RehideTaskbar,
            Action::Relayout,
            Action::RediscoverTray
        ]
    );
}

#[test]
fn explorer_restart_while_locked_adds_reregistration_to_the_resync() {
    let t0 = Instant::now();
    let mut planner = Planner::new();
    planner.push(E::SessionDisconnect, t0);
    drain(&mut planner, t0);
    planner.push(E::TaskbarCreated, t0 + ms(100));
    assert!(drain(&mut planner, t0 + ms(3000)).is_empty());
    let connect = t0 + ms(4000);
    planner.push(E::SessionConnect, connect);
    drain(&mut planner, connect);
    let plan = drain(&mut planner, connect + RESUME_DELAY);
    assert_eq!(
        plan,
        vec![
            Action::RehideTaskbar,
            Action::ReregisterAppBars,
            Action::RediscoverTray,
            Action::ReregisterShellHook
        ]
    );
}

#[test]
fn overlapping_pauses_resume_only_when_every_cause_clears() {
    let t0 = Instant::now();
    let mut planner = Planner::new();
    planner.push(E::SessionLock, t0);
    planner.push(E::Suspend, t0);
    assert_eq!(drain(&mut planner, t0), vec![Action::PausePollers]);

    planner.push(E::Resume, t0 + ms(100));
    assert!(planner.is_paused(), "still locked");
    assert!(drain(&mut planner, t0 + ms(5000)).is_empty());

    planner.push(E::SessionUnlock, t0 + ms(6000));
    assert!(!planner.is_paused());
    assert_eq!(
        drain(&mut planner, t0 + ms(6000)),
        vec![Action::ResumePollers]
    );
}

#[test]
fn resume_without_a_seen_suspend_still_resyncs_without_toggling_pollers() {
    let t0 = Instant::now();
    let mut planner = Planner::new();
    planner.push(E::Resume, t0);
    assert!(
        drain(&mut planner, t0).is_empty(),
        "pollers were never paused"
    );
    assert_eq!(
        drain(&mut planner, t0 + RESUME_DELAY),
        vec![
            Action::RehideTaskbar,
            Action::Relayout,
            Action::RediscoverTray
        ]
    );
}

#[test]
fn pause_then_resume_before_the_pause_was_executed_cancels_both() {
    let t0 = Instant::now();
    let mut planner = Planner::new();
    planner.push(E::SessionLock, t0);
    planner.push(E::SessionUnlock, t0 + ms(1));
    let actions = drain(&mut planner, t0 + ms(1));
    assert!(
        !actions.contains(&Action::PausePollers) && !actions.contains(&Action::ResumePollers),
        "{actions:?}"
    );
}

#[test]
fn end_session_is_exclusive_and_the_planner_goes_inert() {
    let t0 = Instant::now();
    let mut planner = Planner::new();
    planner.push(E::DisplayChange, t0);
    planner.push(E::TaskbarCreated, t0);
    planner.push(E::EndSession, t0 + ms(1));
    assert_eq!(
        drain(&mut planner, t0 + ms(2)),
        vec![Action::RestoreForEndSession]
    );
    assert!(planner.has_ended());
    planner.push(E::DisplayChange, t0 + ms(3));
    planner.push(E::TaskbarCreated, t0 + ms(3));
    assert!(drain(&mut planner, t0 + ms(10_000)).is_empty());
    assert_eq!(planner.next_deadline(t0 + ms(10_000)), None);
}

#[test]
fn end_session_runs_even_while_paused() {
    let t0 = Instant::now();
    let mut planner = Planner::new();
    planner.push(E::SessionLock, t0);
    drain(&mut planner, t0);
    planner.push(E::EndSession, t0 + ms(5));
    assert_eq!(
        drain(&mut planner, t0 + ms(5)),
        vec![Action::RestoreForEndSession]
    );
}

#[test]
fn query_and_cancelled_end_session_do_not_plan_anything() {
    let t0 = Instant::now();
    let mut planner = Planner::new();
    planner.push(E::QueryEndSession, t0);
    planner.push(E::EndSessionCancelled, t0);
    assert!(drain(&mut planner, t0 + ms(5000)).is_empty());
    assert!(!planner.has_ended());
}

#[test]
fn bar_forwarding_is_deduplicated_and_position_forwarding_is_rate_limited() {
    let t0 = Instant::now();
    let mut planner = Planner::new();
    planner.push(
        E::BarActivate {
            hwnd: 1,
            active: true,
        },
        t0,
    );
    planner.push(
        E::BarActivate {
            hwnd: 1,
            active: false,
        },
        t0,
    );
    planner.push(
        E::BarActivate {
            hwnd: 2,
            active: true,
        },
        t0,
    );
    for _ in 0..20 {
        planner.push(E::BarWindowPosChanged { hwnd: 1 }, t0);
    }
    assert_eq!(
        drain(&mut planner, t0),
        vec![
            Action::ForwardBarActivate {
                hwnd: 1,
                active: false
            },
            Action::ForwardBarActivate {
                hwnd: 2,
                active: true
            },
        ]
    );
    assert_eq!(
        drain(&mut planner, t0 + BAR_POSITION_FORWARD_DELAY),
        vec![Action::ForwardBarWindowPosChanged { hwnd: 1 }]
    );
    assert!(drain(&mut planner, t0 + ms(1000)).is_empty());
}

#[test]
fn overflow_forces_a_conservative_resync() {
    let t0 = Instant::now();
    let mut planner = Planner::new();
    planner.push(E::Overflow, t0);
    assert_eq!(
        drain(&mut planner, t0 + DISPLAY_DEBOUNCE),
        vec![
            Action::RehideTaskbar,
            Action::ReregisterAppBars,
            Action::RediscoverTray,
            Action::ReregisterShellHook
        ],
        "a lost TaskbarCreated must still lead to re-registration"
    );
}

#[test]
fn overflow_while_paused_adds_reregistration_to_the_resume_resync() {
    let t0 = Instant::now();
    let mut planner = Planner::new();
    planner.push(E::SessionLock, t0);
    drain(&mut planner, t0);
    planner.push(E::Overflow, t0 + ms(10));
    planner.push(E::SessionUnlock, t0 + ms(20));
    drain(&mut planner, t0 + ms(20));
    let plan = drain(&mut planner, t0 + ms(20) + RESUME_DELAY);
    assert!(plan.contains(&Action::ReregisterAppBars), "{plan:?}");
    assert!(plan.contains(&Action::ReregisterShellHook), "{plan:?}");
}

#[test]
fn dropped_pause_transitions_are_recovered_from_the_authoritative_bits() {
    let t0 = Instant::now();
    let mut planner = Planner::new();
    // The Lock event was dropped, but the lossless bits say "locked".
    planner.sync_pause_bits(0b001, t0);
    assert!(planner.is_paused());
    assert_eq!(drain(&mut planner, t0), vec![Action::PausePollers]);
    // The Unlock event was dropped too.
    planner.sync_pause_bits(0, t0 + ms(100));
    assert!(!planner.is_paused());
    assert_eq!(
        drain(&mut planner, t0 + ms(100)),
        vec![Action::ResumePollers]
    );
    assert_eq!(
        drain(&mut planner, t0 + ms(100) + RESUME_DELAY),
        vec![
            Action::RehideTaskbar,
            Action::Relayout,
            Action::RediscoverTray
        ]
    );
    // In-sync bits change nothing.
    planner.sync_pause_bits(0, t0 + ms(5000));
    assert!(drain(&mut planner, t0 + ms(9000)).is_empty());
}

#[test]
fn clear_session_pause_clears_lock_and_disconnect_but_never_suspend() {
    let t0 = Instant::now();
    let mut planner = Planner::new();
    planner.push(E::SessionLock, t0);
    planner.push(E::SessionDisconnect, t0);
    planner.push(E::Suspend, t0);
    drain(&mut planner, t0);
    planner.clear_session_pause(t0 + ms(10));
    assert!(planner.is_paused(), "still suspended");
    assert_eq!(planner.pause_bits(), 0b100);
    assert!(drain(&mut planner, t0 + ms(10)).is_empty());
    // Only the resume event ends the suspend.
    planner.push(E::Resume, t0 + ms(20));
    assert!(!planner.is_paused());
    assert_eq!(
        drain(&mut planner, t0 + ms(20)),
        vec![Action::ResumePollers]
    );
}

#[test]
fn clear_session_pause_without_suspend_resumes() {
    let t0 = Instant::now();
    let mut planner = Planner::new();
    planner.push(E::SessionLock, t0);
    drain(&mut planner, t0);
    planner.clear_session_pause(t0 + ms(10));
    assert!(!planner.is_paused());
    assert_eq!(
        drain(&mut planner, t0 + ms(10)),
        vec![Action::ResumePollers]
    );
}

#[test]
fn loop_breaker_rate_limits_layout_rewrites_against_a_ping_pong_peer() {
    // Another AppBar that answers every rewrite with a position change would
    // otherwise make us rewrite forever. Count rewrites over a minute.
    let t0 = Instant::now();
    let mut planner = Planner::new();
    let mut rewrites = 0;
    let mut now = t0;
    planner.push(E::AppBarPosChanged, now);
    let end = t0 + Duration::from_secs(60);
    while now < end {
        let Some(due) = planner.next_deadline(now) else {
            break;
        };
        now = due.max(now);
        if let Some(plan) = planner.poll(now) {
            assert_eq!(plan.actions, vec![Action::Relayout]);
            rewrites += 1;
            planner.report(&[(Action::Relayout, ActionResult::Done)], now);
            // The peer immediately answers with another notification.
            planner.push(E::AppBarPosChanged, now + ms(1));
        }
        now += ms(1);
    }
    // Without the breaker: one rewrite per 250 ms debounce = 240 in a minute.
    // With it: LOOP_LIMIT rewrites per (burst + cooldown) cycle.
    assert!(rewrites <= 40, "rewrites={rewrites}");
    assert!(rewrites >= LOOP_LIMIT, "breaker must not stop it entirely");
}

#[test]
fn unchanged_relayouts_never_trip_the_breaker_or_reschedule() {
    let t0 = Instant::now();
    let mut planner = Planner::new();
    let mut now = t0;
    for _ in 0..20 {
        planner.push(E::AppBarPosChanged, now);
        now += DISPLAY_DEBOUNCE;
        let plan = planner.poll(now).expect("due");
        planner.report(&[(plan.actions[0], ActionResult::Unchanged)], now);
    }
    assert_eq!(planner.next_deadline(now), None);
    planner.push(E::AppBarPosChanged, now);
    assert_eq!(
        planner.next_deadline(now),
        Some(now + DISPLAY_DEBOUNCE),
        "no cooldown after idempotent runs"
    );
}

#[test]
fn secondary_request_plans_one_reconcile_after_its_short_delay() {
    let t0 = Instant::now();
    let mut planner = Planner::new();
    planner.push(E::SecondaryBarsRequested, t0);
    planner.push(E::SecondaryBarsRequested, t0 + ms(10));
    assert_eq!(
        planner.next_deadline(t0),
        Some(t0 + SECONDARY_RECONCILE_DELAY)
    );
    assert!(drain(&mut planner, t0 + ms(50)).is_empty());
    assert_eq!(
        drain(&mut planner, t0 + SECONDARY_RECONCILE_DELAY),
        vec![Action::ReconcileSecondaryBars]
    );
    assert_eq!(planner.next_deadline(t0 + SECONDARY_RECONCILE_DELAY), None);
}

#[test]
fn secondary_backoff_retries_are_planned_at_their_due_instants_with_no_other_event() {
    let t0 = Instant::now();
    let mut planner = Planner::new();
    // The executor reports each backoff end after the reconcile that failed: 1 s, then 5 s, then 30 s later.
    let mut now = t0;
    for wait in [ms(1_000), ms(5_000), ms(30_000)] {
        let due = now + wait;
        planner.push(E::SecondaryBarsRetry { at: due }, now);
        assert_eq!(planner.next_deadline(now), Some(due));
        assert!(
            drain(&mut planner, due - ms(1)).is_empty(),
            "not before the backoff ends"
        );
        assert_eq!(
            drain(&mut planner, due),
            vec![Action::ReconcileSecondaryBars]
        );
        now = due;
    }
    // Given up: nothing is reported, nothing is planned.
    assert_eq!(planner.next_deadline(now), None);
    assert!(drain(&mut planner, now + ms(3_600_000)).is_empty());
}

#[test]
fn secondary_retry_keeps_the_earlier_due_instant_and_is_dropped_while_paused() {
    let t0 = Instant::now();
    let mut planner = Planner::new();
    planner.push(E::SecondaryBarsRetry { at: t0 + ms(5_000) }, t0);
    planner.push(E::SecondaryBarsRetry { at: t0 + ms(1_000) }, t0);
    planner.push(E::SecondaryBarsRetry { at: t0 + ms(9_000) }, t0);
    assert_eq!(planner.next_deadline(t0), Some(t0 + ms(1_000)));

    let mut paused = Planner::new();
    paused.push(E::SessionLock, t0);
    let _ = drain(&mut paused, t0);
    paused.push(E::SecondaryBarsRetry { at: t0 + ms(1_000) }, t0);
    assert!(
        !drain(&mut paused, t0 + ms(2_000)).contains(&Action::ReconcileSecondaryBars),
        "paused: the resume resync reconciles instead"
    );
}
