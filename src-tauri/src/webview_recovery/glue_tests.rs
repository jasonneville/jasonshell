//! WIN-24 glue tests (RED until implemented): failure -> action -> effect, driven without real COM or a real
//! WebView2 crash. The fixer adds to `webview_recovery/mod.rs`:
//!
//! ```ignore
//! #[cfg(test)]
//! mod glue_tests;
//! ```
//!
//! # Seam contract (all `pub(crate)` in `webview_recovery/mod.rs`; `policy`/`history` are its child modules)
//!
//! ```text
//! pub(crate) trait Host: Send + Sync + 'static {
//!     fn now_ms(&self) -> u64;                       // monotonic ms for the policy clock
//!     fn exit_begun(&self) -> bool;                  // any exit accepted (graceful_exit::is_exit_accepted)
//!     fn instance(&self, label: &str) -> Option<u64>;// live window instance token for `label` (None = gone)
//!     /// Runs `job` after `delay_ms` on ANOTHER thread/turn. MUST NOT run `job` before returning.
//!     fn run_later(&self, delay_ms: u64, job: Box<dyn FnOnce() + Send + 'static>);
//!     fn reload(&self, label: &str);                 // production hops to the UI thread inside
//!     fn cancel_snip(&self, label: &str);            // production: existing snip cancellation entry point
//!     /// May the shell relaunch? File I/O + durable history record. Asked ONLY from the debounced browser-exit
//!     /// job on the worker, never inside `on_process_failed`, never when an exit already began, at most once.
//!     fn relaunch_permitted(&self) -> bool;
//!     fn request_exit(&self, relaunch: bool);        // production: graceful_exit::request_exit_for_webview_failure
//! }
//! pub(crate) struct Recoverer { .. }
//! impl Recoverer {
//!     pub(crate) fn new(host: Arc<dyn Host>, recovery: policy::Recovery) -> Arc<Recoverer>;
//!     /// Called from the COM callback: classify + schedule ONLY. Must never call reload/cancel_snip/request_exit
//!     /// inline and must not hold an internal lock while calling any `Host` method.
//!     pub(crate) fn on_process_failed(&self, label: &str, instance: u64, raw_kind: i32);
//!     pub(crate) fn on_loaded(&self, label: &str);   // navigation completed: policy.on_loaded
//!     pub(crate) fn begin_exit(&self);               // policy.begin_exit
//! }
//! /// Free function behind the production `Host::run_later`: delay then run on a spawned thread, never inline.
//! pub(crate) fn spawn_later(delay_ms: u64, job: Box<dyn FnOnce() + Send + 'static>);
//! /// Tauri plugin: `on_webview_ready` attaches ProcessFailed (Windows real runtime only) and bumps the
//! /// per-label instance counter (also on the mock runtime). Registers no command.
//! pub(crate) fn plugin<R: tauri::Runtime>() -> tauri::plugin::TauriPlugin<R>;
//! pub(crate) fn instance_of<R: tauri::Runtime>(app: &tauri::AppHandle<R>, label: &str) -> Option<u64>;
//! ```
//!
//! Browser-exit job order pinned below: `exit_begun()` recheck -> `relaunch_permitted()` -> policy `begin_exit` ->
//! `exit_begun()` recheck (an external exit during the ask wins) -> `request_exit(relaunch)`; no policy lock is
//! held while the host is asked. `Recovery::new()` takes no argument.
//!
//! Job semantics pinned below: a scheduled Reload re-checks (a) exit not begun, (b) `host.instance(label) ==
//! Some(instance)` of the failing window, then calls `host.reload(label)`; in EVERY case (ran or abandoned) it
//! tells the policy `on_reload_done`. Relaunch/ExitOnly: re-check exit not begun, then `request_exit(relaunch)`
//! and mark the policy exit-begun.
use super::*;
use policy::{Action, FailureKind, Recovery};
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc, Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};

const TOP: &str = "top-bar";
const SEARCH: &str = "search-panel";
const OVERLAY: &str = "snip-overlay-9-m0";

const BROWSER: i32 = 0;
const RENDER: i32 = 1;
const UNRESPONSIVE: i32 = 2;
const FRAME: i32 = 3;
const GPU: i32 = 6;

type Job = Box<dyn FnOnce() + Send + 'static>;

#[derive(Default)]
struct FakeHost {
    clock: AtomicUsize,
    exiting: AtomicBool,
    instances: Mutex<HashMap<String, u64>>,
    jobs: Mutex<Vec<(u64, Job)>>,
    calls: Mutex<Vec<String>>,
    /// Re-entrancy probe: invoked inside `request_exit` (no host lock held).
    on_exit: Mutex<Option<Box<dyn Fn() + Send>>>,
    panic_on_reload: AtomicBool,
    relaunch_answer: AtomicBool,
    asked: AtomicUsize,
    /// Every exit-related host call in order ("exit_begun?", "ask", "request:..."), for order assertions.
    trace: Mutex<Vec<String>>,
    /// Runs inside `relaunch_permitted` (no host lock held): re-entrancy probe.
    on_ask: Mutex<Option<Box<dyn Fn() + Send>>>,
    /// Flips `exiting` right after the answer was computed (an external exit during the ask).
    exit_after_ask: AtomicBool,
}

impl FakeHost {
    fn new() -> Arc<FakeHost> {
        let host = Arc::new(FakeHost::default());
        for (label, id) in [(TOP, 1), (SEARCH, 1), (OVERLAY, 1), ("bottom-bar", 1)] {
            host.instances.lock().unwrap().insert(label.into(), id);
        }
        host
    }
    fn set_instance(&self, label: &str, id: Option<u64>) {
        let mut map = self.instances.lock().unwrap();
        match id {
            Some(id) => map.insert(label.into(), id),
            None => map.remove(label),
        };
    }
    fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }
    fn scheduled_delays(&self) -> Vec<u64> {
        self.jobs
            .lock()
            .unwrap()
            .iter()
            .map(|(delay, _)| *delay)
            .collect()
    }
    /// Runs every queued job (and jobs they queue) in order, like the timer thread would.
    fn run_jobs(&self) {
        loop {
            let next = {
                let mut jobs = self.jobs.lock().unwrap();
                if jobs.is_empty() {
                    return;
                }
                jobs.remove(0)
            };
            (next.1)();
        }
    }
}

impl Host for FakeHost {
    fn now_ms(&self) -> u64 {
        self.clock.fetch_add(1, Ordering::SeqCst) as u64
    }
    fn exit_begun(&self) -> bool {
        self.trace.lock().unwrap().push("exit_begun?".into());
        self.exiting.load(Ordering::SeqCst)
    }
    fn relaunch_permitted(&self) -> bool {
        self.asked.fetch_add(1, Ordering::SeqCst);
        self.trace.lock().unwrap().push("ask".into());
        let probe = self.on_ask.lock().unwrap().take();
        if let Some(probe) = probe {
            probe();
        }
        let answer = self.relaunch_answer.load(Ordering::SeqCst);
        if self.exit_after_ask.load(Ordering::SeqCst) {
            self.exiting.store(true, Ordering::SeqCst);
        }
        answer
    }
    fn instance(&self, label: &str) -> Option<u64> {
        self.instances.lock().unwrap().get(label).copied()
    }
    fn run_later(&self, delay_ms: u64, job: Job) {
        self.jobs.lock().unwrap().push((delay_ms, job));
    }
    fn reload(&self, label: &str) {
        if self.panic_on_reload.load(Ordering::SeqCst) {
            panic!("injected reload failure");
        }
        self.calls.lock().unwrap().push(format!("reload:{label}"));
    }
    fn cancel_snip(&self, label: &str) {
        self.calls.lock().unwrap().push(format!("cancel:{label}"));
    }
    fn request_exit(&self, relaunch: bool) {
        self.trace
            .lock()
            .unwrap()
            .push(format!("request:{relaunch}"));
        self.calls.lock().unwrap().push(format!(
            "exit:{}",
            if relaunch { "relaunch" } else { "only" }
        ));
        let probe = self.on_exit.lock().unwrap().take();
        if let Some(probe) = probe {
            probe();
        }
    }
}

fn recoverer(host: &Arc<FakeHost>, relaunch_allowed: bool) -> Arc<Recoverer> {
    host.relaunch_answer
        .store(relaunch_allowed, Ordering::SeqCst);
    Recoverer::new(host.clone(), Recovery::new())
}

// ---------------------------------------------------------------- the COM callback only schedules

#[test]
fn renderer_exit_schedules_a_reload_and_does_nothing_inline() {
    let host = FakeHost::new();
    let recoverer = recoverer(&host, true);
    recoverer.on_process_failed(TOP, 1, RENDER);
    assert!(
        host.calls().is_empty(),
        "callback must not reload inline: {:?}",
        host.calls()
    );
    assert_eq!(host.scheduled_delays(), vec![0]);
    host.run_jobs();
    assert_eq!(host.calls(), vec!["reload:top-bar"]);
}

#[test]
fn escalating_delays_reach_the_scheduler() {
    let host = FakeHost::new();
    let recoverer = recoverer(&host, true);
    let mut seen = Vec::new();
    for _ in 0..3 {
        recoverer.on_process_failed(TOP, 1, RENDER);
        seen.extend(host.scheduled_delays());
        host.run_jobs();
    }
    assert_eq!(seen, vec![0, 500, 2_000]);
    // Fourth within a minute (the policy clock is the host clock): nothing is scheduled at all.
    recoverer.on_process_failed(TOP, 1, RENDER);
    assert!(host.scheduled_delays().is_empty());
}

#[test]
fn self_healing_kinds_schedule_nothing() {
    let host = FakeHost::new();
    let recoverer = recoverer(&host, true);
    for kind in [FRAME, GPU, 4, 5, 7, 8, 99, -1] {
        recoverer.on_process_failed(TOP, 1, kind);
    }
    assert!(host.scheduled_delays().is_empty());
    assert!(host.calls().is_empty());
}

#[test]
fn unresponsive_reloads_only_on_the_third_report() {
    let host = FakeHost::new();
    let recoverer = recoverer(&host, true);
    recoverer.on_process_failed(TOP, 1, UNRESPONSIVE);
    recoverer.on_process_failed(TOP, 1, UNRESPONSIVE);
    host.run_jobs();
    assert!(
        host.calls().is_empty(),
        "a busy renderer must not be reloaded on early reports"
    );
    recoverer.on_process_failed(TOP, 1, UNRESPONSIVE);
    host.run_jobs();
    assert_eq!(host.calls(), vec!["reload:top-bar"]);
}

#[test]
fn navigation_completed_resets_the_unresponsive_count() {
    let host = FakeHost::new();
    let recoverer = recoverer(&host, true);
    recoverer.on_process_failed(TOP, 1, UNRESPONSIVE);
    recoverer.on_process_failed(TOP, 1, UNRESPONSIVE);
    recoverer.on_loaded(TOP);
    recoverer.on_process_failed(TOP, 1, UNRESPONSIVE);
    host.run_jobs();
    assert!(host.calls().is_empty());
}

#[test]
fn repeated_reports_while_a_reload_is_pending_schedule_exactly_one() {
    let host = FakeHost::new();
    let recoverer = recoverer(&host, true);
    for _ in 0..5 {
        recoverer.on_process_failed(TOP, 1, RENDER);
    }
    assert_eq!(host.scheduled_delays().len(), 1);
    host.run_jobs();
    assert_eq!(host.calls(), vec!["reload:top-bar"]);
}

#[test]
fn concurrent_reports_from_many_threads_schedule_exactly_one_reload() {
    let host = FakeHost::new();
    let recoverer = recoverer(&host, true);
    let barrier = Arc::new(std::sync::Barrier::new(8));
    let handles: Vec<_> = (0..8)
        .map(|_| {
            let (recoverer, barrier) = (recoverer.clone(), barrier.clone());
            thread::spawn(move || {
                barrier.wait();
                recoverer.on_process_failed(TOP, 1, RENDER);
            })
        })
        .collect();
    for handle in handles {
        handle.join().unwrap();
    }
    assert_eq!(host.scheduled_delays().len(), 1);
}

// ---------------------------------------------------------------- reload job guards

#[test]
fn reload_is_skipped_when_the_window_was_replaced_and_the_new_window_can_still_recover() {
    let host = FakeHost::new();
    let recoverer = recoverer(&host, true);
    recoverer.on_process_failed(TOP, 1, RENDER);
    host.set_instance(TOP, Some(2)); // the lazy registry rebuilt the window meanwhile
    host.run_jobs();
    assert!(
        host.calls().is_empty(),
        "must never reload a different instance than the one that failed"
    );
    // The abandoned job released single-flight, so the NEW instance's failure is handled.
    recoverer.on_process_failed(TOP, 2, RENDER);
    host.run_jobs();
    assert_eq!(host.calls(), vec!["reload:top-bar"]);
}

#[test]
fn reload_is_skipped_when_the_window_is_gone() {
    let host = FakeHost::new();
    let recoverer = recoverer(&host, true);
    recoverer.on_process_failed(SEARCH, 1, RENDER);
    host.set_instance(SEARCH, None);
    host.run_jobs();
    assert!(host.calls().is_empty());
}

#[test]
fn reload_is_skipped_when_an_exit_begins_before_the_delay_elapses() {
    let host = FakeHost::new();
    let recoverer = recoverer(&host, true);
    recoverer.on_process_failed(TOP, 1, RENDER);
    host.exiting.store(true, Ordering::SeqCst);
    host.run_jobs();
    assert!(host.calls().is_empty());
}

#[test]
fn failure_reports_after_an_external_exit_began_schedule_nothing_and_never_ask_relaunch() {
    let host = FakeHost::new();
    host.exiting.store(true, Ordering::SeqCst);
    let recoverer = recoverer(&host, true);
    recoverer.on_process_failed(TOP, 1, BROWSER);
    recoverer.on_process_failed(TOP, 1, RENDER);
    host.run_jobs();
    assert!(host.scheduled_delays().is_empty());
    assert_eq!(
        host.asked.load(Ordering::SeqCst),
        0,
        "normal/update/installer exit must not touch relaunch history"
    );
}

#[test]
fn session_end_counts_as_an_exit_and_schedules_asks_and_requests_nothing() {
    // The production host's `exit_begun` is also true while the Windows session ends (logoff/shutdown kills the
    // browser process too). Whatever the cause, a host that says "exit begun" gets zero recovery work.
    let host = FakeHost::new();
    host.exiting.store(true, Ordering::SeqCst);
    let recoverer = recoverer(&host, true);
    for kind in [
        BROWSER,
        RENDER,
        UNRESPONSIVE,
        UNRESPONSIVE,
        UNRESPONSIVE,
        GPU,
    ] {
        recoverer.on_process_failed(TOP, 1, kind);
        recoverer.on_process_failed(OVERLAY, 1, kind);
    }
    host.run_jobs();
    assert!(host.scheduled_delays().is_empty());
    assert!(host.calls().is_empty());
    assert_eq!(host.asked.load(Ordering::SeqCst), 0);
}

#[test]
fn session_end_during_the_delay_drops_every_kind_of_scheduled_job() {
    let host = FakeHost::new();
    let recoverer = recoverer(&host, true);
    recoverer.on_process_failed(TOP, 1, RENDER);
    recoverer.on_process_failed(OVERLAY, 1, RENDER);
    recoverer.on_process_failed(SEARCH, 1, BROWSER);
    assert_eq!(host.scheduled_delays().len(), 3);
    host.exiting.store(true, Ordering::SeqCst);
    host.run_jobs();
    assert!(host.calls().is_empty());
    assert_eq!(
        host.asked.load(Ordering::SeqCst),
        0,
        "no history slot is spent"
    );
}

#[test]
fn recoverer_begin_exit_silences_later_failures() {
    let host = FakeHost::new();
    let recoverer = recoverer(&host, true);
    recoverer.begin_exit();
    recoverer.on_process_failed(TOP, 1, RENDER);
    recoverer.on_process_failed(TOP, 1, BROWSER);
    assert!(host.scheduled_delays().is_empty());
}

// ---------------------------------------------------------------- snip windows

#[test]
fn snip_window_failure_cancels_the_snip_and_never_reloads() {
    let host = FakeHost::new();
    let recoverer = recoverer(&host, true);
    recoverer.on_process_failed(OVERLAY, 1, RENDER);
    assert!(host.calls().is_empty());
    host.run_jobs();
    assert_eq!(host.calls(), vec!["cancel:snip-overlay-9-m0"]);
}

#[test]
fn snip_cancel_is_skipped_once_exit_began() {
    let host = FakeHost::new();
    let recoverer = recoverer(&host, true);
    recoverer.on_process_failed(OVERLAY, 1, RENDER);
    host.exiting.store(true, Ordering::SeqCst);
    host.run_jobs();
    assert!(host.calls().is_empty());
}

// ---------------------------------------------------------------- browser process exit

#[test]
fn browser_exit_requests_exactly_one_relaunch_through_the_graceful_exit() {
    let host = FakeHost::new();
    let recoverer = recoverer(&host, true);
    recoverer.on_process_failed(TOP, 1, BROWSER);
    assert!(
        host.calls().is_empty(),
        "never exit inside the COM callback"
    );
    assert_eq!(
        host.asked.load(Ordering::SeqCst),
        0,
        "relaunch file I/O must never run inside the failure event"
    );
    // The other webviews report the same death before the job runs, and after.
    recoverer.on_process_failed(SEARCH, 1, BROWSER);
    recoverer.on_process_failed("bottom-bar", 1, BROWSER);
    host.run_jobs();
    recoverer.on_process_failed(OVERLAY, 1, BROWSER);
    recoverer.on_process_failed(TOP, 1, RENDER);
    host.run_jobs();
    assert_eq!(host.calls(), vec!["exit:relaunch"]);
    assert_eq!(
        host.asked.load(Ordering::SeqCst),
        1,
        "asked exactly once, however many webviews reported"
    );
}

#[test]
fn browser_exit_job_runs_in_the_pinned_order() {
    let host = FakeHost::new();
    let recoverer = recoverer(&host, true);
    recoverer.on_process_failed(TOP, 1, BROWSER);
    host.trace.lock().unwrap().clear();
    host.run_jobs();
    assert_eq!(
        *host.trace.lock().unwrap(),
        vec!["exit_begun?", "ask", "exit_begun?", "request:true"],
        "recheck, ask, (policy marked exiting), recheck, request"
    );
}

#[test]
fn browser_exit_without_relaunch_permission_exits_only() {
    let host = FakeHost::new();
    let recoverer = recoverer(&host, false);
    recoverer.on_process_failed(TOP, 1, BROWSER);
    recoverer.on_process_failed(SEARCH, 1, BROWSER);
    host.run_jobs();
    assert_eq!(host.calls(), vec!["exit:only"]);
    assert_eq!(host.asked.load(Ordering::SeqCst), 1);
}

#[test]
fn an_external_exit_between_the_ask_and_the_request_wins() {
    let host = FakeHost::new();
    let recoverer = recoverer(&host, true);
    recoverer.on_process_failed(TOP, 1, BROWSER);
    host.exit_after_ask.store(true, Ordering::SeqCst); // the user's Exit lands while the history is written
    host.run_jobs();
    assert_eq!(host.asked.load(Ordering::SeqCst), 1);
    assert!(
        host.calls().is_empty(),
        "no request once another exit began"
    );
}

#[test]
fn the_policy_lock_is_not_held_while_the_host_is_asked_about_relaunch() {
    let host = FakeHost::new();
    let recoverer = recoverer(&host, true);
    let reentrant = recoverer.clone();
    *host.on_ask.lock().unwrap() = Some(Box::new(move || {
        // Everything that takes the policy lock, from inside the (slow, I/O) ask.
        reentrant.on_process_failed(SEARCH, 1, RENDER);
        reentrant.on_loaded(SEARCH);
        reentrant.begin_exit();
    }));
    recoverer.on_process_failed(TOP, 1, BROWSER);
    let (tx, rx) = mpsc::channel();
    let worker_host = host.clone();
    thread::spawn(move || {
        worker_host.run_jobs();
        let _ = tx.send(());
    });
    assert!(
        rx.recv_timeout(Duration::from_secs(5)).is_ok(),
        "Recoverer held the policy lock across Host::relaunch_permitted"
    );
}

#[test]
fn browser_exit_job_is_dropped_when_another_exit_got_there_first() {
    let host = FakeHost::new();
    let recoverer = recoverer(&host, true);
    recoverer.on_process_failed(TOP, 1, BROWSER);
    host.exiting.store(true, Ordering::SeqCst); // e.g. the user chose Exit during the debounce
    host.run_jobs();
    assert!(
        host.calls().is_empty(),
        "a relaunch must never race a user/update/installer exit"
    );
}

#[test]
fn request_exit_may_reenter_the_recoverer_without_deadlock() {
    let host = FakeHost::new();
    let recoverer = recoverer(&host, true);
    {
        let reentrant = recoverer.clone();
        *host.on_exit.lock().unwrap() = Some(Box::new(move || {
            reentrant.on_process_failed(SEARCH, 1, BROWSER);
            reentrant.on_process_failed(SEARCH, 1, RENDER);
            reentrant.begin_exit();
        }));
    }
    recoverer.on_process_failed(TOP, 1, BROWSER);
    let (tx, rx) = mpsc::channel();
    let worker_host = host.clone();
    thread::spawn(move || {
        worker_host.run_jobs();
        let _ = tx.send(());
    });
    assert!(
        rx.recv_timeout(Duration::from_secs(5)).is_ok(),
        "Recoverer held its lock while calling the Host"
    );
    assert_eq!(host.calls(), vec!["exit:relaunch"]);
}

#[test]
fn unknown_labels_and_instances_never_panic() {
    let host = FakeHost::new();
    let recoverer = recoverer(&host, true);
    recoverer.on_process_failed("", 0, RENDER);
    recoverer.on_process_failed("no-such-window", u64::MAX, UNRESPONSIVE);
    recoverer.on_loaded("no-such-window");
    host.run_jobs();
    assert!(host.calls().is_empty(), "no such window: nothing to reload");
}

// ---------------------------------------------------------------- spawn_later

#[test]
fn spawn_later_never_runs_inline_and_honors_the_delay() {
    let started = Instant::now();
    let (tx, rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    spawn_later(
        150,
        Box::new(move || {
            // Inline execution would block here forever-ish (nothing releases us until spawn_later returned).
            let released = release_rx.recv_timeout(Duration::from_secs(5)).is_ok();
            let _ = tx.send((released, started.elapsed()));
        }),
    );
    release_tx.send(()).unwrap();
    let (released, elapsed) = rx.recv_timeout(Duration::from_secs(10)).expect("job ran");
    assert!(released, "job ran inline inside spawn_later");
    assert!(
        elapsed >= Duration::from_millis(140),
        "ran after {elapsed:?}, delay was 150 ms"
    );
}

// ---------------------------------------------------------------- single-flight slot and exit debounce

#[test]
fn a_reload_job_that_never_starts_still_releases_single_flight() {
    let host = FakeHost::new();
    let recoverer = recoverer(&host, true);
    recoverer.on_process_failed(TOP, 1, RENDER);
    assert_eq!(host.scheduled_delays(), vec![0]);
    // The scheduler dropped the job unrun (shutdown, thread spawn failure).
    host.jobs.lock().unwrap().clear();
    recoverer.on_process_failed(TOP, 1, RENDER);
    // Not Ignore-d as "still pending", and the abandoned slot cost no extra budget slot beyond the first reload.
    assert_eq!(host.scheduled_delays(), vec![500]);
}

#[test]
fn a_panicking_reload_job_releases_single_flight() {
    let host = FakeHost::new();
    let recoverer = recoverer(&host, true);
    recoverer.on_process_failed(TOP, 1, RENDER);
    host.panic_on_reload.store(true, Ordering::SeqCst);
    let job = host.jobs.lock().unwrap().remove(0).1;
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
    assert!(
        outcome.is_err(),
        "the injected panic must propagate out of the job"
    );
    host.panic_on_reload.store(false, Ordering::SeqCst);
    recoverer.on_process_failed(TOP, 1, RENDER);
    assert_eq!(
        host.scheduled_delays(),
        vec![500],
        "policy lock not poisoned, slot released"
    );
    host.run_jobs();
    assert_eq!(host.calls(), vec!["reload:top-bar"]);
}

#[test]
fn browser_exit_waits_the_debounce_before_asking_for_the_exit() {
    let host = FakeHost::new();
    let recoverer = recoverer(&host, true);
    recoverer.on_process_failed(TOP, 1, BROWSER);
    assert_eq!(host.scheduled_delays(), vec![250]);
    assert_eq!(BROWSER_EXIT_DEBOUNCE_MS, 250);
    // ExitOnly takes the same path.
    let host2 = FakeHost::new();
    let denied = self::recoverer(&host2, false);
    denied.on_process_failed(TOP, 1, BROWSER);
    assert_eq!(host2.scheduled_delays(), vec![250]);
}

#[test]
fn exit_is_marked_begun_before_the_host_is_asked_to_exit() {
    let host = FakeHost::new();
    let recoverer = recoverer(&host, true);
    let probe_host = host.clone();
    let probe = recoverer.clone();
    *host.on_exit.lock().unwrap() = Some(Box::new(move || {
        // Failures reported while the exit is starting must not schedule anything.
        probe.on_process_failed(SEARCH, 1, RENDER);
        probe.on_process_failed(SEARCH, 1, BROWSER);
        assert!(
            probe_host.scheduled_delays().is_empty(),
            "begin_exit must precede request_exit"
        );
    }));
    recoverer.on_process_failed(TOP, 1, BROWSER);
    host.run_jobs();
    assert_eq!(host.calls(), vec!["exit:relaunch"]);
}

// ---------------------------------------------------------------- snip label parsing

#[cfg(windows)]
#[test]
fn snip_labels_yield_their_generation_and_malformed_ones_yield_none() {
    assert_eq!(snip_generation("snip-overlay-7-m0"), Some("7"));
    assert_eq!(snip_generation("snip-overlay-123-m12"), Some("123"));
    assert_eq!(snip_generation("snip-preview-7"), Some("7"));
    // The exact shapes `snipping::native` creates: generation digits, monitor ids `m<digits>`.
    assert_eq!(snip_generation("snip-overlay-7-m0"), Some("7"));
    assert_eq!(snip_generation("snip-overlay-0-m0"), Some("0"));
    assert_eq!(
        snip_generation("snip-preview-18446744073709551615"),
        Some("18446744073709551615")
    );
    for bad in [
        "",
        "top-bar",
        "snip-",
        "snip-overlay-",
        "snip-preview-",
        "snip-overlay-x-m0",
        "snip-overlay--m0",
        "snip-preview-x",
        "snip-preview--1",
        "my-snip-preview-7",
        "SNIP-PREVIEW-7",
        "snip-overlay-7",
        "snip-overlay-7-",
        "snip-overlay-7-m",
        "snip-overlay-7-x0",
        "snip-overlay-7-m0x",
        "snip-overlay-7-m0-1",
        "snip-preview-7x",
        "snip-preview-7-m0",
        "snip-preview-7-",
        "snip-preview- 7",
        "snip-preview-\u{0663}",
        "snip-overlay-\u{0663}-m0",
    ] {
        assert_eq!(snip_generation(bad), None, "{bad:?}");
    }
}

// ---------------------------------------------------------------- session-end flag (process-global)

/// `shell_lifecycle::session_ending()` is process-global and the lifecycle window's own tests send
/// `WM_QUERYENDSESSION` / `WM_ENDSESSION` into the shared test process and never reset it. Asserting its value in
/// this process would depend on test order, so the real lifecycle window is exercised in a CHILD process that runs
/// only this test (`--exact`), where the flag starts false and nothing else touches it.
#[cfg(windows)]
mod session_end_flag {
    use crate::shell_lifecycle::{
        events::{LifecycleEvent, WM_ENDSESSION, WM_QUERYENDSESSION},
        session_ending,
        window::{create, EndSessionLatch},
        worker::Mailbox,
    };
    use std::{
        process::{Command, Stdio},
        time::{Duration, Instant},
    };
    use windows::Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        UI::WindowsAndMessaging::SendMessageW,
    };

    const CHILD_ENV: &str = "JASONSHELL_WVR_SESSION_CHILD";
    const TEST: &str =
        "webview_recovery::glue_tests::session_end_flag::follows_the_lifecycle_window_messages";

    fn send(hwnd: isize, message: u32, wparam: usize) -> isize {
        // SAFETY: synchronous send to our own hidden test window (answered on its own thread).
        unsafe {
            SendMessageW(
                HWND(hwnd as *mut std::ffi::c_void),
                message,
                Some(WPARAM(wparam)),
                Some(LPARAM(0)),
            )
        }
        .0
    }

    fn child_body() {
        assert!(
            !session_ending(),
            "a fresh process is not ending its session"
        );
        let (mailbox, events) = Mailbox::channel();
        let latch = EndSessionLatch::new();
        latch.signal(); // WM_ENDSESSION(TRUE) waits for the worker's restore: release it up front
        let window = create(mailbox, latch).expect("lifecycle window");
        let next = || {
            events
                .recv_timeout(Duration::from_secs(3))
                .expect("lifecycle event")
        };

        assert_eq!(
            send(window.hwnd, WM_QUERYENDSESSION, 0),
            1,
            "never vetoes a shutdown"
        );
        assert!(session_ending(), "QueryEndSession sets the flag");
        assert_eq!(next(), LifecycleEvent::QueryEndSession);

        let started = Instant::now();
        send(window.hwnd, WM_ENDSESSION, 0);
        assert!(
            started.elapsed() < Duration::from_millis(500),
            "cancel does not block"
        );
        assert!(!session_ending(), "EndSessionCancelled clears the flag");
        assert_eq!(next(), LifecycleEvent::EndSessionCancelled);

        send(window.hwnd, WM_QUERYENDSESSION, 0);
        assert!(session_ending());
        assert_eq!(next(), LifecycleEvent::QueryEndSession);
        send(window.hwnd, WM_ENDSESSION, 1);
        assert!(session_ending(), "EndSession(TRUE) keeps/sets the flag");
        assert_eq!(next(), LifecycleEvent::EndSession);
        window.close();
    }

    #[test]
    fn follows_the_lifecycle_window_messages() {
        if std::env::var_os(CHILD_ENV).is_some() {
            child_body();
            return;
        }
        let output = Command::new(std::env::current_exe().expect("test exe"))
            .args([TEST, "--exact", "--nocapture", "--test-threads=1"])
            .env(CHILD_ENV, "1")
            .stdin(Stdio::null())
            .output()
            .expect("spawn isolated child");
        let text = String::from_utf8_lossy(&output.stdout).into_owned()
            + &String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "child failed:\n{text}");
        assert!(
            text.contains("1 passed"),
            "the child must actually run the test:\n{text}"
        );
    }
}

// ---------------------------------------------------------------- Tauri mock runtime

mod mock_runtime {
    use super::super::{instance_of, plugin, Instances, MAX_REMEMBERED_INSTANCES};
    use tauri::{
        test::{mock_builder, mock_context, noop_assets, MockRuntime},
        Manager, WebviewUrl, WebviewWindowBuilder,
    };

    fn app() -> tauri::App<MockRuntime> {
        mock_builder()
            .plugin(plugin())
            .build(mock_context(noop_assets()))
            .expect("mock app with the recovery plugin")
    }

    #[test]
    fn plugin_installs_without_registering_any_command_or_window() {
        let app = app();
        assert!(app.webview_windows().is_empty());
        assert_eq!(instance_of(app.handle(), "top-bar"), None);
    }

    #[test]
    fn every_created_webview_gets_a_unique_instance() {
        let app = app();
        let handle = app.handle();
        let _a = WebviewWindowBuilder::new(&app, "wvr-a", WebviewUrl::default())
            .build()
            .expect("window a");
        let _b = WebviewWindowBuilder::new(&app, "wvr-b", WebviewUrl::default())
            .build()
            .expect("window b");
        let one = instance_of(handle, "wvr-a").expect("instance a");
        let two = instance_of(handle, "wvr-b").expect("instance b");
        assert_ne!(one, two, "instance tokens are unique across labels");
    }

    // A built-but-not-run mock app never dispatches `Destroyed` (its event loop does not iterate), so the manager
    // keeps the label and a window cannot be rebuilt here. The per-label bump is therefore driven through the
    // plugin's own `Instances` seam, exactly what `on_webview_ready` calls for a rebuilt window.
    #[test]
    fn a_rebuilt_label_gets_a_new_instance_and_the_old_token_no_longer_matches() {
        let app = app();
        let handle = app.handle();
        let _window = WebviewWindowBuilder::new(&app, "wvr-a", WebviewUrl::default())
            .build()
            .expect("window");
        let one = instance_of(handle, "wvr-a").expect("instance after creation");
        let instances = app.state::<Instances>();
        let rebuilt = instances.bump(handle, "wvr-a");
        assert_ne!(
            one, rebuilt,
            "a rebuilt window is a different instance (guards stale reloads)"
        );
        assert_eq!(instance_of(handle, "wvr-a"), Some(rebuilt));
        assert_ne!(
            instance_of(handle, "wvr-a"),
            Some(one),
            "the stale token must not match any more"
        );
        let again = instances.bump(handle, "wvr-a");
        assert!(again != rebuilt && again != one, "every rebuild is unique");
    }

    #[test]
    fn remembered_instances_stay_bounded_and_never_forget_a_live_window() {
        let app = app();
        let handle = app.handle();
        let _live = WebviewWindowBuilder::new(&app, "wvr-live", WebviewUrl::default())
            .build()
            .expect("live window");
        let live = instance_of(handle, "wvr-live").expect("live instance");
        let instances = app.state::<Instances>();
        for i in 0..(MAX_REMEMBERED_INSTANCES * 3) {
            instances.bump(handle, &format!("gone-{i}"));
            assert!(
                instances.lock().len() <= MAX_REMEMBERED_INSTANCES + 1,
                "after {i} dead labels"
            );
        }
        assert_eq!(
            instance_of(handle, "wvr-live"),
            Some(live),
            "a live window keeps its token"
        );
    }

    #[test]
    fn unknown_label_has_no_instance() {
        let app = app();
        assert_eq!(instance_of(app.handle(), "never-created"), None);
    }
}
