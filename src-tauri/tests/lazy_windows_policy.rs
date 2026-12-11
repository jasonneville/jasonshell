//! Tier 3 item 2: pure policy/state machine of the lazy window registry (RED until implemented).
//!
//! # Contract for `src-tauri/src/lazy_windows/policy.rs`
//!
//! This file is included by path (`#[path = "../src/lazy_windows/policy.rs"] mod policy;`), exactly like
//! `snipping_event_routing.rs` includes the snipping modules. `policy.rs` therefore MUST be `std`-only: no
//! `crate::`, no `tauri`, no `windows` imports, no clock, no threads. The glue (`src-tauri/src/lazy_windows.rs`,
//! `mod policy;` + `pub(crate) use`) owns Tauri, the UI-thread hop, the clock (`Millis` = monotonic
//! milliseconds supplied by the caller) and all I/O. Every method is synchronous and total (no panics, no
//! `unwrap` on any input, unknown labels included).
//!
//! ```text
//! pub type InstanceId = u64;            // nonzero, unique across ALL labels, never reused in one Registry
//! pub type Millis = u64;                // caller-supplied monotonic milliseconds
//!
//! pub const READY_FALLBACK_MS: Millis = 1_500;     // bounded wait for `surface_ready`, measured from `created`
//! pub const IDLE_TEARDOWN_MS: Millis = 600_000;    // 10 min hidden
//! pub const EAGER_LABELS: &[&str];                 // built at startup, never governed by the registry
//! pub const LAZY_LABELS: &[&str];                  // governed by the registry
//! pub const IDLE_TEARDOWN_LABELS: &[&str];         // stateless subset of LAZY_LABELS
//!
//! #[derive(Debug, Clone, Copy, PartialEq, Eq)]
//! pub struct Config { pub ready_fallback_ms: Millis, pub idle_teardown_ms: Millis }
//! impl Config { pub const DEFAULT: Config /* the two consts above */ }
//!
//! #[derive(Debug, Clone, Copy, PartialEq, Eq)]
//! pub enum Refusal { Exiting, NotLazy }
//!
//! #[derive(Debug, Clone, Copy, PartialEq, Eq)]
//! pub enum EnsureStep {
//!     Create { instance: InstanceId },      // caller must create on the UI thread, then created()/create_failed()
//!     InFlight { instance: InstanceId },    // another caller is creating (single flight); wait/retry, never create
//!     Exists { instance: InstanceId },      // window exists (AwaitingReady or Ready)
//!     Destroying { instance: InstanceId },  // teardown in progress; retry after destroyed()
//!     Refused(Refusal),
//! }
//!
//! #[derive(Debug, PartialEq, Eq)]
//! pub enum OpenStep<P> {
//!     Create { instance: InstanceId },                          // payload stored as pending; caller creates
//!     Queued { instance: InstanceId, superseded: Option<P> },   // window not ready: payload pending, older dropped
//!     Deliver { instance: InstanceId, payload: P },             // renderer ready: emit now
//!     Destroying { instance: InstanceId },                      // nothing stored; retry after destroyed()
//!     Refused(Refusal),                                         // nothing stored
//! }
//!
//! #[derive(Debug, PartialEq, Eq)]
//! pub enum ReadyStep<P> {
//!     Ignored,                                   // unknown label, stale/unknown instance, not created yet
//!     Duplicate,                                 // already Ready for this instance (also after fallback)
//!     Ready { pending: Option<P> },              // first ready; pending delivered exactly once; Some => reveal
//! }
//!
//! #[derive(Debug, PartialEq, Eq)]
//! pub struct Fallback<P> { pub label: &'static str, pub instance: InstanceId, pub pending: Option<P> }
//!
//! #[derive(Debug, PartialEq, Eq)]
//! pub struct HideStep<P> { pub window_exists: bool, pub instance: Option<InstanceId>, pub cancelled: Option<P> }
//!
//! #[derive(Debug, Clone, Copy, PartialEq, Eq)]
//! pub struct Query { pub exists: bool, pub ready: bool, pub visible: bool, pub instance: Option<InstanceId> }
//!
//! pub struct Registry<P> { .. }
//! impl<P> Registry<P> {
//!     pub fn new(config: Config) -> Self;
//!     pub fn ensure(&mut self, label: &str, now: Millis) -> EnsureStep;
//!     pub fn open(&mut self, label: &str, payload: P, now: Millis) -> OpenStep<P>;   // marks visible intent, cancels idle
//!     pub fn created(&mut self, label: &str, instance: InstanceId, now: Millis) -> bool;   // Creating -> AwaitingReady
//!     pub fn create_failed(&mut self, label: &str, instance: InstanceId) -> Option<P>;    // -> Absent; returns dropped pending
//!     pub fn ready(&mut self, label: &str, instance: InstanceId, now: Millis) -> ReadyStep<P>;
//!     pub fn fallback_due_open(&mut self, now: Millis) -> Vec<Fallback<P>>;   // AwaitingReady WITH a pending open, now >= max(created, open) + fallback
//!     pub fn hide(&mut self, label: &str, now: Millis) -> HideStep<P>;   // never creates, never consumes an instance
//!     pub fn query(&self, label: &str) -> Query;                         // absent => all false / None
//!     pub fn idle_due(&self, now: Millis) -> Vec<(&'static str, InstanceId)>;
//!     pub fn begin_teardown(&mut self, label: &str, instance: InstanceId, now: Millis) -> bool;   // revalidates due
//!     pub fn destroyed(&mut self, label: &str, instance: InstanceId) -> bool;   // any phase; stale instance ignored
//!     pub fn begin_exit(&mut self);
//! }
//! ```
//!
//! Phases (private): Absent -> Creating(instance) -> AwaitingReady(instance, created_at) -> Ready(instance)
//! -> Destroying(instance) -> Absent. `destroyed` (a real window destroy from any cause) resets any phase to
//! Absent when the instance matches. `begin_exit` makes `ensure`/`open` return `Refused(Exiting)` and store
//! nothing; `hide`/`query`/`ready`/`destroyed` keep working so shutdown can drain.
//!
//! Semantics pinned below: single flight; instance ids on the readiness handshake; pending payload delivered
//! exactly once (after ready, or by the bounded fallback); newer open supersedes older pending; hide before
//! ready cancels pending; absent window is hidden and is never created by hide/query; failed creation is
//! retryable; exit admission blocks creation; idle teardown only for the stateless subset, exactly at the
//! threshold, restarted by every show/hide, never while visible; destroyed -> re-created cleanly.
#[path = "../src/lazy_windows/policy.rs"]
mod policy;

use policy::*;
use std::collections::BTreeSet;

const AUDIO: &str = "audio-panel";
const CALENDAR: &str = "calendar-panel";
const NOTIFICATIONS: &str = "notification-center";
const ISLAND: &str = "island-panel";
const NETWORK_CARD: &str = "network-card";
const COMMAND: &str = "command-panel";
const SETTINGS: &str = "settings-panel";
const PROCESS: &str = "process-manager";
const TERMINAL: &str = "terminal-panel";
const STACK: &str = "stack-popup";
const QUICK_LAUNCH: &str = "quick-launch-panel";
const GALLERY: &str = "task-gallery";
const PREVIEW: &str = "task-preview";
const TRAY: &str = "tray-panel";
const HISTORY: &str = "speech-history-panel";
const CONTEXT_MENU: &str = "context-menu-overlay";
const SPEECH_INDICATOR: &str = "speech-indicator";
const QUICK_COMMAND_NOTIFICATION: &str = "quick-command-notification";

fn set(labels: &[&str]) -> BTreeSet<String> {
    labels.iter().map(|label| (*label).to_owned()).collect()
}

fn registry() -> Registry<String> {
    Registry::new(Config::DEFAULT)
}

/// Create the window and report the renderer ready; returns its instance.
fn boot(reg: &mut Registry<String>, label: &str, now: Millis) -> InstanceId {
    let EnsureStep::Create { instance } = reg.ensure(label, now) else {
        panic!("{label} should need creation");
    };
    assert!(reg.created(label, instance, now));
    assert!(matches!(
        reg.ready(label, instance, now),
        ReadyStep::Ready { .. }
    ));
    instance
}

// ---------------------------------------------------------------- classification

#[test]
fn eager_and_lazy_sets_are_the_decided_partition() {
    assert_eq!(
        set(EAGER_LABELS),
        set(&["top-bar", "bottom-bar", "search-panel"])
    );
    assert_eq!(
        set(LAZY_LABELS),
        set(&[
            PREVIEW,
            STACK,
            PROCESS,
            QUICK_LAUNCH,
            GALLERY,
            SETTINGS,
            TRAY,
            TERMINAL,
            COMMAND,
            AUDIO,
            HISTORY,
            CALENDAR,
            NOTIFICATIONS,
            ISLAND,
            NETWORK_CARD,
            CONTEXT_MENU,
            SPEECH_INDICATOR,
            QUICK_COMMAND_NOTIFICATION,
        ])
    );
    assert_eq!(
        EAGER_LABELS.len() + LAZY_LABELS.len(),
        21,
        "no duplicate or overlapping label"
    );
    assert!(set(EAGER_LABELS).is_disjoint(&set(LAZY_LABELS)));
}

#[test]
fn only_stateless_flyouts_may_be_torn_down_when_idle() {
    assert_eq!(
        set(IDLE_TEARDOWN_LABELS),
        set(&[
            AUDIO,
            CALENDAR,
            NOTIFICATIONS,
            ISLAND,
            TRAY,
            HISTORY,
            QUICK_LAUNCH,
            // Hover surfaces and overlays: Rust replays everything they show on every open.
            PREVIEW,
            GALLERY,
            NETWORK_CARD,
            CONTEXT_MENU,
            SPEECH_INDICATOR,
            QUICK_COMMAND_NOTIFICATION,
            // Tab lives in Rust; rows, filter and sort reset on every open; telemetry is vetoed.
            PROCESS,
        ])
    );
    assert!(set(IDLE_TEARDOWN_LABELS).is_subset(&set(LAZY_LABELS)));
    // The renderer owns state Rust cannot replay: a PTY session, a dirty editor, an unsaved command
    // draft or prompt, a Settings draft.
    for stateful in [TERMINAL, STACK, SETTINGS, COMMAND] {
        assert!(
            !IDLE_TEARDOWN_LABELS.contains(&stateful),
            "{stateful} holds state"
        );
    }
    assert_eq!(IDLE_TEARDOWN_MS, 600_000);
    assert!(
        READY_FALLBACK_MS > 0 && READY_FALLBACK_MS <= 5_000,
        "fallback must be bounded"
    );
    assert_eq!(Config::DEFAULT.idle_teardown_ms, IDLE_TEARDOWN_MS);
    assert_eq!(Config::DEFAULT.ready_fallback_ms, READY_FALLBACK_MS);
}

#[test]
fn eager_and_unknown_labels_are_refused_and_never_stored() {
    let mut reg = registry();
    for label in [
        "top-bar",
        "bottom-bar",
        "search-panel",
        "snip-overlay-7-m0",
        "nope",
        "",
    ] {
        assert_eq!(
            reg.ensure(label, 0),
            EnsureStep::Refused(Refusal::NotLazy),
            "{label}"
        );
        assert_eq!(
            reg.open(label, "x".into(), 0),
            OpenStep::Refused(Refusal::NotLazy),
            "{label}"
        );
        assert_eq!(reg.ready(label, 1, 0), ReadyStep::Ignored, "{label}");
        assert!(!reg.created(label, 1, 0), "{label}");
        assert!(!reg.destroyed(label, 1), "{label}");
        let hidden = reg.hide(label, 0);
        assert!(!hidden.window_exists && hidden.instance.is_none() && hidden.cancelled.is_none());
        assert!(!reg.query(label).exists);
    }
}

// ---------------------------------------------------------------- creation

#[test]
fn creation_is_single_flight_per_label_and_independent_across_labels() {
    let mut reg = registry();
    let EnsureStep::Create { instance } = reg.ensure(AUDIO, 0) else {
        panic!("first ensure creates")
    };
    for _ in 0..5 {
        assert_eq!(
            reg.ensure(AUDIO, 1),
            EnsureStep::InFlight { instance },
            "only one creator"
        );
    }
    let EnsureStep::Create { instance: other } = reg.ensure(CALENDAR, 1) else {
        panic!("other label creates")
    };
    assert_ne!(instance, other, "instance ids are unique across labels");
    assert!(instance > 0 && other > 0);
}

#[test]
fn created_window_reports_exists_and_rejects_a_stale_creator() {
    let mut reg = registry();
    let EnsureStep::Create { instance } = reg.ensure(AUDIO, 0) else {
        panic!()
    };
    assert!(
        !reg.created(AUDIO, instance + 99, 0),
        "wrong instance cannot complete creation"
    );
    assert!(reg.created(AUDIO, instance, 5));
    assert_eq!(reg.ensure(AUDIO, 6), EnsureStep::Exists { instance });
    assert!(!reg.created(AUDIO, instance, 7), "creation completes once");
    let q = reg.query(AUDIO);
    assert!(q.exists && !q.ready && !q.visible);
    assert_eq!(q.instance, Some(instance));
}

#[test]
fn creation_failure_leaves_the_slot_retryable_with_a_fresh_instance() {
    let mut reg = registry();
    let OpenStep::Create { instance: first } = reg.open(AUDIO, "lost?".into(), 0) else {
        panic!()
    };
    assert_eq!(
        reg.create_failed(AUDIO, first + 1),
        None,
        "stale failure ignored"
    );
    assert_eq!(
        reg.ensure(AUDIO, 1),
        EnsureStep::InFlight { instance: first }
    );
    assert_eq!(
        reg.create_failed(AUDIO, first),
        Some("lost?".to_owned()),
        "dropped payload is handed back for logging"
    );
    assert!(!reg.query(AUDIO).exists);
    let EnsureStep::Create { instance: second } = reg.ensure(AUDIO, 2) else {
        panic!("retry must create")
    };
    assert!(second > first, "a retry gets a new instance id");
    assert!(reg.created(AUDIO, second, 3));
    assert_eq!(
        reg.ready(AUDIO, second, 3),
        ReadyStep::Ready { pending: None },
        "failed attempt's payload is not resurrected"
    );
}

#[test]
fn exit_admission_blocks_creation_and_open_but_not_drain_paths() {
    let mut reg = registry();
    let live = boot(&mut reg, AUDIO, 0);
    let mut racing = registry();
    let EnsureStep::Create { instance: mid } = racing.ensure(CALENDAR, 0) else {
        panic!()
    };
    racing.begin_exit();
    reg.begin_exit();
    assert_eq!(
        reg.ensure(CALENDAR, 1),
        EnsureStep::Refused(Refusal::Exiting)
    );
    assert_eq!(
        reg.open(CALENDAR, "p".into(), 1),
        OpenStep::Refused(Refusal::Exiting)
    );
    assert!(!reg.query(CALENDAR).exists, "refused open stored nothing");
    // An open on an existing window is refused as well: no new work during shutdown.
    assert_eq!(
        reg.open(AUDIO, "p".into(), 1),
        OpenStep::Refused(Refusal::Exiting)
    );
    // Drain paths still work.
    assert!(reg.hide(AUDIO, 2).window_exists);
    assert!(reg.query(AUDIO).exists);
    assert!(reg.destroyed(AUDIO, live));
    // A creation already in flight can finish bookkeeping (glue then destroys the window).
    assert!(racing.created(CALENDAR, mid, 1));
    assert_eq!(
        racing.ensure(AUDIO, 2),
        EnsureStep::Refused(Refusal::Exiting)
    );
}

// ---------------------------------------------------------------- readiness handshake and pending payload

#[test]
fn first_open_on_an_absent_window_creates_then_delivers_once_after_ready() {
    let mut reg = registry();
    let OpenStep::Create { instance } = reg.open(AUDIO, "open-1".into(), 0) else {
        panic!("absent => create")
    };
    assert!(reg.created(AUDIO, instance, 10));
    assert!(
        reg.query(AUDIO).visible,
        "open expresses visible intent immediately"
    );
    assert!(
        !reg.query(AUDIO).ready,
        "not ready until the renderer reports"
    );
    assert_eq!(
        reg.ready(AUDIO, instance, 20),
        ReadyStep::Ready {
            pending: Some("open-1".to_owned())
        }
    );
    assert_eq!(
        reg.ready(AUDIO, instance, 21),
        ReadyStep::Duplicate,
        "never replayed"
    );
    assert!(reg.query(AUDIO).ready);
}

#[test]
fn open_while_awaiting_ready_is_queued_and_open_when_ready_delivers_immediately() {
    let mut reg = registry();
    let EnsureStep::Create { instance } = reg.ensure(AUDIO, 0) else {
        panic!()
    };
    assert!(reg.created(AUDIO, instance, 0));
    assert_eq!(
        reg.open(AUDIO, "a".into(), 1),
        OpenStep::Queued {
            instance,
            superseded: None
        }
    );
    assert_eq!(
        reg.ready(AUDIO, instance, 2),
        ReadyStep::Ready {
            pending: Some("a".to_owned())
        }
    );
    assert_eq!(
        reg.open(AUDIO, "b".into(), 3),
        OpenStep::Deliver {
            instance,
            payload: "b".to_owned()
        }
    );
    assert_eq!(
        reg.open(AUDIO, "c".into(), 4),
        OpenStep::Deliver {
            instance,
            payload: "c".to_owned()
        }
    );
}

#[test]
fn newer_open_supersedes_older_pending_payload() {
    let mut reg = registry();
    let OpenStep::Create { instance } = reg.open(PROCESS, "pid:100".into(), 0) else {
        panic!()
    };
    // Still Creating: second open supersedes the first, third supersedes the second.
    assert_eq!(
        reg.open(PROCESS, "pid:200".into(), 1),
        OpenStep::Queued {
            instance,
            superseded: Some("pid:100".to_owned())
        }
    );
    assert!(reg.created(PROCESS, instance, 2));
    assert_eq!(
        reg.open(PROCESS, "pid:300".into(), 3),
        OpenStep::Queued {
            instance,
            superseded: Some("pid:200".to_owned())
        }
    );
    assert_eq!(
        reg.ready(PROCESS, instance, 4),
        ReadyStep::Ready {
            pending: Some("pid:300".to_owned())
        }
    );
}

#[test]
fn stale_instance_ready_is_ignored_and_does_not_consume_the_pending_payload() {
    let mut reg = registry();
    let OpenStep::Create { instance: old } = reg.open(COMMAND, "first".into(), 0) else {
        panic!()
    };
    assert!(reg.created(COMMAND, old, 0));
    assert!(
        reg.destroyed(COMMAND, old),
        "window died before its renderer reported"
    );
    let OpenStep::Create { instance: new } = reg.open(COMMAND, "second".into(), 5) else {
        panic!()
    };
    assert!(reg.created(COMMAND, new, 5));
    assert_eq!(
        reg.ready(COMMAND, old, 6),
        ReadyStep::Ignored,
        "late ready of the dead renderer"
    );
    assert!(!reg.query(COMMAND).ready);
    assert_eq!(
        reg.ready(COMMAND, new, 7),
        ReadyStep::Ready {
            pending: Some("second".to_owned())
        }
    );
}

#[test]
fn ready_before_created_or_for_an_unknown_instance_is_ignored() {
    let mut reg = registry();
    assert_eq!(reg.ready(AUDIO, 1, 0), ReadyStep::Ignored, "no window yet");
    let EnsureStep::Create { instance } = reg.ensure(AUDIO, 0) else {
        panic!()
    };
    assert_eq!(
        reg.ready(AUDIO, instance, 1),
        ReadyStep::Ignored,
        "still Creating: handshake cannot beat created()"
    );
    assert_eq!(reg.ready(AUDIO, instance + 1, 1), ReadyStep::Ignored);
    assert_eq!(
        reg.ensure(AUDIO, 2),
        EnsureStep::InFlight { instance },
        "ignored ready changed nothing"
    );
}

#[test]
fn hide_before_ready_cancels_the_pending_open() {
    let mut reg = registry();
    let EnsureStep::Create { instance } = reg.ensure(AUDIO, 0) else {
        panic!()
    };
    assert!(reg.created(AUDIO, instance, 0));
    assert!(matches!(
        reg.open(AUDIO, "stale-open".into(), 1),
        OpenStep::Queued { .. }
    ));
    let hidden = reg.hide(AUDIO, 2);
    assert_eq!(
        hidden,
        HideStep {
            window_exists: true,
            instance: Some(instance),
            cancelled: Some("stale-open".to_owned())
        }
    );
    assert!(!reg.query(AUDIO).visible);
    assert_eq!(
        reg.ready(AUDIO, instance, 3),
        ReadyStep::Ready { pending: None },
        "cancelled open is never revealed"
    );
}

#[test]
fn hide_during_creation_cancels_pending_without_a_window() {
    let mut reg = registry();
    let OpenStep::Create { instance } = reg.open(AUDIO, "x".into(), 0) else {
        panic!()
    };
    let hidden = reg.hide(AUDIO, 1);
    assert!(
        !hidden.window_exists,
        "the native window does not exist yet"
    );
    assert_eq!(hidden.cancelled, Some("x".to_owned()));
    assert!(reg.created(AUDIO, instance, 2));
    assert_eq!(
        reg.ready(AUDIO, instance, 3),
        ReadyStep::Ready { pending: None }
    );
}

#[test]
fn hide_and_query_on_an_absent_window_never_create_and_report_hidden() {
    let mut reg = registry();
    for label in LAZY_LABELS {
        let q = reg.query(label);
        assert_eq!(
            q,
            Query {
                exists: false,
                ready: false,
                visible: false,
                instance: None
            },
            "{label}"
        );
        let h = reg.hide(label, 0);
        assert_eq!(
            h,
            HideStep {
                window_exists: false,
                instance: None,
                cancelled: None
            },
            "{label}"
        );
    }
    // Nothing was created or numbered: the very first real creation is still instance 1.
    assert_eq!(reg.ensure(AUDIO, 1), EnsureStep::Create { instance: 1 });
}

#[test]
fn settings_toggle_on_an_absent_window_takes_the_open_path() {
    // The glue's toggle is: if query(label).visible { hide } else { open }.
    let mut reg = registry();
    assert!(
        !reg.query(SETTINGS).visible,
        "absent settings window is hidden, not an error"
    );
    let OpenStep::Create { instance } = reg.open(SETTINGS, "toggle".into(), 0) else {
        panic!()
    };
    assert!(reg.query(SETTINGS).visible);
    assert!(reg.created(SETTINGS, instance, 1));
    assert_eq!(
        reg.ready(SETTINGS, instance, 2),
        ReadyStep::Ready {
            pending: Some("toggle".to_owned())
        }
    );
    let hidden = reg.hide(SETTINGS, 3);
    assert!(hidden.window_exists && hidden.cancelled.is_none());
    assert!(!reg.query(SETTINGS).visible);
    assert!(
        matches!(
            reg.open(SETTINGS, "toggle".into(), 4),
            OpenStep::Deliver { .. }
        ),
        "reopen reuses the live window"
    );
}

// ---------------------------------------------------------------- bounded fallback

#[test]
fn fallback_delivers_the_pending_payload_exactly_once_at_the_deadline() {
    let mut reg = registry();
    let OpenStep::Create { instance } = reg.open(QUICK_LAUNCH, "p".into(), 100) else {
        panic!()
    };
    assert!(reg.created(QUICK_LAUNCH, instance, 1_000));
    let deadline = 1_000 + READY_FALLBACK_MS;
    assert!(
        reg.fallback_due_open(deadline - 1).is_empty(),
        "not before the deadline"
    );
    assert_eq!(
        reg.fallback_due_open(deadline),
        vec![Fallback {
            label: QUICK_LAUNCH,
            instance,
            pending: Some("p".to_owned())
        }]
    );
    assert!(
        reg.fallback_due_open(deadline + 10_000).is_empty(),
        "exactly once"
    );
    assert!(
        reg.query(QUICK_LAUNCH).ready,
        "assumed ready after the fallback"
    );
    assert_eq!(
        reg.ready(QUICK_LAUNCH, instance, deadline + 1),
        ReadyStep::Duplicate,
        "late genuine ready cannot replay"
    );
    assert!(matches!(
        reg.open(QUICK_LAUNCH, "next".into(), deadline + 2),
        OpenStep::Deliver { .. }
    ));
}

#[test]
fn fallback_needs_a_pending_open_and_runs_from_the_later_of_creation_and_the_open() {
    let mut reg = registry();
    let EnsureStep::Create { instance } = reg.ensure(AUDIO, 0) else {
        panic!()
    };
    assert!(
        reg.fallback_due_open(READY_FALLBACK_MS * 100).is_empty(),
        "a Creating slot has no deadline yet"
    );
    assert!(reg.created(AUDIO, instance, 50_000));
    // Nothing is waiting for this window: it is never released early, so a later open cannot be
    // delivered to a renderer that has not said it is ready.
    assert!(reg
        .fallback_due_open(50_000 + READY_FALLBACK_MS * 10)
        .is_empty());
    assert!(!reg.query(AUDIO).ready);
    assert!(
        reg.next_deadline()
            .is_none_or(|deadline| deadline >= 50_000 + IDLE_TEARDOWN_MS),
        "no fallback deadline without a pending open"
    );
    // An open arrives much later: its wait starts then, not at creation.
    let open_at = 50_000 + READY_FALLBACK_MS * 10;
    assert!(matches!(
        reg.open(AUDIO, "late".into(), open_at),
        OpenStep::Queued { .. }
    ));
    assert_eq!(reg.next_deadline(), Some(open_at + READY_FALLBACK_MS));
    assert!(reg
        .fallback_due_open(open_at + READY_FALLBACK_MS - 1)
        .is_empty());
    assert_eq!(
        reg.fallback_due_open(open_at + READY_FALLBACK_MS),
        vec![Fallback {
            label: AUDIO,
            instance,
            pending: Some("late".to_owned())
        }]
    );
    assert!(reg.query(AUDIO).ready);
}

#[test]
fn fallback_loses_to_a_genuine_ready_that_arrives_first() {
    let mut reg = registry();
    let OpenStep::Create { instance } = reg.open(TRAY, "p".into(), 0) else {
        panic!()
    };
    assert!(reg.created(TRAY, instance, 0));
    assert_eq!(
        reg.ready(TRAY, instance, 10),
        ReadyStep::Ready {
            pending: Some("p".to_owned())
        }
    );
    assert!(
        reg.fallback_due_open(READY_FALLBACK_MS * 10).is_empty(),
        "no second delivery"
    );
}

// ---------------------------------------------------------------- idle teardown

fn hidden_flyout(reg: &mut Registry<String>, label: &str, hidden_at: Millis) -> InstanceId {
    let instance = boot(reg, label, 0);
    let OpenStep::Deliver { .. } = reg.open(label, "show".into(), 1) else {
        panic!()
    };
    reg.hide(label, hidden_at);
    instance
}

#[test]
fn idle_teardown_is_due_exactly_at_the_threshold_for_hidden_stateless_flyouts() {
    let mut reg = registry();
    let instance = hidden_flyout(&mut reg, AUDIO, 1_000);
    assert!(reg.idle_due(1_000 + IDLE_TEARDOWN_MS - 1).is_empty());
    assert_eq!(
        reg.idle_due(1_000 + IDLE_TEARDOWN_MS),
        vec![(AUDIO, instance)]
    );
    assert!(
        !reg.begin_teardown(AUDIO, instance, 1_000 + IDLE_TEARDOWN_MS - 1),
        "revalidates the threshold"
    );
    assert!(reg.begin_teardown(AUDIO, instance, 1_000 + IDLE_TEARDOWN_MS));
}

#[test]
fn idle_teardown_never_applies_to_stateful_windows_or_visible_windows() {
    let mut reg = registry();
    for label in [TERMINAL, STACK, SETTINGS, COMMAND] {
        hidden_flyout(&mut reg, label, 0);
    }
    let visible = boot(&mut reg, CALENDAR, 0);
    assert!(matches!(
        reg.open(CALENDAR, "p".into(), 1),
        OpenStep::Deliver { .. }
    ));
    assert!(
        reg.idle_due(IDLE_TEARDOWN_MS * 1000).is_empty(),
        "stateful hidden + visible stateless are never due"
    );
    assert!(!reg.begin_teardown(CALENDAR, visible, IDLE_TEARDOWN_MS * 1000));
    assert!(!reg.begin_teardown(TERMINAL, 1, IDLE_TEARDOWN_MS * 1000));
}

#[test]
fn showing_cancels_idle_and_every_hide_restarts_the_clock() {
    let mut reg = registry();
    let instance = hidden_flyout(&mut reg, CALENDAR, 0);
    let almost = IDLE_TEARDOWN_MS - 1;
    assert!(matches!(
        reg.open(CALENDAR, "again".into(), almost),
        OpenStep::Deliver { .. }
    ));
    assert!(
        reg.idle_due(IDLE_TEARDOWN_MS * 5).is_empty(),
        "visible again: not due"
    );
    assert!(!reg.begin_teardown(CALENDAR, instance, IDLE_TEARDOWN_MS * 5));
    reg.hide(CALENDAR, almost + 10);
    assert!(
        reg.idle_due(almost + 10 + IDLE_TEARDOWN_MS - 1).is_empty(),
        "clock restarted by the later hide"
    );
    assert_eq!(
        reg.idle_due(almost + 10 + IDLE_TEARDOWN_MS),
        vec![(CALENDAR, instance)]
    );
}

#[test]
fn a_flyout_created_but_never_shown_ages_from_creation() {
    let mut reg = registry();
    let EnsureStep::Create { instance } = reg.ensure(QUICK_LAUNCH, 7) else {
        panic!()
    };
    assert!(reg.created(QUICK_LAUNCH, instance, 7));
    assert!(matches!(
        reg.ready(QUICK_LAUNCH, instance, 8),
        ReadyStep::Ready { pending: None }
    ));
    assert_eq!(
        reg.idle_due(7 + IDLE_TEARDOWN_MS),
        vec![(QUICK_LAUNCH, instance)]
    );
    assert!(reg.idle_due(6 + IDLE_TEARDOWN_MS).is_empty());
}

#[test]
fn a_pending_open_or_unfinished_creation_is_never_idle() {
    let mut reg = registry();
    let OpenStep::Create { instance } = reg.open(TRAY, "p".into(), 0) else {
        panic!()
    };
    assert!(
        reg.idle_due(IDLE_TEARDOWN_MS * 3).is_empty(),
        "Creating is never torn down"
    );
    assert!(reg.created(TRAY, instance, 0));
    assert!(
        reg.idle_due(IDLE_TEARDOWN_MS * 3).is_empty(),
        "visible intent with a pending payload is not idle"
    );
}

#[test]
fn teardown_blocks_creation_until_destroyed_then_recreates_cleanly() {
    let mut reg = registry();
    let old = hidden_flyout(&mut reg, AUDIO, 0);
    assert!(reg.begin_teardown(AUDIO, old, IDLE_TEARDOWN_MS));
    assert_eq!(
        reg.ensure(AUDIO, IDLE_TEARDOWN_MS + 1),
        EnsureStep::Destroying { instance: old },
        "label still owned by the dying window"
    );
    assert_eq!(
        reg.open(AUDIO, "early".into(), IDLE_TEARDOWN_MS + 1),
        OpenStep::Destroying { instance: old }
    );
    assert!(
        reg.idle_due(IDLE_TEARDOWN_MS * 9).is_empty(),
        "no double teardown"
    );
    assert!(!reg.destroyed(AUDIO, old + 1), "stale destroy ignored");
    assert!(reg.destroyed(AUDIO, old));
    assert!(!reg.query(AUDIO).exists);
    let OpenStep::Create { instance: new } = reg.open(AUDIO, "fresh".into(), IDLE_TEARDOWN_MS + 5)
    else {
        panic!("clean re-create")
    };
    assert!(new > old);
    assert!(reg.created(AUDIO, new, IDLE_TEARDOWN_MS + 6));
    assert_eq!(
        reg.ready(AUDIO, new, IDLE_TEARDOWN_MS + 7),
        ReadyStep::Ready {
            pending: Some("fresh".to_owned())
        },
        "no payload from the old life"
    );
}

#[test]
fn teardown_with_a_stale_instance_is_refused() {
    let mut reg = registry();
    let old = hidden_flyout(&mut reg, CALENDAR, 0);
    assert!(reg.destroyed(CALENDAR, old));
    let new = hidden_flyout(&mut reg, CALENDAR, 1);
    assert!(
        !reg.begin_teardown(CALENDAR, old, IDLE_TEARDOWN_MS * 2),
        "timer of the previous window cannot kill the new one"
    );
    assert!(reg.begin_teardown(CALENDAR, new, 1 + IDLE_TEARDOWN_MS));
}

// ---------------------------------------------------------------- destroy from any cause

#[test]
fn external_destroy_in_any_phase_resets_the_slot_and_drops_pending() {
    let mut reg = registry();
    // Creating
    let EnsureStep::Create { instance } = reg.ensure(AUDIO, 0) else {
        panic!()
    };
    assert!(reg.destroyed(AUDIO, instance));
    // AwaitingReady with pending
    let OpenStep::Create { instance } = reg.open(AUDIO, "p".into(), 1) else {
        panic!()
    };
    assert!(reg.created(AUDIO, instance, 1));
    assert!(reg.destroyed(AUDIO, instance));
    // Ready
    let ready = boot(&mut reg, AUDIO, 2);
    assert!(reg.destroyed(AUDIO, ready));
    let EnsureStep::Create { instance: last } = reg.ensure(AUDIO, 3) else {
        panic!("absent again")
    };
    assert!(last > ready);
    assert!(reg.created(AUDIO, last, 3));
    assert_eq!(
        reg.ready(AUDIO, last, 4),
        ReadyStep::Ready { pending: None },
        "nothing leaked from earlier lives"
    );
}

#[test]
fn a_late_destroyed_event_of_an_old_window_cannot_reset_the_new_one() {
    let mut reg = registry();
    let old = boot(&mut reg, TRAY, 0);
    assert!(reg.destroyed(TRAY, old));
    let new = boot(&mut reg, TRAY, 1);
    assert!(!reg.destroyed(TRAY, old), "stale");
    assert_eq!(reg.query(TRAY).instance, Some(new));
    assert!(reg.query(TRAY).exists);
}

// ---------------------------------------------------------------- first open of each lazy surface

#[derive(Debug, PartialEq, Eq, Clone)]
enum OpenRequest {
    /// `audio-panel:open`, `quick-launch-panel:open`, `task-gallery:open`, `tray-panel:open`, ...
    Plain,
    /// `command-panel:notification-target` (quick command notification click).
    NotificationTarget(String),
    /// `process-manager:open` with a PID focus request.
    Pid(u32),
    /// `terminal-panel:open` / `stack-popup:open` carry a directory.
    Folder(String),
    /// `task-preview:update` carries the hovered window.
    Preview(u64),
}

#[test]
fn every_lazy_surface_keeps_its_first_open_payload_until_the_renderer_is_ready() {
    let payloads: Vec<(&str, OpenRequest)> = vec![
        (AUDIO, OpenRequest::Plain),
        (CALENDAR, OpenRequest::Plain),
        (NOTIFICATIONS, OpenRequest::Plain),
        (ISLAND, OpenRequest::Plain),
        (NETWORK_CARD, OpenRequest::Plain),
        (COMMAND, OpenRequest::NotificationTarget("run-42".into())),
        (SETTINGS, OpenRequest::Plain),
        (PROCESS, OpenRequest::Pid(4242)),
        (TERMINAL, OpenRequest::Folder("C:/work".into())),
        (STACK, OpenRequest::Folder("C:/work/stack".into())),
        (QUICK_LAUNCH, OpenRequest::Plain),
        (GALLERY, OpenRequest::Plain),
        (PREVIEW, OpenRequest::Preview(0xBEEF)),
        (TRAY, OpenRequest::Plain),
        (HISTORY, OpenRequest::Plain),
        (CONTEXT_MENU, OpenRequest::Plain),
        (SPEECH_INDICATOR, OpenRequest::Plain),
        (QUICK_COMMAND_NOTIFICATION, OpenRequest::Plain),
    ];
    assert_eq!(
        payloads.len(),
        LAZY_LABELS.len(),
        "table covers every lazy label"
    );
    let mut reg: Registry<OpenRequest> = Registry::new(Config::DEFAULT);
    let mut instances = Vec::new();
    for (label, payload) in &payloads {
        let OpenStep::Create { instance } = reg.open(label, payload.clone(), 0) else {
            panic!("{label}")
        };
        assert!(reg.created(label, instance, 1), "{label}");
        instances.push(instance);
    }
    // Labels are independent: interleaved readiness delivers each label its own payload exactly once.
    for ((label, payload), instance) in payloads.iter().zip(&instances).rev() {
        assert_eq!(
            reg.ready(label, *instance, 10),
            ReadyStep::Ready {
                pending: Some(payload.clone())
            },
            "{label}"
        );
        assert_eq!(
            reg.ready(label, *instance, 11),
            ReadyStep::Duplicate,
            "{label}"
        );
    }
}

#[test]
fn notification_target_and_pid_requests_arriving_during_creation_resolve_to_the_latest() {
    let mut reg: Registry<OpenRequest> = Registry::new(Config::DEFAULT);
    let OpenStep::Create { instance } =
        reg.open(COMMAND, OpenRequest::NotificationTarget("a".into()), 0)
    else {
        panic!()
    };
    assert!(matches!(
        reg.open(COMMAND, OpenRequest::NotificationTarget("b".into()), 1),
        OpenStep::Queued { superseded: Some(OpenRequest::NotificationTarget(ref old)), .. } if old == "a"
    ));
    assert!(reg.created(COMMAND, instance, 2));
    assert_eq!(
        reg.ready(COMMAND, instance, 3),
        ReadyStep::Ready {
            pending: Some(OpenRequest::NotificationTarget("b".into()))
        }
    );
    let OpenStep::Create { instance: pm } = reg.open(PROCESS, OpenRequest::Pid(1), 0) else {
        panic!()
    };
    assert!(matches!(
        reg.open(PROCESS, OpenRequest::Pid(2), 0),
        OpenStep::Queued { .. }
    ));
    assert!(reg.created(PROCESS, pm, 1));
    assert_eq!(
        reg.ready(PROCESS, pm, 2),
        ReadyStep::Ready {
            pending: Some(OpenRequest::Pid(2))
        }
    );
}

#[test]
fn instance_ids_are_never_reused_across_labels_or_lives() {
    let mut reg = registry();
    let mut seen = BTreeSet::new();
    for round in 0..3u64 {
        for label in LAZY_LABELS {
            let instance = boot(&mut reg, label, round);
            assert!(seen.insert(instance), "{label} reused instance {instance}");
            assert!(reg.destroyed(label, instance));
        }
    }
    assert_eq!(seen.len(), LAZY_LABELS.len() * 3);
}

// ---------------------------------------------------------------- show/hide ordering (arrival tickets)

#[test]
fn a_hide_arriving_after_a_show_cancels_that_show_before_its_body_starts() {
    let mut reg = registry();
    reg.note_show_arrival(AUDIO);
    assert!(reg.has_unstarted_show(AUDIO));
    reg.hide(AUDIO, 1);
    assert!(
        !reg.has_unstarted_show(AUDIO),
        "the hide cleared every ticket that arrived before it"
    );
    assert!(
        !reg.claim_show(AUDIO),
        "the overtaken show body must not open anything"
    );
}

#[test]
fn a_show_arriving_after_a_hide_keeps_its_ticket() {
    let mut reg = registry();
    reg.hide(AUDIO, 0);
    reg.note_show_arrival(AUDIO);
    assert!(reg.claim_show(AUDIO));
    assert!(!reg.claim_show(AUDIO), "one ticket, one body");
}

#[test]
fn tickets_are_per_label_and_bounded() {
    let mut reg = registry();
    for _ in 0..1000 {
        reg.note_show_arrival(AUDIO);
    }
    reg.note_show_arrival(TRAY);
    reg.hide(TRAY, 0);
    assert!(
        reg.has_unstarted_show(AUDIO),
        "a hide of another label does not clear this one"
    );
    let claimed = (0..1000).take_while(|_| reg.claim_show(AUDIO)).count();
    assert!(claimed > 0 && claimed <= 64, "bounded leak, got {claimed}");
    reg.note_show_arrival("not-lazy");
    assert!(!reg.claim_show("not-lazy"));
}

#[test]
fn every_hide_bumps_the_generation_even_with_no_window() {
    let mut reg = registry();
    let before = reg.generation(AUDIO);
    reg.hide(AUDIO, 0);
    assert!(reg.generation(AUDIO) > before);
    assert_eq!(reg.generation("not-lazy"), 0);
}

#[test]
fn a_job_taken_by_ready_is_cancelled_by_a_hide_before_its_ui_turn() {
    let mut reg = registry();
    let OpenStep::Create { instance } = reg.open(AUDIO, "p".into(), 0) else {
        panic!()
    };
    let generation = reg.generation(AUDIO);
    assert!(reg.open_is_current(AUDIO, generation));
    assert!(reg.created(AUDIO, instance, 1));
    let ReadyStep::Ready { pending: Some(job) } = reg.ready(AUDIO, instance, 2) else {
        panic!("pending job")
    };
    // Ready took the job; the hide lands before the UI thread runs it.
    reg.hide(AUDIO, 3);
    assert!(
        !reg.open_is_current(AUDIO, generation),
        "the taken job must be cancelled by the hide"
    );
    drop(job);
    // A newer open after the hide is current under the new generation.
    assert!(matches!(
        reg.open(AUDIO, "again".into(), 4),
        OpenStep::Deliver { .. }
    ));
    assert!(reg.open_is_current(AUDIO, reg.generation(AUDIO)));
}

#[test]
fn a_failed_open_ends_its_own_intent_but_never_a_newer_one() {
    let mut reg = registry();
    let instance = boot(&mut reg, SETTINGS, 0);
    let OpenStep::Deliver { .. } = reg.open(SETTINGS, "first".into(), 1) else {
        panic!()
    };
    let generation = reg.generation(SETTINGS);
    assert!(reg.query(SETTINGS).visible);
    reg.open_failed(SETTINGS, generation, 2);
    assert!(
        !reg.query(SETTINGS).visible,
        "a toggle after a failed open must open, not hide"
    );
    assert!(!reg.open_is_current(SETTINGS, generation));
    // A hide replaced the intent: a late failure report changes nothing.
    let OpenStep::Deliver { .. } = reg.open(SETTINGS, "second".into(), 3) else {
        panic!()
    };
    reg.hide(SETTINGS, 4);
    reg.open_failed(SETTINGS, generation, 5);
    assert!(!reg.query(SETTINGS).visible);
    // A failure of an older generation never ends a newer visible intent.
    let OpenStep::Deliver { .. } = reg.open(SETTINGS, "third".into(), 6) else {
        panic!()
    };
    reg.open_failed(SETTINGS, generation, 7);
    assert!(reg.query(SETTINGS).visible);
    assert_eq!(reg.query(SETTINGS).instance, Some(instance));
}

#[test]
fn a_teardown_veto_only_restarts_the_idle_clock() {
    let mut reg = registry();
    boot(&mut reg, AUDIO, 0);
    let OpenStep::Deliver { .. } = reg.open(AUDIO, "p".into(), 1) else {
        panic!()
    };
    reg.hide(AUDIO, 2);
    let generation = reg.generation(AUDIO);
    reg.note_show_arrival(AUDIO);
    reg.touch(AUDIO, IDLE_TEARDOWN_MS);
    assert_eq!(reg.generation(AUDIO), generation, "a veto is not a hide");
    assert!(
        reg.has_unstarted_show(AUDIO),
        "a veto must not clear show tickets"
    );
    assert!(
        reg.idle_due(IDLE_TEARDOWN_MS * 2 - 1).is_empty(),
        "clock restarted at the veto"
    );
    assert_eq!(reg.idle_due(IDLE_TEARDOWN_MS * 2).len(), 1);
    // An open that arrived meanwhile is not cancelled by a veto.
    let OpenStep::Deliver { .. } = reg.open(AUDIO, "q".into(), IDLE_TEARDOWN_MS * 2) else {
        panic!()
    };
    reg.touch(AUDIO, IDLE_TEARDOWN_MS * 3);
    assert!(reg.query(AUDIO).visible);
}

#[test]
fn a_destroy_that_cannot_be_requested_reverts_the_teardown() {
    let mut reg = registry();
    let instance = boot(&mut reg, AUDIO, 0);
    let OpenStep::Deliver { .. } = reg.open(AUDIO, "p".into(), 1) else {
        panic!()
    };
    reg.hide(AUDIO, 2);
    assert!(reg.begin_teardown(AUDIO, instance, 2 + IDLE_TEARDOWN_MS));
    assert!(reg.is_destroying(AUDIO));
    assert!(
        !reg.abort_teardown(AUDIO, instance + 1, 5),
        "stale instance"
    );
    assert!(!reg.abort_teardown(TRAY, instance, 5), "other label");
    assert!(reg.abort_teardown(AUDIO, instance, 10 + IDLE_TEARDOWN_MS));
    assert!(!reg.is_destroying(AUDIO));
    assert!(
        reg.query(AUDIO).ready,
        "the window is alive and still ready"
    );
    assert!(matches!(reg.ensure(AUDIO, 0), EnsureStep::Exists { .. }));
    assert!(
        !reg.abort_teardown(AUDIO, instance, 11),
        "only a Destroying slot reverts"
    );
    assert!(
        reg.idle_due(10 + IDLE_TEARDOWN_MS * 2 - 1).is_empty(),
        "idle clock restarted"
    );
    assert_eq!(reg.idle_due(10 + IDLE_TEARDOWN_MS * 2).len(), 1);
}

// ---------------------------------------------------------------- prewarm (menu open latency, fix #2)

const PREWARMABLE: [&str; 4] = [AUDIO, CALENDAR, TRAY, QUICK_LAUNCH];

#[test]
fn a_prepared_ready_window_delivers_an_open_at_once_and_leaves_nothing_for_the_fallback() {
    for label in PREWARMABLE {
        let mut reg = registry();
        let instance = boot(&mut reg, label, 0);
        assert!(!reg.query(label).visible, "{label}: prepare never opens");
        assert!(matches!(
            reg.open(label, "now".into(), 5),
            OpenStep::Deliver { instance: delivered, .. } if delivered == instance
        ));
        assert!(
            reg.fallback_due_open(5 + Config::DEFAULT.ready_fallback_ms * 10)
                .is_empty(),
            "{label}: nothing pending, so the ready fallback has nothing to run"
        );
    }
}

#[test]
fn ensure_on_a_building_or_existing_window_never_starts_a_second_build_and_keeps_the_idle_clock() {
    for label in PREWARMABLE {
        let mut reg = registry();
        let EnsureStep::Create { instance } = reg.ensure(label, 0) else {
            panic!()
        };
        assert_eq!(
            reg.ensure(label, 1),
            EnsureStep::InFlight { instance },
            "{label}: building"
        );
        assert!(reg.created(label, instance, 2));
        assert_eq!(
            reg.ensure(label, 3),
            EnsureStep::Exists { instance },
            "{label}: awaiting ready"
        );
        assert!(matches!(
            reg.ready(label, instance, 4),
            ReadyStep::Ready { pending: None }
        ));
        // A hover long after the build must not push the teardown out: aged from creation (t = 2).
        assert_eq!(
            reg.ensure(label, IDLE_TEARDOWN_MS),
            EnsureStep::Exists { instance }
        );
        assert_eq!(
            reg.idle_due(2 + IDLE_TEARDOWN_MS),
            vec![(label, instance)],
            "{label}"
        );
        assert!(reg.idle_due(1 + IDLE_TEARDOWN_MS).is_empty());
    }
}

#[test]
fn ensure_during_exit_is_refused_for_every_prewarmable_panel() {
    let mut reg = registry();
    reg.begin_exit();
    for label in PREWARMABLE {
        assert_eq!(
            reg.ensure(label, 1),
            EnsureStep::Refused(Refusal::Exiting),
            "{label}"
        );
        assert!(!reg.query(label).exists);
    }
}
