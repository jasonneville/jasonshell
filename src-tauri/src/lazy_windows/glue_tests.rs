//! Mock-runtime tests of the lazy window registry glue (`lazy_windows.rs`): real `AppHandle`,
//! real windows of the mock runtime, the real timer thread, the real `open`/`hide`/`on_ready`
//! entry points. Only the clock thresholds are shortened (the registry is installed with a
//! test `Config`) and the creation/teardown hooks are test doubles driven through app state.
//!
//! Complements the pure policy tests (`tests/lazy_windows_policy.rs`) and the in-module tests of
//! `lazy_windows.rs`: these pin the glue's concurrency and lifecycle promises.
use super::*;
use crate::ipc::IpcErrorCode;
use crate::shell_windows::{self, LAZY_SPECS};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use tauri::{
    ipc::{CallbackFn, InvokeBody},
    test::{get_ipc_response, mock_builder, mock_context, noop_assets, MockRuntime, INVOKE_KEY},
    webview::InvokeRequest,
};

const AUDIO: &str = "audio-panel";
const TASK_PREVIEW: &str = "task-preview";
const SETTINGS: &str = "settings-panel";
const FALLBACK_MS: u64 = 4_000;
const IDLE_MS: u64 = 250;

/// Per-app doubles for the hooks (the hooks are plain `fn` pointers, so they reach their
/// controls through app state, which also keeps parallel tests independent).
#[derive(Default)]
struct Controls {
    created: AtomicUsize,
    veto_teardown: AtomicBool,
    veto_checks: AtomicUsize,
    /// Creation parks here while the gate is closed (simulates a slow WebView2 build).
    gate: Mutex<bool>,
    gate_opened: Condvar,
    /// The window still counts as on screen for the residency steps (an exit motion in flight).
    shown: AtomicBool,
    /// The next `set_visible(true)` calls that fail (the restore must be re-armed, not forgotten).
    fail_visible: AtomicUsize,
    /// `set_visible(false)` always fails (a controller that refuses to hide).
    fail_hide: AtomicBool,
    /// Controller calls and replays in order: `label:visible(false)`, `label:memory(low)`, ...
    residency_log: Mutex<Vec<String>>,
}

impl Controls {
    fn close_gate(&self) {
        *self.gate.lock().expect("gate") = true;
    }
    fn open_gate(&self) {
        *self.gate.lock().expect("gate") = false;
        self.gate_opened.notify_all();
    }
    fn wait_gate(&self) {
        let mut closed = self.gate.lock().expect("gate");
        while *closed {
            closed = self.gate_opened.wait(closed).expect("gate");
        }
    }
}

impl Controls {
    fn record(&self, entry: String) {
        self.residency_log.lock().expect("log").push(entry);
    }
    fn log(&self) -> Vec<String> {
        self.residency_log.lock().expect("log").clone()
    }
}

/// Residency doubles that record into [`Controls`] instead of touching a controller.
fn recording_residency() -> Residency<MockRuntime> {
    Residency {
        is_shown: |window| {
            window
                .app_handle()
                .state::<Controls>()
                .shown
                .load(Ordering::SeqCst)
        },
        set_visible: |window, visible| {
            let state = window.app_handle().state::<Controls>();
            state.record(format!("{}:visible({visible})", window.label()));
            let failing = visible
                && state
                    .fail_visible
                    .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |left| {
                        left.checked_sub(1)
                    })
                    .is_ok();
            let refusing = !visible && state.fail_hide.load(Ordering::SeqCst);
            if failing || refusing {
                Err("controller refused".into())
            } else {
                Ok(())
            }
        },
        set_memory_low: |window, low| {
            let state = window.app_handle().state::<Controls>();
            let level = if low { "low" } else { "normal" };
            state.record(format!("{}:memory({level})", window.label()));
            Ok(())
        },
    }
}

/// Far enough away that no residency step runs in a test that is not about them.
const NEVER_MS: u64 = u64::MAX / 4;

fn controls(app: &AppHandle<MockRuntime>) -> tauri::State<'_, Controls> {
    app.state::<Controls>()
}

/// Installs the registry like `install`, but with test thresholds.
fn app_with(fallback_ms: u64, idle_ms: u64) -> tauri::App<MockRuntime> {
    app_with_timer(fallback_ms, idle_ms, true)
}

fn app_with_timer(fallback_ms: u64, idle_ms: u64, timer: bool) -> tauri::App<MockRuntime> {
    app_configured(
        policy::Config {
            ready_fallback_ms: fallback_ms,
            idle_teardown_ms: idle_ms,
            invisible_ms: NEVER_MS,
            low_memory_ms: NEVER_MS,
        },
        timer,
    )
}

fn app_configured(config: policy::Config, timer: bool) -> tauri::App<MockRuntime> {
    let app = mock_builder()
        .invoke_handler(ordered(test_commands))
        .build(mock_context(noop_assets()))
        .expect("mock app");
    app.manage(Controls::default());
    let hooks = Hooks {
        after_create: |window: &WebviewWindow<MockRuntime>| {
            let state = window.app_handle().state::<Controls>();
            state.created.fetch_add(1, Ordering::SeqCst);
            state.wait_gate();
            Ok(())
        },
        teardown_blocked: |app: &AppHandle<MockRuntime>, _label: &str| {
            let state = app.state::<Controls>();
            state.veto_checks.fetch_add(1, Ordering::SeqCst);
            state.veto_teardown.load(Ordering::SeqCst)
        },
        page_started: None,
        residency: recording_residency(),
    };
    let shared = Arc::new(Shared {
        registry: Mutex::new(Registry::new(config)),
        timer: Condvar::new(),
        settled: Condvar::new(),
        origin: Instant::now(),
        hooks,
        teardowns: Mutex::new(Vec::new()),
    });
    if timer {
        let timer_app = app.handle().clone();
        let timer_shared = shared.clone();
        std::thread::spawn(move || timer_loop(&timer_app, &timer_shared));
    }
    assert!(app.manage(LazyWindows(shared)));
    app
}

/// Stand-ins for the show/hide commands. Like the real ones, a show body starts later than its
/// arrival (the gate), claims its arrival ticket first, and a hide runs synchronously at arrival.
fn test_commands(invoke: tauri::ipc::Invoke<MockRuntime>) -> bool {
    let app = invoke.message.webview_ref().app_handle().clone();
    match invoke.message.command() {
        "show_audio_panel" | "show_settings_panel" => {
            let label = if invoke.message.command() == "show_audio_panel" {
                AUDIO
            } else {
                SETTINGS
            };
            let reject = label == SETTINGS;
            let resolver = invoke.resolver;
            std::thread::spawn(move || {
                controls(&app).wait_gate();
                let claimed = begin_intent(&app, label);
                if reject {
                    resolver.reject("rejected after claiming");
                } else {
                    resolver.resolve(claimed.is_some());
                }
            });
            true
        }
        "hide_audio_panel" => {
            hide(&app, AUDIO);
            invoke.resolver.resolve(());
            true
        }
        _ => false,
    }
}

fn ipc(webview: &tauri::WebviewWindow<MockRuntime>, command: &str) -> Result<bool, String> {
    let request = InvokeRequest {
        cmd: command.into(),
        callback: CallbackFn(0),
        error: CallbackFn(1),
        url: "http://tauri.localhost".parse().expect("url"),
        body: InvokeBody::default(),
        headers: Default::default(),
        invoke_key: INVOKE_KEY.to_string(),
    };
    get_ipc_response(webview, request)
        .map(
            |body| matches!(body, tauri::ipc::InvokeResponseBody::Json(ref json) if json == "true"),
        )
        .map_err(|error| error.to_string())
}

fn caller(app: &tauri::App<MockRuntime>) -> tauri::WebviewWindow<MockRuntime> {
    tauri::WebviewWindowBuilder::new(app, "main", Default::default())
        .build()
        .expect("caller window")
}

fn app() -> tauri::App<MockRuntime> {
    app_with(FALLBACK_MS, 600_000)
}

fn wait_until(what: &str, mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !condition() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Waits until the registry recorded the window (`created`), not merely until the mock window exists:
/// the window is built before `registry.created()` runs, and until then `instance_of` has no instance
/// and `on_ready` is ignored.
fn wait_registered(app: &AppHandle<MockRuntime>, label: &str) {
    wait_until("registered window", || {
        shared(app).expect("registry").lock().query(label).exists
    });
}

fn instance_of(app: &AppHandle<MockRuntime>, label: &str) -> InstanceId {
    shared(app)
        .expect("registry")
        .lock()
        .query(label)
        .instance
        .expect("window exists")
}

fn report_ready(app: &AppHandle<MockRuntime>, label: &str) {
    on_ready(app, label, instance_of(app, label));
}

/// An open whose closure records `(label, run order)`; resolves to the closure's value.
fn spawn_open(
    app: &AppHandle<MockRuntime>,
    label: &'static str,
    tag: usize,
    order: Arc<Mutex<Vec<usize>>>,
) -> std::thread::JoinHandle<Result<Option<usize>, IpcError>> {
    let app = app.clone();
    std::thread::spawn(move || {
        open_blocking(&app, label, move |window| {
            assert_eq!(window.label(), label, "the closure receives its own window");
            order.lock().expect("order").push(tag);
            Ok(tag)
        })
    })
}

// ------------------------------------------------------------------ startup

#[test]
fn every_lazy_window_is_built_by_its_label_and_unknown_labels_are_refused() {
    let app = app();
    for (index, spec) in LAZY_SPECS.iter().enumerate() {
        let window =
            shell_windows::build_lazy_window(app.handle(), spec.label, index as u64 + 1, None)
                .unwrap_or_else(|error| panic!("{}: {error}", spec.label));
        assert_eq!(window.label(), spec.label);
    }
    assert!(
        shell_windows::build_lazy_window::<MockRuntime, _>(app.handle(), "top-bar", 1, None)
            .is_err()
    );
}

// ------------------------------------------------------------------ first open of every panel

#[test]
fn first_open_of_every_lazy_panel_runs_once_and_only_after_its_renderer_is_ready() {
    for spec in &LAZY_SPECS {
        let app = app();
        let handle = app.handle().clone();
        let order = Arc::new(Mutex::new(Vec::new()));
        let opener = spawn_open(&handle, spec.label, 1, order.clone());
        wait_registered(&handle, spec.label);
        assert!(
            order.lock().expect("order").is_empty(),
            "{}: ran before ready",
            spec.label
        );
        report_ready(&handle, spec.label);
        assert_eq!(
            opener.join().expect("opener").expect("open"),
            Some(1),
            "{}",
            spec.label
        );
        report_ready(&handle, spec.label);
        assert_eq!(
            *order.lock().expect("order"),
            vec![1],
            "{}: exactly once",
            spec.label
        );
        assert_eq!(controls(&handle).created.load(Ordering::SeqCst), 1);
    }
}

#[test]
fn an_open_on_a_ready_window_runs_without_recreating_it() {
    let app = app();
    let handle = app.handle().clone();
    let order = Arc::new(Mutex::new(Vec::new()));
    let first = spawn_open(&handle, AUDIO, 1, order.clone());
    wait_registered(&handle, AUDIO);
    report_ready(&handle, AUDIO);
    first.join().expect("first").expect("open");
    let second = spawn_open(&handle, AUDIO, 2, order.clone());
    assert_eq!(second.join().expect("second").expect("open"), Some(2));
    assert_eq!(*order.lock().expect("order"), vec![1, 2]);
    assert_eq!(
        controls(&handle).created.load(Ordering::SeqCst),
        1,
        "window reused"
    );
}

// ------------------------------------------------------------------ concurrency

#[test]
fn concurrent_first_opens_create_one_window_and_resolve_every_caller() {
    let app = app();
    let handle = app.handle().clone();
    let order = Arc::new(Mutex::new(Vec::new()));
    let openers: Vec<_> = (0..8)
        .map(|tag| spawn_open(&handle, TASK_PREVIEW, tag, order.clone()))
        .collect();
    wait_registered(&handle, TASK_PREVIEW);
    // Let every opener reach the registry before the renderer reports ready.
    std::thread::sleep(Duration::from_millis(150));
    report_ready(&handle, TASK_PREVIEW);
    let outcomes: Vec<_> = openers
        .into_iter()
        .map(|opener| opener.join().expect("opener").expect("no caller errors"))
        .collect();
    let ran = order.lock().expect("order").clone();
    assert_eq!(
        controls(&handle).created.load(Ordering::SeqCst),
        1,
        "single flight"
    );
    assert!(!ran.is_empty(), "the newest open ran");
    assert_eq!(
        outcomes.iter().filter(|outcome| outcome.is_some()).count(),
        ran.len(),
        "every closure that ran resolved its caller; every superseded caller got None"
    );
    for tag in &ran {
        assert!(outcomes[*tag] == Some(*tag));
    }
}

#[test]
fn a_newer_open_supersedes_an_older_pending_one() {
    let app = app();
    let handle = app.handle().clone();
    let order = Arc::new(Mutex::new(Vec::new()));
    let older = spawn_open(&handle, SETTINGS, 1, order.clone());
    wait_registered(&handle, SETTINGS);
    let newer = spawn_open(&handle, SETTINGS, 2, order.clone());
    // The older caller is released as soon as it is superseded (its closure is dropped).
    assert_eq!(older.join().expect("older").expect("open"), None);
    report_ready(&handle, SETTINGS);
    assert_eq!(newer.join().expect("newer").expect("open"), Some(2));
    assert_eq!(*order.lock().expect("order"), vec![2]);
}

// ------------------------------------------------------------------ hide / exit during creation

#[test]
fn hide_during_creation_cancels_the_open_and_the_window_stays_hidden() {
    let app = app();
    let handle = app.handle().clone();
    controls(&handle).close_gate();
    let order = Arc::new(Mutex::new(Vec::new()));
    let opener = spawn_open(&handle, AUDIO, 1, order.clone());
    wait_until("creation started", || {
        controls(&handle).created.load(Ordering::SeqCst) == 1
    });
    // Mid-creation: nothing to hide yet, but the intent is retired.
    hide(&handle, AUDIO);
    assert!(!is_open(&handle, AUDIO), "hidden intent wins");
    controls(&handle).open_gate();
    assert_eq!(
        opener.join().expect("opener").expect("open"),
        None,
        "cancelled open completes with None"
    );
    wait_registered(&handle, AUDIO);
    report_ready(&handle, AUDIO);
    assert!(order.lock().expect("order").is_empty(), "never revealed");
    assert_eq!(
        controls(&handle).created.load(Ordering::SeqCst),
        1,
        "hide never recreated it"
    );
}

#[test]
fn hide_and_queries_never_create_a_window() {
    let app = app();
    let handle = app.handle().clone();
    for spec in &LAZY_SPECS {
        assert!(hide(&handle, spec.label).is_none(), "{}", spec.label);
        hide_window(&handle, spec.label).expect("absent window is already hidden");
        assert!(!is_open(&handle, spec.label), "{}", spec.label);
        assert!(
            handle.get_webview_window(spec.label).is_none(),
            "{}",
            spec.label
        );
    }
    assert_eq!(controls(&handle).created.load(Ordering::SeqCst), 0);
}

#[test]
fn exit_during_creation_destroys_the_new_window_and_creates_nothing_afterwards() {
    let app = app();
    let handle = app.handle().clone();
    controls(&handle).close_gate();
    let order = Arc::new(Mutex::new(Vec::new()));
    let opener = spawn_open(&handle, AUDIO, 1, order.clone());
    wait_until("creation started", || {
        controls(&handle).created.load(Ordering::SeqCst) == 1
    });
    begin_exit(&handle);
    controls(&handle).open_gate();
    // The creation notices exit admission and destroys the window it just built. The mock runtime
    // never delivers the resulting Destroyed event, so deliver it like the real one would.
    wait_until("window registered", || {
        shared(&handle)
            .expect("registry")
            .lock()
            .query(AUDIO)
            .exists
    });
    let instance = instance_of(&handle, AUDIO);
    shared(&handle)
        .expect("registry")
        .update(|registry, _| registry.destroyed(AUDIO, instance));
    // The caller is released (its pending open was dropped with the window) and nothing ran.
    let outcome = opener.join().expect("opener");
    assert!(matches!(outcome, Ok(None)), "{outcome:?}");
    assert!(order.lock().expect("order").is_empty());
    let late = open_blocking(&handle, SETTINGS, |_| Ok(()));
    assert!(late.is_err(), "admission is closed");
    assert!(handle.get_webview_window(SETTINGS).is_none());
    assert_eq!(controls(&handle).created.load(Ordering::SeqCst), 1);
}

#[test]
fn a_failed_window_build_is_reported_and_the_slot_stays_retryable() {
    let app = app();
    let handle = app.handle().clone();
    // The mock manager already owns this label, so the registry's own build is refused.
    let squatter =
        shell_windows::build_lazy_window(app.handle(), AUDIO, 999, None).expect("squatter");
    assert_eq!(squatter.label(), AUDIO);
    for attempt in 1..=2 {
        let outcome = open_blocking(&handle, AUDIO, |_| Ok(()));
        assert!(
            outcome.is_err(),
            "attempt {attempt}: the build failure reaches the caller"
        );
        assert!(
            !shared(&handle)
                .expect("registry")
                .lock()
                .query(AUDIO)
                .exists,
            "attempt {attempt}: the slot is not stuck creating"
        );
    }
    assert_eq!(
        controls(&handle).created.load(Ordering::SeqCst),
        0,
        "after_create never ran for a failed build"
    );
}

// ------------------------------------------------------------------ destroy and re-create

#[test]
fn a_stale_destroyed_event_or_ready_of_an_old_instance_cannot_touch_the_live_window() {
    let app = app();
    let handle = app.handle().clone();
    let order = Arc::new(Mutex::new(Vec::new()));
    let first = spawn_open(&handle, AUDIO, 1, order.clone());
    wait_registered(&handle, AUDIO);
    report_ready(&handle, AUDIO);
    first.join().expect("first").expect("open");
    let live = instance_of(&handle, AUDIO);
    let registry = shared(&handle).expect("registry");
    // Events of an earlier life of this label arrive late.
    assert!(!registry.update(|registry, _| registry.destroyed(AUDIO, live + 1000)));
    assert!(!registry.update(|registry, _| registry.destroyed(AUDIO, live.saturating_sub(1))));
    on_ready(&handle, AUDIO, live + 1000);
    assert_eq!(instance_of(&handle, AUDIO), live);
    assert!(registry.lock().query(AUDIO).ready);
    // The window still serves opens.
    let second = spawn_open(&handle, AUDIO, 2, order.clone());
    assert_eq!(second.join().expect("second").expect("open"), Some(2));
}

// ------------------------------------------------------------------ idle teardown

/// Opens, readies and hides a stateless flyout so its idle clock starts.
fn shown_then_hidden(handle: &AppHandle<MockRuntime>, label: &'static str) {
    let order = Arc::new(Mutex::new(Vec::new()));
    let opener = spawn_open(handle, label, 1, order);
    wait_registered(&handle, label);
    report_ready(handle, label);
    opener.join().expect("opener").expect("open");
    hide_window(handle, label).expect("hide");
}

// The mock runtime reports every window as visible, so the timer's UI-thread re-check always
// vetoes there. The destroy half of teardown is therefore driven through the registry steps the
// timer would take (the real-WebView2 example covers the OS-level teardown end to end).
fn start_teardown(handle: &AppHandle<MockRuntime>, label: &'static str) -> InstanceId {
    let instance = instance_of(handle, label);
    wait_until("idle threshold", || {
        shared(handle)
            .expect("registry")
            .lock()
            .idle_due(u64::MAX)
            .iter()
            .any(|due| *due == (label, instance))
    });
    std::thread::sleep(Duration::from_millis(IDLE_MS + 20));
    let started = shared(handle)
        .expect("registry")
        .update(|registry, now| registry.begin_teardown(label, instance, now));
    assert!(started, "{label} is idle and eligible");
    instance
}

#[test]
fn an_open_that_races_a_teardown_waits_and_is_released_when_the_window_is_gone() {
    let app = app_with_timer(FALLBACK_MS, IDLE_MS, false);
    let handle = app.handle().clone();
    shown_then_hidden(&handle, AUDIO);
    let old = start_teardown(&handle, AUDIO);
    let order = Arc::new(Mutex::new(Vec::new()));
    let started = Instant::now();
    let opener = spawn_open(&handle, AUDIO, 2, order.clone());
    std::thread::sleep(Duration::from_millis(150));
    assert!(
        !opener.is_finished(),
        "the open waits while the old window is dying"
    );
    assert_eq!(
        controls(&handle).created.load(Ordering::SeqCst),
        1,
        "no second window for a live label"
    );
    // The Destroyed event (not delivered by the mock runtime) completes the teardown.
    shared(&handle)
        .expect("registry")
        .update(|registry, _| registry.destroyed(AUDIO, old));
    let _ = opener.join().expect("opener");
    assert!(
        started.elapsed() < DESTROY_WAIT + Duration::from_millis(500),
        "released by the destroy notification, not by the wait timeout: {:?}",
        started.elapsed()
    );
}

#[test]
fn a_teardown_that_never_finishes_fails_the_open_instead_of_hanging() {
    let app = app_with_timer(FALLBACK_MS, IDLE_MS, false);
    let handle = app.handle().clone();
    shown_then_hidden(&handle, AUDIO);
    start_teardown(&handle, AUDIO);
    let started = Instant::now();
    let outcome = open_blocking(&handle, AUDIO, |_| Ok(()));
    assert!(outcome.is_err(), "the window never finished closing");
    assert!(
        started.elapsed() < Duration::from_secs(OPEN_ATTEMPTS as u64 * 2 + 4),
        "bounded: {:?}",
        started.elapsed()
    );
}

#[test]
fn a_vetoed_teardown_keeps_the_window_and_restarts_the_idle_clock() {
    let app = app_with(FALLBACK_MS, IDLE_MS);
    let handle = app.handle().clone();
    controls(&handle)
        .veto_teardown
        .store(true, Ordering::SeqCst);
    shown_then_hidden(&handle, AUDIO);
    // Several idle periods pass: the window is never destroyed and the registry still says hidden
    // (the veto re-hides, which restarts the clock instead of leaving the slot permanently due).
    std::thread::sleep(Duration::from_millis(IDLE_MS * 6));
    assert!(handle.get_webview_window(AUDIO).is_some());
    assert!(!is_open(&handle, AUDIO));
    assert!(
        shared(&handle)
            .expect("registry")
            .lock()
            .query(AUDIO)
            .exists
    );
    // Lifting the veto does not matter in the mock (visible is always true) but must not crash the timer.
    controls(&handle)
        .veto_teardown
        .store(false, Ordering::SeqCst);
    std::thread::sleep(Duration::from_millis(IDLE_MS * 3));
    assert!(handle.get_webview_window(AUDIO).is_some());
}

#[test]
fn showing_again_cancels_the_pending_teardown() {
    let app = app_with(FALLBACK_MS, IDLE_MS);
    let handle = app.handle().clone();
    shown_then_hidden(&handle, AUDIO);
    // Re-open before the idle period elapses and keep it shown across several periods.
    let order = Arc::new(Mutex::new(Vec::new()));
    spawn_open(&handle, AUDIO, 2, order)
        .join()
        .expect("open")
        .expect("open");
    std::thread::sleep(Duration::from_millis(IDLE_MS * 3));
    assert!(
        handle.get_webview_window(AUDIO).is_some(),
        "an open window is never torn down"
    );
    assert!(is_open(&handle, AUDIO));
}

#[test]
fn graceful_exit_stops_the_timer_so_no_teardown_runs_afterwards() {
    let app = app_with(FALLBACK_MS, IDLE_MS);
    let handle = app.handle().clone();
    shown_then_hidden(&handle, AUDIO);
    begin_exit(&handle);
    std::thread::sleep(Duration::from_millis(IDLE_MS * 4));
    assert!(
        handle.get_webview_window(AUDIO).is_some(),
        "exit owns window teardown, not the idle clock"
    );
}

// ------------------------------------------------------------------ show/hide ordering

#[test]
fn a_hide_overtaking_a_show_at_arrival_cancels_the_show_before_its_body_starts() {
    let app = app();
    let handle = app.handle().clone();
    let webview = caller(&app);
    controls(&handle).close_gate();
    let show = {
        let webview = webview.clone();
        std::thread::spawn(move || ipc(&webview, "show_audio_panel"))
    };
    // The show has arrived (ticket counted) but its body is still parked.
    wait_until("show arrival", || is_opening(&handle, AUDIO));
    assert!(
        !is_open(&handle, AUDIO),
        "no visible intent yet, only an unstarted show"
    );
    ipc(&webview, "hide_audio_panel").expect("hide");
    assert!(!is_opening(&handle, AUDIO), "the hide cleared the ticket");
    controls(&handle).open_gate();
    assert_eq!(
        show.join().expect("show").expect("response"),
        false,
        "the overtaken body must find no ticket and open nothing"
    );
    assert!(
        handle.get_webview_window(AUDIO).is_none(),
        "nothing was created for it"
    );
}

#[test]
fn a_show_arriving_after_a_hide_still_opens() {
    let app = app();
    let handle = app.handle().clone();
    let webview = caller(&app);
    ipc(&webview, "hide_audio_panel").expect("hide");
    controls(&handle).close_gate();
    let show = {
        let webview = webview.clone();
        std::thread::spawn(move || ipc(&webview, "show_audio_panel"))
    };
    wait_until("show arrival", || is_opening(&handle, AUDIO));
    controls(&handle).open_gate();
    assert!(show.join().expect("show").expect("response"));
}

#[test]
fn a_rejected_show_command_does_not_leak_its_ticket() {
    let app = app();
    let handle = app.handle().clone();
    let webview = caller(&app);
    let outcome = ipc(&webview, "show_settings_panel");
    assert!(outcome.is_err(), "the command was rejected: {outcome:?}");
    assert!(
        !is_opening(&handle, SETTINGS),
        "a body claims its ticket before anything that can fail, so a rejection leaves none behind"
    );
}

#[test]
fn an_open_started_from_a_stale_intent_is_refused_and_creates_nothing() {
    let app = app();
    let handle = app.handle().clone();
    shared(&handle)
        .expect("registry")
        .update(|registry, _| registry.note_show_arrival(AUDIO));
    let intent = begin_intent(&handle, AUDIO).expect("the show was not overtaken");
    assert!(intent.is_current(&handle));
    hide(&handle, AUDIO); // a hide lands during the show's slow steps
    assert!(!intent.is_current(&handle));
    let outcome = tauri::async_runtime::block_on(open_for(&handle, intent, |_| Ok(())));
    assert_eq!(outcome.expect("open_for"), None);
    assert!(handle.get_webview_window(AUDIO).is_none());
    assert_eq!(controls(&handle).created.load(Ordering::SeqCst), 0);
}

#[test]
fn a_job_taken_by_ready_is_cancelled_when_a_hide_lands_before_its_ui_turn() {
    let app = app();
    let handle = app.handle().clone();
    let order = Arc::new(Mutex::new(Vec::new()));
    let opener = spawn_open(&handle, AUDIO, 1, order.clone());
    wait_registered(&handle, AUDIO);
    let instance = instance_of(&handle, AUDIO);
    let registry = shared(&handle).expect("registry");
    // Take the job exactly as `on_ready` would, then hide before dispatching it.
    let ReadyStep::Ready { pending: Some(job) } =
        registry.update(|registry, now| registry.ready(AUDIO, instance, now))
    else {
        panic!("a pending open");
    };
    hide(&handle, AUDIO);
    dispatch(&handle, AUDIO, job);
    assert_eq!(opener.join().expect("opener").expect("open"), None);
    assert!(
        order.lock().expect("order").is_empty(),
        "the cancelled job never ran"
    );
    assert!(!is_open(&handle, AUDIO));
}

#[test]
fn a_failed_open_leaves_no_visible_intent_so_the_next_toggle_opens() {
    let app = app();
    let handle = app.handle().clone();
    let failing = std::thread::spawn({
        let handle = handle.clone();
        move || {
            open_blocking(&handle, SETTINGS, |_| -> Result<(), IpcError> {
                Err(IpcError::internal("show failed"))
            })
        }
    });
    wait_registered(&handle, SETTINGS);
    report_ready(&handle, SETTINGS);
    assert!(failing.join().expect("failing").is_err());
    assert!(
        !is_open(&handle, SETTINGS),
        "a toggle after a failed open must open, not try to hide something never shown"
    );
    let order = Arc::new(Mutex::new(Vec::new()));
    let retry = spawn_open(&handle, SETTINGS, 7, order);
    assert_eq!(retry.join().expect("retry").expect("open"), Some(7));
    assert!(is_open(&handle, SETTINGS));
}

#[test]
fn prepare_from_a_blocking_thread_survives_a_concurrent_hide_and_creates_one_window() {
    let app = app();
    let handle = app.handle().clone();
    let preparing = std::thread::spawn({
        let handle = handle.clone();
        move || tauri::async_runtime::block_on(prepare(&handle, "task-gallery"))
    });
    wait_until("window", || {
        handle.get_webview_window("task-gallery").is_some()
    });
    // A hide of the gallery while its window is being prepared must neither deadlock nor create.
    hide(&handle, "task-gallery");
    assert!(
        !preparing.is_finished(),
        "waiting for the renderer, not for the hide"
    );
    report_ready(&handle, "task-gallery");
    assert!(preparing.join().expect("prepare").is_ok());
    assert_eq!(controls(&handle).created.load(Ordering::SeqCst), 1);
    // The prepared window now delivers an open at once.
    let order = Arc::new(Mutex::new(Vec::new()));
    let opened = spawn_open(&handle, "task-gallery", 3, order);
    assert_eq!(opened.join().expect("open").expect("open"), Some(3));
    assert_eq!(controls(&handle).created.load(Ordering::SeqCst), 1);
}

#[test]
fn prepare_is_bounded_when_the_renderer_never_reports_ready() {
    let app = app_with(300, 600_000);
    let handle = app.handle().clone();
    let started = Instant::now();
    let outcome = tauri::async_runtime::block_on(prepare(&handle, "task-gallery"));
    assert!(outcome.is_ok());
    assert!(
        started.elapsed() < Duration::from_secs(8),
        "{:?}",
        started.elapsed()
    );
}

// ------------------------------------------------------------------ dismissed panels

#[test]
fn a_dismissed_window_is_reported_dismissed_while_it_is_still_on_screen_and_open_again_after_a_new_open(
) {
    let app = app();
    let handle = app.handle().clone();
    let order = Arc::new(Mutex::new(Vec::new()));
    let opener = spawn_open(&handle, AUDIO, 1, order);
    wait_registered(&handle, AUDIO);
    report_ready(&handle, AUDIO);
    assert_eq!(opener.join().expect("opener").expect("open"), Some(1));
    assert!(is_open(&handle, AUDIO));
    assert!(
        !is_dismissed(&handle, AUDIO),
        "an open panel is not dismissed"
    );

    // The dismissal retires the visible intent at the request. The window itself is untouched (it stays on
    // screen for its exit motion): admission checks must still refuse it.
    hide(&handle, AUDIO);
    let window = handle.get_webview_window(AUDIO).expect("window stays");
    assert!(window.is_visible().unwrap_or(true), "still on screen");
    assert!(is_dismissed(&handle, AUDIO), "dismissed at the request");
    assert!(!is_open(&handle, AUDIO));

    let order = Arc::new(Mutex::new(Vec::new()));
    spawn_open(&handle, AUDIO, 2, order)
        .join()
        .expect("opener")
        .expect("reopen");
    assert!(
        !is_dismissed(&handle, AUDIO),
        "a newer open supersedes the dismissal"
    );
}

#[test]
fn a_label_that_was_never_opened_and_one_without_a_registry_are_not_acting_panels() {
    let app = app();
    // Never opened: nothing is open, so everything that asks "may this panel act" is told no.
    assert!(is_dismissed(app.handle(), SETTINGS));
    let bare = tauri::test::mock_builder()
        .build(tauri::test::mock_context(tauri::test::noop_assets()))
        .expect("bare app");
    // A harness without the registry has no dismissals at all.
    assert!(!is_dismissed(bare.handle(), SETTINGS));
}

// ------------------------------------------------------------------ no prewarm, on-demand overlays

const STACK: &str = "stack-popup";
const COMMAND: &str = "command-panel";
const CONTEXT_MENU: &str = "context-menu-overlay";
const SPEECH_INDICATOR: &str = "speech-indicator";
const QUICK_COMMAND_NOTIFICATION: &str = "quick-command-notification";
const TASK_GALLERY: &str = "task-gallery";
const NETWORK_CARD: &str = "network-card";

/// Labels that were eager or prewarmed before and are now created only when first used, then
/// destroyed after the idle clock.
const ON_DEMAND_IDLE: [&str; 6] = [
    CONTEXT_MENU,
    SPEECH_INDICATOR,
    QUICK_COMMAND_NOTIFICATION,
    TASK_PREVIEW,
    TASK_GALLERY,
    NETWORK_CARD,
];

fn created(app: &AppHandle<MockRuntime>) -> usize {
    controls(app).created.load(Ordering::SeqCst)
}

#[test]
fn nothing_is_built_ahead_of_use_after_startup_and_a_quiet_period() {
    let app = app();
    let handle = app.handle().clone();
    std::thread::sleep(Duration::from_millis(300));
    for label in policy::LAZY_LABELS {
        assert!(handle.get_webview_window(label).is_none(), "{label}");
    }
    assert_eq!(created(&handle), 0, "no prewarm builds anything");
}

#[test]
fn the_overlays_and_hover_surfaces_are_absent_until_first_use_and_hide_never_creates_them() {
    let app = app();
    let handle = app.handle().clone();
    for label in ON_DEMAND_IDLE.into_iter().chain([STACK, COMMAND]) {
        assert!(lazy_label(label).is_some(), "{label} is lazy");
        assert!(handle.get_webview_window(label).is_none(), "{label}");
        assert!(
            hide(&handle, label).is_none(),
            "{label}: hide creates nothing"
        );
        assert!(
            hide_window(&handle, label).is_ok(),
            "{label}: absent is hidden"
        );
        assert!(!is_open(&handle, label), "{label}");
        assert!(!is_opening(&handle, label), "{label}");
    }
    assert_eq!(created(&handle), 0);
}

#[test]
fn an_open_of_an_absent_overlay_creates_it_and_replays_the_job_after_its_renderer_is_ready() {
    for label in [CONTEXT_MENU, SPEECH_INDICATOR, QUICK_COMMAND_NOTIFICATION] {
        let app = app();
        let handle = app.handle().clone();
        let order = Arc::new(Mutex::new(Vec::new()));
        let opener = spawn_open(&handle, label, 7, order.clone());
        wait_registered(&handle, label);
        assert!(
            order.lock().expect("order").is_empty(),
            "{label}: nothing is shown before the listeners are live"
        );
        report_ready(&handle, label);
        assert_eq!(opener.join().expect("opener").expect("open"), Some(7));
        assert_eq!(*order.lock().expect("order"), vec![7], "{label}");
        assert_eq!(created(&handle), 1, "{label}");
    }
}

#[test]
fn an_overlay_destroyed_by_its_idle_teardown_is_absent_and_the_next_open_creates_a_new_instance() {
    // The mock runtime never removes a destroyed window, so the rebuild is asserted on the registry the
    // glue drives (`destroyed` is what the Destroyed event handler calls).
    for label in ON_DEMAND_IDLE {
        let app = app_with_timer(FALLBACK_MS, IDLE_MS, false);
        let handle = app.handle().clone();
        shown_then_hidden(&handle, label);
        let old = start_teardown(&handle, label);
        let registry = shared(&handle).expect("registry");
        assert!(registry.update(|registry, _| registry.destroyed(label, old)));
        assert!(!registry.lock().query(label).exists, "{label}: absent");
        assert!(
            matches!(
                registry.update(|registry, now| registry.ensure(label, now)),
                policy::EnsureStep::Create { instance } if instance > old
            ),
            "{label}: the next use creates a new instance"
        );
    }
}

#[test]
fn a_prepared_banner_window_delivers_a_later_open_at_once_without_creating_again() {
    let app = app();
    let handle = app.handle().clone();
    let preparing = {
        let handle = handle.clone();
        std::thread::spawn(move || {
            tauri::async_runtime::block_on(prepare(&handle, QUICK_COMMAND_NOTIFICATION))
        })
    };
    wait_registered(&handle, QUICK_COMMAND_NOTIFICATION);
    report_ready(&handle, QUICK_COMMAND_NOTIFICATION);
    preparing.join().expect("prepare").expect("prepared");
    let query = shared(&handle)
        .expect("registry")
        .lock()
        .query(QUICK_COMMAND_NOTIFICATION);
    assert!(query.exists && query.ready, "built and ready");
    assert!(!query.visible, "prepare never opens");
    let order = Arc::new(Mutex::new(Vec::new()));
    let outcome = spawn_open(&handle, QUICK_COMMAND_NOTIFICATION, 5, order.clone());
    assert_eq!(outcome.join().expect("open").expect("open"), Some(5));
    assert_eq!(created(&handle), 1, "no second creation");
}

#[test]
fn prepare_after_exit_began_creates_nothing() {
    let app = app();
    let handle = app.handle().clone();
    begin_exit(&handle);
    for label in [QUICK_COMMAND_NOTIFICATION, SPEECH_INDICATOR, CONTEXT_MENU] {
        assert!(tauri::async_runtime::block_on(prepare(&handle, label)).is_err());
        assert!(handle.get_webview_window(label).is_none(), "{label}");
    }
    assert_eq!(created(&handle), 0);
}

#[test]
fn a_hide_that_arrives_before_an_overlay_open_cancels_it_and_creates_nothing_visible() {
    let app = app();
    let handle = app.handle().clone();
    for label in [CONTEXT_MENU, SPEECH_INDICATOR] {
        arrive(&handle, label);
        hide(&handle, label);
        assert!(
            begin_intent(&handle, label).is_none(),
            "{label}: the show was overtaken before its body began"
        );
    }
    assert_eq!(created(&handle), 0);
}

#[test]
fn the_windows_that_own_renderer_state_are_never_torn_down_by_the_idle_clock() {
    let app = app();
    let handle = app.handle().clone();
    for label in [STACK, COMMAND, "settings-panel", "terminal-panel"] {
        shown_then_hidden(&handle, label);
    }
    std::thread::sleep(Duration::from_millis(IDLE_MS * 4));
    for label in [STACK, COMMAND, "settings-panel", "terminal-panel"] {
        assert!(
            shared(&handle)
                .expect("registry")
                .lock()
                .idle_due(u64::MAX)
                .iter()
                .all(|(due, _)| *due != label),
            "{label} is never due"
        );
    }
}

fn arrive(app: &AppHandle<MockRuntime>, label: &str) {
    shared(app)
        .expect("registry")
        .update(|registry, _| registry.note_show_arrival(label));
}

// ------------------------------------------------------------------ residency (visible / memory target)

const STAGE_INVISIBLE_MS: u64 = 80;
const STAGE_LOW_MS: u64 = 250;

fn residency_app() -> tauri::App<MockRuntime> {
    app_configured(
        policy::Config {
            ready_fallback_ms: FALLBACK_MS,
            idle_teardown_ms: NEVER_MS,
            invisible_ms: STAGE_INVISIBLE_MS,
            low_memory_ms: STAGE_LOW_MS,
        },
        true,
    )
}

fn replay(label: &'static str) -> impl Fn(&WebviewWindow<MockRuntime>) -> Result<(), IpcError> {
    move |window| {
        window
            .app_handle()
            .state::<Controls>()
            .record(format!("{label}:replay"));
        Ok(())
    }
}

#[test]
fn a_hidden_flyout_goes_invisible_then_low_and_an_open_restores_both_before_it_replays() {
    let app = residency_app();
    let handle = app.handle().clone();
    // Opened (replay 1), readied and hidden.
    let first = std::thread::spawn({
        let handle = handle.clone();
        move || open_blocking(&handle, AUDIO, replay(AUDIO))
    });
    wait_registered(&handle, AUDIO);
    report_ready(&handle, AUDIO);
    first.join().expect("opener").expect("open");
    hide_window(&handle, AUDIO).expect("hide");
    wait_until("controller invisible, then LOW", || {
        controls(&handle).log().len() >= 3
    });
    assert_eq!(
        controls(&handle).log(),
        [
            "audio-panel:replay",
            "audio-panel:visible(false)",
            "audio-panel:memory(low)"
        ],
        "invisible first, LOW later, each once"
    );
    // The open restores the controller and the memory target before its payload is replayed.
    open_blocking(&handle, AUDIO, replay(AUDIO))
        .expect("open")
        .expect("ran");
    assert_eq!(
        controls(&handle).log()[3..],
        [
            "audio-panel:visible(true)",
            "audio-panel:memory(normal)",
            "audio-panel:replay"
        ]
    );
    // Nothing is left to restore: a second open replays alone.
    open_blocking(&handle, AUDIO, replay(AUDIO))
        .expect("open")
        .expect("ran");
    assert_eq!(controls(&handle).log().len(), 7);
    assert_eq!(controls(&handle).log()[6], "audio-panel:replay");
}

#[test]
fn a_window_that_must_keep_running_hidden_only_gets_the_low_memory_target() {
    let app = residency_app();
    let handle = app.handle().clone();
    for label in ["terminal-panel", "stack-popup", "command-panel"] {
        shown_then_hidden(&handle, label);
    }
    wait_until("LOW for the kept-alive windows", || {
        controls(&handle).log().len() >= 3
    });
    std::thread::sleep(Duration::from_millis(STAGE_LOW_MS));
    let log = controls(&handle).log();
    assert_eq!(log.len(), 3, "{log:?}");
    assert!(
        log.iter().all(|entry| entry.ends_with(":memory(low)")),
        "never visible(false): {log:?}"
    );
}

#[test]
fn a_window_still_on_screen_or_vetoed_is_not_staged_and_is_never_touched_while_open() {
    let app = residency_app();
    let handle = app.handle().clone();
    controls(&handle).shown.store(true, Ordering::SeqCst);
    shown_then_hidden(&handle, AUDIO);
    std::thread::sleep(Duration::from_millis(STAGE_LOW_MS * 2));
    assert!(
        controls(&handle).log().is_empty(),
        "an exit motion on screen restarts the clock instead: {:?}",
        controls(&handle).log()
    );
    // Open again and keep it shown: no step may run on a window with open intent.
    open_blocking(&handle, AUDIO, |_| Ok(()))
        .expect("open")
        .expect("ran");
    controls(&handle).shown.store(false, Ordering::SeqCst);
    std::thread::sleep(Duration::from_millis(STAGE_LOW_MS * 2));
    assert!(controls(&handle).log().is_empty());
}

#[test]
fn a_teardown_veto_also_holds_the_residency_steps() {
    let app = residency_app();
    let handle = app.handle().clone();
    controls(&handle)
        .veto_teardown
        .store(true, Ordering::SeqCst);
    shown_then_hidden(&handle, AUDIO);
    std::thread::sleep(Duration::from_millis(STAGE_LOW_MS * 2));
    assert!(controls(&handle).log().is_empty());
}

#[test]
fn a_window_destroyed_while_invisible_leaves_no_stale_restore_for_its_successor() {
    let app = residency_app();
    let handle = app.handle().clone();
    shown_then_hidden(&handle, AUDIO);
    wait_until("invisible", || !controls(&handle).log().is_empty());
    let old = instance_of(&handle, AUDIO);
    shared(&handle)
        .expect("registry")
        .update(|registry, _| registry.destroyed(AUDIO, old));
    assert_eq!(
        shared(&handle)
            .expect("registry")
            .update(|registry, _| registry.take_restore(AUDIO)),
        policy::Restore::default()
    );
}

#[test]
fn a_restore_that_fails_is_retried_once_then_re_armed_for_the_next_open() {
    let app = residency_app();
    let handle = app.handle().clone();
    shown_then_hidden(&handle, AUDIO);
    wait_until("invisible", || !controls(&handle).log().is_empty());
    // Both the attempt and its immediate retry fail.
    controls(&handle).fail_visible.store(2, Ordering::SeqCst);
    open_blocking(&handle, AUDIO, |_| Ok(()))
        .expect("open")
        .expect("an open never fails because of residency");
    let visible_calls = |log: &[String]| {
        log.iter()
            .filter(|entry| entry.ends_with("visible(true)"))
            .count()
    };
    assert_eq!(visible_calls(&controls(&handle).log()), 2, "one retry");
    assert!(
        shared(&handle).expect("registry").lock().has_restore(AUDIO),
        "still invisible as far as the registry knows: re-armed"
    );
    // The next open retries and succeeds.
    open_blocking(&handle, AUDIO, |_| Ok(()))
        .expect("open")
        .expect("ran");
    assert_eq!(visible_calls(&controls(&handle).log()), 3);
    assert!(!shared(&handle).expect("registry").lock().has_restore(AUDIO));
}

#[test]
fn a_focus_restore_is_posted_to_the_ui_loop_and_only_when_something_is_staged() {
    let app = residency_app();
    let handle = app.handle().clone();
    shown_then_hidden(&handle, AUDIO);
    wait_until("invisible", || !controls(&handle).log().is_empty());
    let window = handle.get_webview_window(AUDIO).expect("window");
    let registry = shared(&handle).expect("registry");
    // A focused window is on screen: the timer must not stage it again behind the restore.
    controls(&handle).shown.store(true, Ordering::SeqCst);
    post_restore_if_needed(&registry, &window);
    wait_until("posted restore", || {
        controls(&handle)
            .log()
            .iter()
            .any(|entry| entry.ends_with("visible(true)"))
    });
    let calls = controls(&handle).log().len();
    // Nothing left to undo: no further call, however often focus arrives.
    post_restore_if_needed(&registry, &window);
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(controls(&handle).log().len(), calls);
}

#[test]
fn a_stage_claim_is_given_back_when_the_window_is_gone_and_a_teardown_dispatches_once() {
    let app = app_with_timer(FALLBACK_MS, IDLE_MS, false);
    let handle = app.handle().clone();
    let registry = shared(&handle).expect("registry");
    assert!(registry.claim_teardown(AUDIO, 7));
    assert!(!registry.claim_teardown(AUDIO, 7), "in flight: not again");
    assert!(
        registry.claim_teardown(AUDIO, 8),
        "another instance is separate"
    );
    registry.release_teardown(AUDIO, 7);
    assert!(registry.claim_teardown(AUDIO, 7));
    // A claimed stage that cannot be applied (window on screen, or gone) is given back, not left set.
    shown_then_hidden(&handle, AUDIO);
    let instance = instance_of(&handle, AUDIO);
    assert!(registry.update(|registry, _| registry.begin_stage(
        AUDIO,
        instance,
        policy::Stage::Invisible,
        u64::MAX
    )));
    assert!(registry.lock().has_restore(AUDIO));
    controls(&handle).shown.store(true, Ordering::SeqCst);
    stage_step(
        &handle,
        &registry,
        AUDIO,
        instance,
        policy::Stage::Invisible,
    );
    assert!(!registry.lock().has_restore(AUDIO), "claim given back");
    assert!(controls(&handle).log().is_empty(), "no controller call");
    // A label whose window is absent is a quiet no-op.
    stage_step(
        &handle,
        &registry,
        "calendar-panel",
        99,
        policy::Stage::Invisible,
    );
    assert!(controls(&handle).log().is_empty());
}

#[test]
fn the_real_teardown_job_destroys_an_idle_overlay_and_a_busy_one_keeps_its_window() {
    let app = app_with_timer(FALLBACK_MS, IDLE_MS, false);
    let handle = app.handle().clone();
    let registry = shared(&handle).expect("registry");
    let label = "context-menu-overlay";
    shown_then_hidden(&handle, label);
    let instance = instance_of(&handle, label);
    std::thread::sleep(Duration::from_millis(IDLE_MS + 20));

    // Still on screen (an exit motion): the job gives its claim back and restarts the clock.
    controls(&handle).shown.store(true, Ordering::SeqCst);
    assert!(registry.claim_teardown(label, instance));
    teardown(&handle, &registry, label, instance);
    wait_until("claim released", || {
        registry.claim_teardown(label, instance)
    });
    registry.release_teardown(label, instance);
    assert!(
        handle.get_webview_window(label).is_some(),
        "busy window kept"
    );
    assert!(registry.lock().query(label).exists);

    // Hidden and unvetoed, past the idle clock: the real job destroys it and the registry follows.
    controls(&handle).shown.store(false, Ordering::SeqCst);
    std::thread::sleep(Duration::from_millis(IDLE_MS + 20));
    assert!(registry.claim_teardown(label, instance));
    teardown(&handle, &registry, label, instance);
    // The mock keeps a destroyed window in its manager, so the proof is the registry's Destroying phase
    // (entered only by the job's `begin_teardown`, right before `window.destroy()`).
    wait_until("teardown started", || registry.lock().is_destroying(label));
    assert_eq!(
        controls(&handle).veto_checks.load(Ordering::SeqCst),
        1,
        "the busy run stopped at the on-screen check, the real run asked the veto"
    );
    // The Destroyed event completes the teardown where the runtime delivers it; the mock does not.
    registry.update(|registry, _| registry.destroyed(label, instance));
    assert!(!registry.lock().query(label).exists);
    registry.release_teardown(label, instance);
}

#[test]
fn a_controller_that_keeps_refusing_to_hide_is_retried_at_the_stage_cadence_not_in_a_loop() {
    let app = residency_app();
    let handle = app.handle().clone();
    controls(&handle).fail_hide.store(true, Ordering::SeqCst);
    shown_then_hidden(&handle, AUDIO);
    std::thread::sleep(Duration::from_millis(STAGE_INVISIBLE_MS * 8));
    let attempts = controls(&handle)
        .log()
        .iter()
        .filter(|entry| entry.ends_with("visible(false)"))
        .count();
    assert!(attempts >= 1, "it was tried");
    assert!(attempts <= 12, "bounded by the backoff: {attempts}");
}

// ------------------------------------------------------------------ hover/focus prewarm (menu open latency)
//
// A launcher button warms its lazy window with `prepare`, so the click that follows finds a ready window.

/// The four panels a launcher can warm, with the label each one builds.
const PREWARMABLE: [&str; 4] = [AUDIO, "calendar-panel", "tray-panel", "quick-launch-panel"];

/// `prepare` from a worker thread, the renderer reporting ready once the window is registered.
fn prepared(handle: &AppHandle<MockRuntime>, label: &'static str) {
    let preparing = {
        let handle = handle.clone();
        std::thread::spawn(move || tauri::async_runtime::block_on(prepare(&handle, label)))
    };
    wait_registered(handle, label);
    report_ready(handle, label);
    preparing.join().expect("prepare").expect("prepared");
}

#[test]
fn prepare_then_open_on_a_ready_window_delivers_at_once_without_the_ready_fallback_wait() {
    for label in PREWARMABLE {
        let app = app_with(FALLBACK_MS, 600_000);
        let handle = app.handle().clone();
        prepared(&handle, label);
        let query = shared(&handle).expect("registry").lock().query(label);
        assert!(query.exists && query.ready, "{label}: built and ready");
        assert!(!query.visible, "{label}: prepare never opens");
        assert!(!is_open(&handle, label), "{label}");
        let started = Instant::now();
        let order = Arc::new(Mutex::new(Vec::new()));
        let outcome = spawn_open(&handle, label, 9, order.clone());
        assert_eq!(outcome.join().expect("open").expect("open"), Some(9));
        assert!(
            started.elapsed() < Duration::from_millis(FALLBACK_MS / 4),
            "{label}: delivered without waiting for the ready fallback ({:?})",
            started.elapsed()
        );
        assert_eq!(*order.lock().expect("order"), vec![9]);
        assert_eq!(created(&handle), 1, "{label}: no second build");
    }
}

#[test]
fn prepare_on_a_building_or_existing_window_never_builds_twice() {
    let app = app();
    let handle = app.handle().clone();
    controls(&handle).close_gate(); // the first build parks, so the others arrive while it is in flight
    let first = std::thread::spawn({
        let handle = handle.clone();
        move || tauri::async_runtime::block_on(prepare(&handle, AUDIO))
    });
    wait_until("first build started", || created(&handle) == 1);
    let second = std::thread::spawn({
        let handle = handle.clone();
        move || tauri::async_runtime::block_on(prepare(&handle, AUDIO))
    });
    std::thread::sleep(Duration::from_millis(50));
    controls(&handle).open_gate();
    wait_registered(&handle, AUDIO);
    report_ready(&handle, AUDIO);
    first.join().expect("first").expect("prepared");
    second.join().expect("second").expect("prepared");
    // And once it exists, a further prepare is a no-op that resolves at once.
    let started = Instant::now();
    tauri::async_runtime::block_on(prepare(&handle, AUDIO)).expect("exists");
    assert!(started.elapsed() < Duration::from_millis(FALLBACK_MS / 4));
    assert_eq!(created(&handle), 1);
}

#[test]
fn a_prepared_window_that_is_never_opened_is_torn_down_after_the_idle_clock() {
    for label in PREWARMABLE {
        let app = app_with_timer(FALLBACK_MS, IDLE_MS, false);
        let handle = app.handle().clone();
        prepared(&handle, label);
        let instance = instance_of(&handle, label);
        let registry = shared(&handle).expect("registry");
        assert!(
            !registry.update(|registry, now| registry.begin_teardown(label, instance, now)),
            "{label}: not before the idle clock"
        );
        std::thread::sleep(Duration::from_millis(IDLE_MS + 20));
        assert_eq!(
            registry.lock().idle_due(u64::MAX),
            vec![(label, instance)],
            "{label}: a prepared, never opened window is an idle teardown candidate"
        );
        assert!(registry.update(|registry, now| registry.begin_teardown(label, instance, now)));
    }
}

#[test]
fn a_repeated_prepare_does_not_restart_the_idle_clock_so_hovering_cannot_pin_memory() {
    let app = app_with_timer(FALLBACK_MS, IDLE_MS, false);
    let handle = app.handle().clone();
    prepared(&handle, AUDIO);
    let instance = instance_of(&handle, AUDIO);
    std::thread::sleep(Duration::from_millis(IDLE_MS * 6 / 10));
    tauri::async_runtime::block_on(prepare(&handle, AUDIO)).expect("hover again");
    std::thread::sleep(Duration::from_millis(IDLE_MS * 6 / 10));
    // 1.2 idle periods after the build, 0.6 after the second prepare: still due.
    let registry = shared(&handle).expect("registry");
    assert!(
        registry.update(|registry, now| registry.begin_teardown(AUDIO, instance, now)),
        "a prepare on an existing window leaves its teardown clock alone"
    );
}

#[test]
fn prepare_is_refused_during_exit_for_every_prewarmable_panel_and_builds_nothing() {
    let app = app();
    let handle = app.handle().clone();
    begin_exit(&handle);
    for label in PREWARMABLE {
        assert!(
            tauri::async_runtime::block_on(prepare(&handle, label)).is_err(),
            "{label}"
        );
        assert!(handle.get_webview_window(label).is_none(), "{label}");
    }
    assert_eq!(created(&handle), 0);
}

#[test]
fn authorize_prewarm_admits_only_the_decided_caller_panel_pairs() {
    use crate::shell_windows::{BOTTOM_BAR_LABEL, TOP_BAR_LABEL};
    let admitted = [
        (TOP_BAR_LABEL, PrewarmPanel::Audio, "audio-panel"),
        (TOP_BAR_LABEL, PrewarmPanel::Calendar, "calendar-panel"),
        (TOP_BAR_LABEL, PrewarmPanel::Tray, "tray-panel"),
        (
            BOTTOM_BAR_LABEL,
            PrewarmPanel::QuickLaunch,
            "quick-launch-panel",
        ),
    ];
    for (caller, panel, label) in admitted {
        assert_eq!(authorize_prewarm(caller, panel).expect("admitted"), label);
    }
    let callers = [
        TOP_BAR_LABEL,
        BOTTOM_BAR_LABEL,
        "audio-panel",
        "quick-launch-panel",
        "search-panel",
        "settings-panel",
        "secondary-bar-1",
        "",
    ];
    let panels = [
        PrewarmPanel::Audio,
        PrewarmPanel::Calendar,
        PrewarmPanel::Tray,
        PrewarmPanel::QuickLaunch,
    ];
    for caller in callers {
        for panel in panels {
            let allowed = admitted.iter().any(|(c, p, _)| {
                *c == caller && std::mem::discriminant(p) == std::mem::discriminant(&panel)
            });
            let outcome = authorize_prewarm(caller, panel);
            if allowed {
                assert!(outcome.is_ok(), "{caller}");
            } else {
                assert_eq!(
                    outcome.expect_err("refused").code,
                    IpcErrorCode::Unauthorized,
                    "{caller} may not warm {panel:?}"
                );
            }
        }
    }
}

#[test]
fn an_unauthorized_prewarm_builds_nothing_and_an_authorized_one_builds_one_hidden_window() {
    use crate::shell_windows::{BOTTOM_BAR_LABEL, TOP_BAR_LABEL};
    let app = app();
    let handle = app.handle().clone();
    let refused =
        tauri::async_runtime::block_on(prewarm(&handle, BOTTOM_BAR_LABEL, PrewarmPanel::Audio));
    assert_eq!(
        refused.expect_err("refused").code,
        IpcErrorCode::Unauthorized
    );
    let refused =
        tauri::async_runtime::block_on(prewarm(&handle, TOP_BAR_LABEL, PrewarmPanel::QuickLaunch));
    assert_eq!(
        refused.expect_err("refused").code,
        IpcErrorCode::Unauthorized
    );
    assert_eq!(created(&handle), 0, "a refused prewarm builds nothing");
    assert!(handle.get_webview_window(AUDIO).is_none());

    let warming = std::thread::spawn({
        let handle = handle.clone();
        move || tauri::async_runtime::block_on(prewarm(&handle, TOP_BAR_LABEL, PrewarmPanel::Audio))
    });
    wait_registered(&handle, AUDIO);
    report_ready(&handle, AUDIO);
    warming.join().expect("prewarm").expect("prewarmed");
    assert_eq!(created(&handle), 1);
    let query = shared(&handle).expect("registry").lock().query(AUDIO);
    assert!(
        query.exists && query.ready && !query.visible,
        "built, ready, never shown"
    );
    // A second hover is idempotent and the click that follows is delivered at once.
    tauri::async_runtime::block_on(prewarm(&handle, TOP_BAR_LABEL, PrewarmPanel::Audio))
        .expect("idempotent");
    let order = Arc::new(Mutex::new(Vec::new()));
    let started = Instant::now();
    assert_eq!(
        spawn_open(&handle, AUDIO, 4, order)
            .join()
            .expect("open")
            .expect("open"),
        Some(4)
    );
    assert!(started.elapsed() < Duration::from_millis(FALLBACK_MS / 4));
    assert_eq!(created(&handle), 1);
}

#[test]
fn prewarm_during_exit_is_refused_and_builds_nothing() {
    use crate::shell_windows::TOP_BAR_LABEL;
    let app = app();
    let handle = app.handle().clone();
    begin_exit(&handle);
    assert!(
        tauri::async_runtime::block_on(prewarm(&handle, TOP_BAR_LABEL, PrewarmPanel::Tray))
            .is_err()
    );
    assert_eq!(created(&handle), 0);
}

// ------------------------------------------------------------------ open-to-shown trace (menu open latency)

/// A process-wide debug capture of the lazy window module: the open job runs on the UI thread, so a
/// thread-local subscriber cannot see it.
fn trace_capture() -> &'static Arc<Mutex<Vec<u8>>> {
    use std::sync::OnceLock;
    static CAPTURE: OnceLock<Arc<Mutex<Vec<u8>>>> = OnceLock::new();
    CAPTURE.get_or_init(|| {
        struct Sink(Arc<Mutex<Vec<u8>>>);
        impl std::io::Write for Sink {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                self.0.lock().expect("capture").extend_from_slice(bytes);
                Ok(bytes.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let buffer = Arc::new(Mutex::new(Vec::new()));
        let sink = buffer.clone();
        tracing_subscriber::fmt()
            .with_env_filter(tracing_subscriber::EnvFilter::new(
                "jason_shell::lazy_windows=debug",
            ))
            .with_ansi(false)
            .with_writer(move || Sink(sink.clone()))
            .try_init()
            .expect("another global tracing subscriber is installed: the open-to-shown trace cannot be captured");
        buffer
    })
}

fn open_trace_lines(label: &str) -> Vec<String> {
    String::from_utf8_lossy(&trace_capture().lock().expect("capture"))
        .lines()
        .filter(|line| line.contains("lazy window open") && line.contains(label))
        .map(str::to_owned)
        .collect()
}

#[test]
fn the_open_job_traces_open_to_shown_ms_at_debug_level_and_cold_only_when_it_waited_for_a_build() {
    // Labels no other test opens, so their lines are this test's.
    let (created_by_open, prepared_first) = ("process-manager", "speech-history-panel");
    let _ = trace_capture();
    let app = app();
    let handle = app.handle().clone();
    let order = Arc::new(Mutex::new(Vec::new()));

    // An open that has to create the window is cold.
    let opener = spawn_open(&handle, created_by_open, 1, order.clone());
    wait_registered(&handle, created_by_open);
    report_ready(&handle, created_by_open);
    opener.join().expect("open").expect("open");
    wait_until("create path traced", || {
        !open_trace_lines(created_by_open).is_empty()
    });
    let line = open_trace_lines(created_by_open).remove(0);
    assert!(line.contains("DEBUG"), "debug level only: {line}");
    assert!(line.contains("open_to_shown_ms="), "{line}");
    assert!(line.contains("cold=true"), "{line}");

    // A click that arrives while a prewarm is still building the window waited for the build: cold.
    let preparing = {
        let handle = handle.clone();
        std::thread::spawn(move || tauri::async_runtime::block_on(prepare(&handle, prepared_first)))
    };
    wait_registered(&handle, prepared_first);
    let click = spawn_open(&handle, prepared_first, 2, order.clone());
    std::thread::sleep(Duration::from_millis(50));
    report_ready(&handle, prepared_first);
    click.join().expect("open").expect("open");
    preparing.join().expect("prepare").expect("prepared");
    wait_until("queued open traced", || {
        !open_trace_lines(prepared_first).is_empty()
    });
    let queued = open_trace_lines(prepared_first).remove(0);
    assert!(queued.contains("cold=true"), "{queued}");
    assert!(
        queued.contains("open_to_shown_ms="),
        "the wait for the build is part of the measured time: {queued}"
    );

    // An open on a ready window is warm.
    spawn_open(&handle, prepared_first, 3, order)
        .join()
        .expect("open")
        .expect("open");
    wait_until("ready open traced", || {
        open_trace_lines(prepared_first).len() >= 2
    });
    let warm = open_trace_lines(prepared_first).remove(1);
    assert!(
        warm.contains("open_to_shown_ms=") && warm.contains("cold=false"),
        "{warm}"
    );
}
