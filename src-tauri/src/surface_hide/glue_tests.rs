//! Mock-runtime tests of the closing-motion glue (`surface_hide/mod.rs`).
//!
//! The stock tauri mock window reports `is_visible() == true` always and its `hide()` is a no-op, so
//! the native hide cannot be observed directly. The observable proxy is the caller's `finish` tail: the
//! module runs it strictly after a successful native hide and never otherwise, so "the tail ran" means
//! "the window was hidden", and "the tail did not run" means "the window stayed up". Events are recorded
//! with `listen_any`. Real DWM/WebView2 behaviour is not covered here (no live shell smoke).
use super::*;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc, Mutex,
};
use std::time::{Duration, Instant};
use tauri::{
    test::{mock_builder, mock_context, noop_assets, MockRuntime},
    AppHandle, Listener, Manager, WebviewWindowBuilder,
};

const AUDIO: &str = "audio-panel";
const SETTINGS: &str = "settings-panel";
const TIMEOUT_MS: u64 = 120;

fn app() -> tauri::App<MockRuntime> {
    let app = mock_builder()
        .build(mock_context(noop_assets()))
        .expect("mock app");
    install(
        app.handle(),
        Config {
            ack_timeout_ms: TIMEOUT_MS,
        },
    );
    app
}

fn shown(app: &tauri::App<MockRuntime>, label: &str) -> tauri::WebviewWindow<MockRuntime> {
    let window = WebviewWindowBuilder::new(app, label, Default::default())
        .build()
        .expect("window");
    window.show().expect("show");
    window
}

fn wait_until(what: &str, mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !condition() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[derive(Clone, Default)]
struct Ledger(Arc<Mutex<Vec<String>>>);

impl Ledger {
    fn push(&self, entry: impl Into<String>) {
        self.0.lock().expect("ledger").push(entry.into());
    }
    fn entries(&self) -> Vec<String> {
        self.0.lock().expect("ledger").clone()
    }
    fn nonce_of(&self, event: &str) -> Option<u64> {
        self.entries()
            .iter()
            .find_map(|entry| entry.strip_prefix(&format!("{event}:"))?.parse().ok())
    }
    fn count_of(&self, prefix: &str) -> usize {
        self.entries()
            .iter()
            .filter(|entry| entry.starts_with(prefix))
            .count()
    }
    /// Tails that ran, i.e. native hides that succeeded.
    fn finished(&self) -> usize {
        self.count_of("finish")
    }
    fn dismissals(&self) -> usize {
        self.count_of("dismissed")
    }
    fn shown(&self) -> usize {
        self.count_of(&format!("{SHOWN_EVENT}:"))
    }
}

fn record_events(app: &tauri::App<MockRuntime>) -> Ledger {
    let ledger = Ledger::default();
    for event in [CLOSING_EVENT, CLOSING_CANCELLED_EVENT, SHOWN_EVENT] {
        let sink = ledger.clone();
        app.listen_any(event, move |payload| {
            let nonce = serde_json::from_str::<serde_json::Value>(payload.payload())
                .ok()
                .and_then(|value| value.get("nonce")?.as_u64())
                .unwrap_or(0);
            sink.push(format!("{event}:{nonce}"));
        });
    }
    ledger
}

/// A tail that records itself (after the native hide) under `name`.
fn tail(ledger: &Ledger, name: &str) -> impl FnOnce(&AppHandle<MockRuntime>) + Send + 'static {
    let (ledger, name) = (ledger.clone(), name.to_owned());
    move |_| ledger.push(format!("finish:{name}"))
}

/// An `on_dismissed` that records itself: it must run exactly once, synchronously, at the request.
fn dismissed(ledger: &Ledger, name: &str) -> impl FnOnce(&AppHandle<MockRuntime>) + 'static {
    let (ledger, name) = (ledger.clone(), name.to_owned());
    move |_| ledger.push(format!("dismissed:{name}"))
}

fn settle(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

#[test]
fn animated_hide_emits_closing_and_hides_only_on_ack() {
    let app = app();
    let _window = shown(&app, AUDIO);
    let ledger = record_events(&app);
    request_hide(
        app.handle(),
        AUDIO,
        Reason::Escape,
        dismissed(&ledger, "a"),
        tail(&ledger, "a"),
    );

    wait_until("closing event", || ledger.nonce_of(CLOSING_EVENT).is_some());
    settle(30);
    assert_eq!(ledger.finished(), 0, "the native hide waits for the ack");

    let nonce = ledger.nonce_of(CLOSING_EVENT).expect("nonce");
    closed_ack(app.handle(), AUDIO, nonce);
    wait_until("hidden", || ledger.finished() == 1);
    settle(40);
    assert_eq!(ledger.finished(), 1, "the tail runs exactly once");
}

#[test]
fn without_an_ack_the_window_hides_at_the_timeout_once() {
    let app = app();
    let _window = shown(&app, AUDIO);
    let ledger = record_events(&app);
    let started = Instant::now();
    request_hide(
        app.handle(),
        AUDIO,
        Reason::CloseButton,
        dismissed(&ledger, "a"),
        tail(&ledger, "a"),
    );
    settle(TIMEOUT_MS / 2);
    assert_eq!(ledger.finished(), 0, "not before the deadline");
    wait_until("timeout hide", || ledger.finished() == 1);
    assert!(started.elapsed() >= Duration::from_millis(TIMEOUT_MS - 10));
    settle(60);
    assert_eq!(ledger.finished(), 1);
}

#[test]
fn a_late_ack_after_the_timeout_does_not_hide_twice() {
    let app = app();
    let _window = shown(&app, AUDIO);
    let ledger = record_events(&app);
    request_hide(
        app.handle(),
        AUDIO,
        Reason::Escape,
        dismissed(&ledger, "a"),
        tail(&ledger, "a"),
    );
    wait_until("timeout hide", || ledger.finished() == 1);
    let nonce = ledger.nonce_of(CLOSING_EVENT).expect("nonce");
    closed_ack(app.handle(), AUDIO, nonce);
    settle(60);
    assert_eq!(ledger.finished(), 1);
}

#[test]
fn joined_requests_share_one_closing_and_all_tails_run_after_one_hide() {
    let app = app();
    let _window = shown(&app, AUDIO);
    let ledger = record_events(&app);
    request_hide(
        app.handle(),
        AUDIO,
        Reason::FocusLoss,
        dismissed(&ledger, "first"),
        tail(&ledger, "first"),
    );
    request_hide(
        app.handle(),
        AUDIO,
        Reason::Escape,
        dismissed(&ledger, "second"),
        tail(&ledger, "second"),
    );
    wait_until("closing event", || ledger.nonce_of(CLOSING_EVENT).is_some());
    settle(20);
    assert_eq!(
        ledger.count_of(&format!("{CLOSING_EVENT}:")),
        1,
        "one closing, one event"
    );
    let nonce = ledger.nonce_of(CLOSING_EVENT).expect("nonce");
    closed_ack(app.handle(), AUDIO, nonce);
    wait_until("both tails", || ledger.finished() == 2);
    let entries = ledger.entries();
    let first = entries
        .iter()
        .position(|e| e == "finish:first")
        .expect("first");
    let second = entries
        .iter()
        .position(|e| e == "finish:second")
        .expect("second");
    assert!(first < second, "tails keep arrival order");
}

#[test]
fn a_newer_show_cancels_the_closing_drops_its_tail_and_the_window_stays_open() {
    let app = app();
    let _window = shown(&app, AUDIO);
    let ledger = record_events(&app);
    request_hide(
        app.handle(),
        AUDIO,
        Reason::FocusLoss,
        dismissed(&ledger, "a"),
        tail(&ledger, "a"),
    );
    wait_until("closing event", || ledger.nonce_of(CLOSING_EVENT).is_some());
    let nonce = ledger.nonce_of(CLOSING_EVENT).expect("nonce");

    cancel(app.handle(), AUDIO);
    wait_until("cancel event", || {
        ledger.nonce_of(CLOSING_CANCELLED_EVENT) == Some(nonce)
    });

    closed_ack(app.handle(), AUDIO, nonce);
    settle(TIMEOUT_MS + 80);
    assert_eq!(
        ledger.finished(),
        0,
        "no hide and no closed event for a cancelled closing"
    );
}

#[test]
fn closing_precedes_closing_cancelled_for_the_same_label() {
    let app = app();
    let _window = shown(&app, AUDIO);
    let ledger = record_events(&app);
    request_hide(
        app.handle(),
        AUDIO,
        Reason::FocusLoss,
        dismissed(&ledger, "a"),
        tail(&ledger, "a"),
    );
    cancel(app.handle(), AUDIO);
    wait_until("both events", || {
        ledger.count_of(&format!("{CLOSING_EVENT}:")) == 1
            && ledger.count_of(&format!("{CLOSING_CANCELLED_EVENT}:")) == 1
    });
    let entries = ledger.entries();
    let closing = entries
        .iter()
        .position(|e| e.starts_with(&format!("{CLOSING_EVENT}:")))
        .expect("closing");
    let cancelled = entries
        .iter()
        .position(|e| e.starts_with(&format!("{CLOSING_CANCELLED_EVENT}:")))
        .expect("cancelled");
    assert!(closing < cancelled);
}

#[test]
fn immediate_reasons_hide_synchronously_without_motion() {
    let app = app();
    let _window = shown(&app, AUDIO);
    for reason in [
        Reason::SnippingCapture,
        Reason::SessionLock,
        Reason::Relayout,
        Reason::Activation,
        Reason::SynchronousContract,
    ] {
        let ledger = record_events(&app);
        let calls = Arc::new(AtomicUsize::new(0));
        let counted = calls.clone();
        request_hide(
            app.handle(),
            AUDIO,
            reason,
            |_| {},
            move |_| {
                counted.fetch_add(1, Ordering::SeqCst);
            },
        );
        assert_eq!(
            calls.load(Ordering::SeqCst),
            1,
            "{reason:?} must hide and run its tail before request_hide returns"
        );
        assert!(
            ledger.nonce_of(CLOSING_EVENT).is_none(),
            "{reason:?} emits no closing event"
        );
    }
}

#[test]
fn an_immediate_reason_retires_a_pending_closing_and_runs_both_tails_once() {
    let app = app();
    let _window = shown(&app, AUDIO);
    let ledger = record_events(&app);
    request_hide(
        app.handle(),
        AUDIO,
        Reason::Escape,
        dismissed(&ledger, "animated"),
        tail(&ledger, "animated"),
    );
    wait_until("closing event", || ledger.nonce_of(CLOSING_EVENT).is_some());
    let nonce = ledger.nonce_of(CLOSING_EVENT).expect("nonce");
    request_hide(
        app.handle(),
        AUDIO,
        Reason::SessionLock,
        dismissed(&ledger, "lock"),
        tail(&ledger, "lock"),
    );
    assert_eq!(
        ledger.finished(),
        2,
        "the lock hid at once and carried the pending tail"
    );
    closed_ack(app.handle(), AUDIO, nonce);
    settle(TIMEOUT_MS + 60);
    assert_eq!(
        ledger.finished(),
        2,
        "the retired closing never hides again"
    );
}

#[test]
fn graceful_exit_commits_a_pending_closing_without_waiting_for_the_timeout() {
    let app = app();
    let _window = shown(&app, AUDIO);
    let ledger = record_events(&app);
    request_hide(
        app.handle(),
        AUDIO,
        Reason::Escape,
        dismissed(&ledger, "a"),
        tail(&ledger, "a"),
    );
    wait_until("closing event", || ledger.nonce_of(CLOSING_EVENT).is_some());
    let started = Instant::now();
    begin_exit(app.handle());
    wait_until("exit commit", || ledger.finished() == 1);
    assert!(
        started.elapsed() < Duration::from_millis(TIMEOUT_MS),
        "no wait for the deadline"
    );
}

#[test]
fn a_non_participant_hides_immediately_even_for_an_animated_reason() {
    let app = app();
    let _window = shown(&app, "task-gallery");
    let ledger = record_events(&app);
    request_hide(
        app.handle(),
        "task-gallery",
        Reason::Escape,
        dismissed(&ledger, "a"),
        tail(&ledger, "a"),
    );
    assert_eq!(
        ledger.finished(),
        1,
        "hidden and finished before the call returned"
    );
    assert!(ledger.nonce_of(CLOSING_EVENT).is_none());
}

#[test]
fn an_absent_window_is_already_hidden_and_nothing_is_created() {
    let app = app();
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = calls.clone();
    request_hide(
        app.handle(),
        AUDIO,
        Reason::Escape,
        |_| {},
        move |_| {
            counted.fetch_add(1, Ordering::SeqCst);
        },
    );
    settle(TIMEOUT_MS + 60);
    assert!(
        app.get_webview_window(AUDIO).is_none(),
        "hide never creates a window"
    );
    assert_eq!(calls.load(Ordering::SeqCst), 0, "no window, no closed tail");
}

#[test]
fn an_ack_from_another_window_cannot_hide_this_one() {
    let app = app();
    let _window = shown(&app, AUDIO);
    let _other = shown(&app, SETTINGS);
    let ledger = record_events(&app);
    request_hide(
        app.handle(),
        AUDIO,
        Reason::Escape,
        dismissed(&ledger, "a"),
        tail(&ledger, "a"),
    );
    wait_until("closing event", || ledger.nonce_of(CLOSING_EVENT).is_some());
    let nonce = ledger.nonce_of(CLOSING_EVENT).expect("nonce");
    let started = Instant::now();
    closed_ack(app.handle(), SETTINGS, nonce);
    settle(TIMEOUT_MS / 3);
    assert_eq!(ledger.finished(), 0, "a foreign ack is a stale no-op");
    // The legitimate timeout still hides it, at the original deadline.
    wait_until("timeout hide", || ledger.finished() == 1);
    assert!(started.elapsed() < Duration::from_millis(TIMEOUT_MS + 200));
}

#[test]
fn a_real_hidden_to_shown_change_emits_surface_shown_once() {
    let app = app();
    let _window = shown(&app, AUDIO);
    let ledger = record_events(&app);
    announce_shown(app.handle(), AUDIO, false);
    wait_until("shown event", || ledger.shown() == 1);
    settle(40);
    assert_eq!(ledger.shown(), 1);
}

#[test]
fn re_showing_a_visible_window_emits_nothing() {
    let app = app();
    let _window = shown(&app, AUDIO);
    let ledger = record_events(&app);
    announce_shown(app.handle(), AUDIO, true);
    settle(60);
    assert_eq!(ledger.shown(), 0);
}

#[test]
fn a_non_participant_never_gets_surface_shown() {
    let app = app();
    let _window = shown(&app, "task-gallery");
    let ledger = record_events(&app);
    announce_shown(app.handle(), "task-gallery", false);
    settle(60);
    assert_eq!(ledger.shown(), 0);
}

#[test]
fn a_cancelled_closing_emits_cancelled_but_never_surface_shown() {
    let app = app();
    let _window = shown(&app, AUDIO);
    let ledger = record_events(&app);
    request_hide(
        app.handle(),
        AUDIO,
        Reason::FocusLoss,
        dismissed(&ledger, "a"),
        tail(&ledger, "a"),
    );
    wait_until("closing event", || ledger.nonce_of(CLOSING_EVENT).is_some());
    cancel(app.handle(), AUDIO);
    wait_until("cancel event", || {
        ledger.nonce_of(CLOSING_CANCELLED_EVENT).is_some()
    });
    // The open job re-runs against a window that never hid: it reports was_visible = true.
    announce_shown(app.handle(), AUDIO, true);
    settle(TIMEOUT_MS + 60);
    assert_eq!(ledger.shown(), 0);
}

#[test]
fn hide_then_show_announces_again() {
    let app = app();
    let _window = shown(&app, AUDIO);
    let ledger = record_events(&app);
    request_hide(
        app.handle(),
        AUDIO,
        Reason::SessionLock,
        dismissed(&ledger, "a"),
        tail(&ledger, "a"),
    );
    assert_eq!(ledger.finished(), 1);
    announce_shown(app.handle(), AUDIO, false);
    wait_until("shown event", || ledger.shown() == 1);
}

#[test]
fn on_dismissed_runs_once_at_the_request_before_the_exit_motion_ends() {
    let app = app();
    let _window = shown(&app, AUDIO);
    let ledger = record_events(&app);
    request_hide(
        app.handle(),
        AUDIO,
        Reason::CloseButton,
        dismissed(&ledger, "a"),
        tail(&ledger, "a"),
    );
    assert_eq!(ledger.dismissals(), 1, "logical effect is synchronous");
    assert_eq!(
        ledger.finished(),
        0,
        "only the native hide and its cleanup wait"
    );
    let nonce = {
        wait_until("closing event", || ledger.nonce_of(CLOSING_EVENT).is_some());
        ledger.nonce_of(CLOSING_EVENT).expect("nonce")
    };
    closed_ack(app.handle(), AUDIO, nonce);
    wait_until("hidden", || ledger.finished() == 1);
    settle(40);
    assert_eq!(ledger.dismissals(), 1, "never again after the hide");
}

#[test]
fn a_joined_request_still_runs_its_own_on_dismissed_synchronously() {
    let app = app();
    let _window = shown(&app, AUDIO);
    let ledger = record_events(&app);
    request_hide(
        app.handle(),
        AUDIO,
        Reason::FocusLoss,
        dismissed(&ledger, "first"),
        tail(&ledger, "first"),
    );
    request_hide(
        app.handle(),
        AUDIO,
        Reason::Escape,
        dismissed(&ledger, "second"),
        tail(&ledger, "second"),
    );
    assert_eq!(ledger.dismissals(), 2);
}

#[test]
fn a_cancelled_closing_keeps_on_dismissed_but_drops_after_hide() {
    let app = app();
    let _window = shown(&app, AUDIO);
    let ledger = record_events(&app);
    request_hide(
        app.handle(),
        AUDIO,
        Reason::FocusLoss,
        dismissed(&ledger, "a"),
        tail(&ledger, "a"),
    );
    wait_until("closing event", || ledger.nonce_of(CLOSING_EVENT).is_some());
    cancel(app.handle(), AUDIO);
    settle(TIMEOUT_MS + 60);
    assert_eq!(ledger.dismissals(), 1);
    assert_eq!(
        ledger.finished(),
        0,
        "a newer show supersedes the pending cleanup"
    );
}

#[test]
fn immediate_order_is_hide_then_on_dismissed_then_after_hide() {
    let app = app();
    let _window = shown(&app, AUDIO);
    let ledger = record_events(&app);
    request_hide(
        app.handle(),
        AUDIO,
        Reason::SessionLock,
        dismissed(&ledger, "a"),
        tail(&ledger, "a"),
    );
    let entries: Vec<_> = ledger
        .entries()
        .into_iter()
        .filter(|e| e.contains(":a"))
        .collect();
    assert_eq!(
        entries,
        vec!["dismissed:a".to_owned(), "finish:a".to_owned()]
    );
}

#[test]
fn an_absent_window_still_runs_on_dismissed_and_never_after_hide() {
    let app = app();
    let ledger = record_events(&app);
    request_hide(
        app.handle(),
        AUDIO,
        Reason::Escape,
        dismissed(&ledger, "a"),
        tail(&ledger, "a"),
    );
    assert_eq!(ledger.dismissals(), 1);
    settle(TIMEOUT_MS + 60);
    assert_eq!(ledger.finished(), 0);
}

#[test]
fn destroying_a_closing_window_runs_its_after_hide() {
    let app = app();
    let _window = shown(&app, AUDIO);
    let ledger = record_events(&app);
    request_hide(
        app.handle(),
        AUDIO,
        Reason::Escape,
        dismissed(&ledger, "a"),
        tail(&ledger, "a"),
    );
    wait_until("closing event", || ledger.nonce_of(CLOSING_EVENT).is_some());
    window_destroyed(app.handle(), AUDIO);
    assert_eq!(
        ledger.finished(),
        1,
        "nobody will hide a window that is gone"
    );
    settle(TIMEOUT_MS + 60);
    assert_eq!(ledger.finished(), 1);
}

#[test]
fn snipping_settle_commits_a_pending_closing_without_waiting() {
    let app = app();
    let _window = shown(&app, AUDIO);
    let ledger = record_events(&app);
    request_hide(
        app.handle(),
        AUDIO,
        Reason::Escape,
        dismissed(&ledger, "a"),
        tail(&ledger, "a"),
    );
    wait_until("closing event", || ledger.nonce_of(CLOSING_EVENT).is_some());
    let started = Instant::now();
    settle_for_snipping(&app);
    assert_eq!(ledger.finished(), 1);
    assert!(
        started.elapsed() < Duration::from_millis(TIMEOUT_MS),
        "no wait for the deadline"
    );
}

fn settle_for_snipping(app: &tauri::App<MockRuntime>) {
    super::settle(app.handle(), Reason::SnippingCapture);
}

// ------------------------------------------------------------- reopen refusal (fix #3, DISMISS-01 backstop)
//
// Required glue API in `surface_hide/mod.rs`:
//   `pub(crate) fn refuse_show<R: Runtime>(app: &AppHandle<R>, label: &str) -> bool`
// true when the label's last `Reason::FocusLoss` dismissal (recorded by `request_hide`, through the policy's
// `Machine::refuse_show`) was less than `policy::REOPEN_REFUSAL_MS` (300) ago. The show commands of the seven
// transient flyouts call it first and, when it is true, show nothing and re-emit their closed event.

#[test]
fn a_focus_loss_dismissal_refuses_a_show_for_300ms_then_allows_it_again() {
    let app = app();
    let _window = shown(&app, AUDIO);
    let ledger = record_events(&app);
    assert!(!refuse_show(app.handle(), AUDIO), "nothing dismissed yet");
    request_hide(
        app.handle(),
        AUDIO,
        Reason::FocusLoss,
        dismissed(&ledger, "a"),
        tail(&ledger, "a"),
    );
    assert!(refuse_show(app.handle(), AUDIO), "the click that follows the blur is refused");
    settle(policy::REOPEN_REFUSAL_MS + 80);
    assert!(!refuse_show(app.handle(), AUDIO), "a deliberate later open is allowed");
}

#[test]
fn the_refusal_is_per_label() {
    let app = app();
    let _window = shown(&app, AUDIO);
    let ledger = record_events(&app);
    request_hide(
        app.handle(),
        AUDIO,
        Reason::FocusLoss,
        dismissed(&ledger, "a"),
        tail(&ledger, "a"),
    );
    assert!(refuse_show(app.handle(), AUDIO));
    assert!(!refuse_show(app.handle(), "calendar-panel"));
    assert!(!refuse_show(app.handle(), SETTINGS));
}

#[test]
fn only_a_focus_loss_dismissal_refuses_a_show() {
    for reason in [
        Reason::Escape,
        Reason::CloseButton,
        Reason::ToggleOff,
        Reason::Activation,
        Reason::SynchronousContract,
    ] {
        let app = app();
        let _window = shown(&app, AUDIO);
        let ledger = record_events(&app);
        request_hide(
            app.handle(),
            AUDIO,
            reason,
            dismissed(&ledger, "a"),
            tail(&ledger, "a"),
        );
        assert!(
            !refuse_show(app.handle(), AUDIO),
            "{reason:?} must never refuse a reopen"
        );
    }
}

#[test]
fn a_harness_without_the_module_never_refuses() {
    let app = mock_builder()
        .build(mock_context(noop_assets()))
        .expect("mock app");
    assert!(!refuse_show(app.handle(), AUDIO));
}

#[test]
fn a_blur_request_for_a_window_that_does_not_exist_never_arms_the_refusal() {
    let app = app();
    let ledger = record_events(&app);
    request_hide(
        app.handle(),
        AUDIO,
        Reason::FocusLoss,
        dismissed(&ledger, "a"),
        tail(&ledger, "a"),
    );
    assert!(!refuse_show(app.handle(), AUDIO));
}
