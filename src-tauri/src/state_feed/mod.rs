//! Rust as the single source of truth: a generic versioned state feed.
//!
//! Rust code that changes shared state calls [`notify`] (O(1), never blocks, safe under any lock). A
//! subscribed window receives one immediate snapshot and then latest-wins snapshots over a Tauri `Channel`
//! with a bounded in-flight window (`ack_state`). The snapshot is produced by [`sources`] at send time on a
//! per-topic dispatcher worker, so coalescing is free, nothing sensitive is retained in the hub, and a topic
//! with no subscriber has no thread, no timer and no enumeration.
//!
//! * [`hub`]: the pure hub (keys, owner tokens, in-flight window, stall drop, demand edges, shutdown).
//! * [`topics`]: the topic inventory and its per-window authorization (the second enforcement of the
//!   per-window ACL in `ipc/commands.json`).
//! * [`sources`]: one adapter per topic that reads the existing store.
//!
//! Frames carry codes only on error or close, never messages or payload content; logging names topics,
//! versions and byte counts only.

mod hub;
mod sources;
mod topics;

use crate::ipc::wire::SafeU64;
use crate::ipc::IpcError;
use hub::{
    Body, CloseReason, Config, Demand, ErrorCode, Frame, Hub, InstanceId, Millis, Notified, Sink,
    SinkClosed, Source, SourceError, SubscribeError,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use tauri::ipc::Channel;
use tauri::{AppHandle, Manager, Runtime};

/// Every feed topic that has shipped. Mirrors [`topics::TOPICS`] exactly (unit test below).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "kebab-case")]
pub enum StateTopic {
    Settings,
    UiState,
    StackPins,
    TaskbarWindows,
    TaskbarLaunchers,
    Audio,
    TrayIcons,
    QuickCommandHistory,
    SpeechStatus,
    SpeechHistory,
    SpeechModel,
    Updater,
    SystemStatus,
    Media,
    VirtualDesktops,
    NotificationCenter,
    AudioPeak,
    IslandGlance,
}

impl StateTopic {
    pub const ALL: [StateTopic; 18] = [
        StateTopic::Settings,
        StateTopic::UiState,
        StateTopic::StackPins,
        StateTopic::TaskbarWindows,
        StateTopic::TaskbarLaunchers,
        StateTopic::Audio,
        StateTopic::TrayIcons,
        StateTopic::QuickCommandHistory,
        StateTopic::SpeechStatus,
        StateTopic::SpeechHistory,
        StateTopic::SpeechModel,
        StateTopic::Updater,
        StateTopic::SystemStatus,
        StateTopic::Media,
        StateTopic::VirtualDesktops,
        StateTopic::NotificationCenter,
        StateTopic::AudioPeak,
        StateTopic::IslandGlance,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            StateTopic::Settings => "settings",
            StateTopic::UiState => "ui-state",
            StateTopic::StackPins => "stack-pins",
            StateTopic::TaskbarWindows => "taskbar-windows",
            StateTopic::TaskbarLaunchers => "taskbar-launchers",
            StateTopic::Audio => "audio",
            StateTopic::TrayIcons => "tray-icons",
            StateTopic::QuickCommandHistory => "quick-command-history",
            StateTopic::SpeechStatus => "speech-status",
            StateTopic::SpeechHistory => "speech-history",
            StateTopic::SpeechModel => "speech-model",
            StateTopic::Updater => "updater",
            StateTopic::SystemStatus => "system-status",
            StateTopic::Media => "media",
            StateTopic::VirtualDesktops => "virtual-desktops",
            StateTopic::NotificationCenter => "notification-center",
            StateTopic::AudioPeak => "audio-peak",
            StateTopic::IslandGlance => "island-glance",
        }
    }

    fn from_name(name: &str) -> Option<StateTopic> {
        StateTopic::ALL
            .into_iter()
            .find(|topic| topic.name() == name)
    }

    /// Largest serialized frame payload of the topic; an oversize snapshot becomes `error{too_large}`.
    const fn max_frame_bytes(self) -> usize {
        match self {
            StateTopic::UiState => 1536 * 1024,
            StateTopic::StackPins | StateTopic::Audio => 64 * 1024,
            StateTopic::TaskbarWindows => 512 * 1024,
            StateTopic::Settings
            | StateTopic::TaskbarLaunchers
            | StateTopic::TrayIcons
            | StateTopic::SpeechHistory => 256 * 1024,
            // At most 100 entries of capped text (200 + 500 + 100 chars of up to 4 bytes each, plus a bounded id):
            // about 380 KiB worst case, pinned by `notification_center_model.rs`.
            StateTopic::NotificationCenter => 512 * 1024,
            // 20 runs x (16 KiB stdout + 16 KiB stderr + 256 transcript entries).
            StateTopic::QuickCommandHistory => 8 * 1024 * 1024,
            // One quantised float: `{"peak":0.37}`.
            StateTopic::AudioPeak => 1024,
            // One page, the units and a city name capped at 100 chars of up to 4 bytes.
            StateTopic::IslandGlance => 2 * 1024,
            StateTopic::SpeechStatus => 8 * 1024,
            StateTopic::SystemStatus => 8 * 1024,
            StateTopic::Media => 16 * 1024,
            // At most a few dozen desktops: ids and capped names.
            StateTopic::VirtualDesktops => 16 * 1024,
            StateTopic::SpeechModel | StateTopic::Updater => 16 * 1024,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum StateErrorCode {
    Unavailable,
    TooLarge,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum StateCloseReason {
    Superseded,
    Stalled,
    Revoked,
    Shutdown,
}

/// One Channel message. `kind` tells the renderer which body follows; keys order frames of one owner.
#[derive(Clone, Debug, Serialize, specta::Type)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum StateFrame {
    Snapshot {
        topic: StateTopic,
        owner: SafeU64,
        epoch: SafeU64,
        version: SafeU64,
        #[specta(type = specta_typescript::Unknown)]
        payload: Value,
    },
    Error {
        topic: StateTopic,
        owner: SafeU64,
        epoch: SafeU64,
        version: SafeU64,
        code: StateErrorCode,
    },
    Closed {
        topic: StateTopic,
        owner: SafeU64,
        epoch: SafeU64,
        version: SafeU64,
        reason: StateCloseReason,
    },
}

/// The key a subscription started at (the first snapshot follows on the channel).
#[derive(Clone, Copy, Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StateSubscribed {
    pub epoch: SafeU64,
    pub version: SafeU64,
}

fn frame_for_wire(frame: Frame<Value>) -> Option<StateFrame> {
    let topic = StateTopic::from_name(frame.topic)?;
    let (owner, epoch, version) = (
        SafeU64(frame.owner),
        SafeU64(frame.epoch),
        SafeU64(frame.version),
    );
    Some(match frame.body {
        Body::Snapshot(payload) => StateFrame::Snapshot {
            topic,
            owner,
            epoch,
            version,
            payload,
        },
        Body::Error(code) => StateFrame::Error {
            topic,
            owner,
            epoch,
            version,
            code: match code {
                ErrorCode::Unavailable => StateErrorCode::Unavailable,
                ErrorCode::TooLarge => StateErrorCode::TooLarge,
                ErrorCode::Failed => StateErrorCode::Failed,
            },
        },
        Body::Closed(reason) => StateFrame::Closed {
            topic,
            owner,
            epoch,
            version,
            reason: match reason {
                CloseReason::Superseded => StateCloseReason::Superseded,
                CloseReason::Stalled => StateCloseReason::Stalled,
                CloseReason::Revoked => StateCloseReason::Revoked,
                CloseReason::Shutdown => StateCloseReason::Shutdown,
            },
        },
    })
}

struct ChannelSink(Channel<StateFrame>);

impl Sink<Value> for ChannelSink {
    fn send(&mut self, frame: Frame<Value>) -> Result<(), SinkClosed> {
        let wire = frame_for_wire(frame).ok_or(SinkClosed)?;
        self.0.send(wire).map_err(|_| SinkClosed)
    }
}

/// Measures a payload without allocating a buffer.
struct Counter(usize);

impl std::io::Write for Counter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0 = self.0.saturating_add(buf.len());
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Runs one source read; a panic becomes an `unavailable` error (the worker survives, the next notify retries).
fn guarded_snapshot(
    topic: StateTopic,
    read: impl FnOnce() -> Result<Value, ErrorCode>,
) -> Result<Value, SourceError> {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(read)) {
        Ok(result) => result.map_err(SourceError),
        Err(_) => {
            tracing::error!(topic = topic.name(), "state source panicked");
            Err(SourceError(ErrorCode::Unavailable))
        }
    }
}

/// The hub's source: dispatches to [`sources`], enforces the frame cap and samples frame sizes.
struct AppSource<'a>(&'a AppHandle);

impl Source<Value> for AppSource<'_> {
    fn snapshot(&self, topic: &'static str, label: &str) -> Result<Value, SourceError> {
        let Some(topic) = StateTopic::from_name(topic) else {
            return Err(SourceError(ErrorCode::Failed));
        };
        // A panicking source must not kill the dispatcher: the subscriber gets an `unavailable` error frame
        // and the next notify retries.
        let value = guarded_snapshot(topic, || sources::snapshot(self.0, topic, label))?;
        let mut counter = Counter(0);
        if serde_json::to_writer(&mut counter, &value).is_err() {
            return Err(SourceError(ErrorCode::Failed));
        }
        if counter.0 > topic.max_frame_bytes() {
            tracing::warn!(
                topic = topic.name(),
                bytes = counter.0,
                "state frame over its cap"
            );
            return Err(SourceError(ErrorCode::TooLarge));
        }
        crate::observability::record_payload(
            crate::observability::stats::PayloadKind::StateFeed,
            &value,
        );
        Ok(value)
    }
}

/// Wakes one topic's dispatcher: a notify, an ack that freed window room, or a new subscription.
struct Worker {
    stopped: AtomicBool,
    woken: Mutex<bool>,
    signal: Condvar,
}

impl Worker {
    fn new() -> Worker {
        Worker {
            stopped: AtomicBool::new(false),
            woken: Mutex::new(false),
            signal: Condvar::new(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, bool> {
        self.woken
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    fn wake(&self) {
        *self.lock() = true;
        self.signal.notify_one();
    }

    fn stop(&self) {
        self.stopped.store(true, Ordering::Release);
        self.wake();
    }

    fn is_stopped(&self) -> bool {
        self.stopped.load(Ordering::Acquire)
    }

    fn clear(&self) {
        *self.lock() = false;
    }

    /// Sleeps until woken, stopped or `timeout` (forever when `None`).
    fn wait(&self, timeout: Option<Duration>) {
        let woken = self.lock();
        let ready = |woken: &mut bool| !*woken && !self.is_stopped();
        match timeout {
            Some(timeout) => drop(
                self.signal
                    .wait_timeout_while(woken, timeout, ready)
                    .unwrap_or_else(|poison| poison.into_inner()),
            ),
            None => drop(
                self.signal
                    .wait_while(woken, ready)
                    .unwrap_or_else(|poison| poison.into_inner()),
            ),
        }
    }
}

struct Shared {
    hub: Hub<Value>,
    origin: Instant,
    app: AppHandle,
    workers: Mutex<HashMap<&'static str, Arc<Worker>>>,
    /// Serialises "drain the demand edges, then start or stop workers" so edges apply in order.
    demand_gate: Mutex<()>,
    group: crate::shutdown_workers::WorkerGroup,
    shut_down: AtomicBool,
}

impl Shared {
    fn now(&self) -> Millis {
        u64::try_from(self.origin.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    fn workers(&self) -> MutexGuard<'_, HashMap<&'static str, Arc<Worker>>> {
        self.workers
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    fn wake(&self, topic: &str) {
        if let Some(worker) = self.workers().get(topic) {
            worker.wake();
        }
    }

    /// Starts a dispatcher on a topic's 0 -> 1 edge and stops it on 1 -> 0.
    fn apply_demand(self: &Arc<Self>) {
        let _gate = self
            .demand_gate
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        for Demand { topic, active } in self.hub.take_demand() {
            let Some(topic) = StateTopic::from_name(topic) else {
                continue;
            };
            if active {
                self.start_worker(topic);
            } else {
                // Take the worker out first: the `workers` guard must be gone before `demand_changed`, because a
                // stop hook may join a thread (the virtual desktop watcher) whose `notify` locks `workers`.
                let removed = self.workers().remove(topic.name());
                if let Some(worker) = removed {
                    worker.stop();
                    sources::demand_changed(&self.app, topic, false);
                }
            }
        }
    }

    fn start_worker(self: &Arc<Self>, topic: StateTopic) {
        if self.shut_down.load(Ordering::Acquire) {
            return;
        }
        let worker = Arc::new(Worker::new());
        if let Some(old) = self.workers().insert(topic.name(), worker.clone()) {
            old.stop();
        }
        sources::demand_changed(&self.app, topic, true);
        if let Some((epoch, version)) = self.hub.position(topic.name()) {
            tracing::debug!(
                topic = topic.name(),
                epoch,
                version,
                "state feed dispatcher starting"
            );
        }
        let shared = self.clone();
        let runner = worker.clone();
        if self
            .group
            .spawn(move || shared.run_worker(topic, &runner))
            .is_err()
        {
            tracing::warn!(
                topic = topic.name(),
                "state feed dispatcher could not start"
            );
            let removed = self.workers().remove(topic.name());
            drop(removed);
            // `demand_changed(true)` already started the topic's source (watcher, media worker); undo it.
            sources::demand_changed(&self.app, topic, false);
        }
    }

    /// The per-topic dispatcher: pump, then sleep until woken, until a stall deadline or until the next poll.
    fn run_worker(self: &Arc<Self>, topic: StateTopic, worker: &Worker) {
        let source = AppSource(&self.app);
        let poll = sources::poll_interval(topic);
        let mut next_poll = poll.map(|interval| Instant::now() + interval);
        loop {
            if worker.is_stopped() || self.shut_down.load(Ordering::Acquire) {
                return;
            }
            worker.clear();
            // The sources are guarded individually; this guard keeps the worker alive if the hub or a sink
            // ever panics, so one bad pump never leaves a subscribed topic with a dead dispatcher.
            let pumped = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                self.hub.pump(topic.name(), &source, self.now())
            }))
            .unwrap_or_else(|_| {
                tracing::error!(topic = topic.name(), "state feed pump panicked");
                hub::Pumped {
                    frames: 0,
                    next_due: None,
                }
            });
            // A stalled or failed subscriber may have emptied the topic: apply its stop edge.
            self.apply_demand();
            if worker.is_stopped() {
                return;
            }
            let stall = pumped
                .next_due
                .map(|due| Duration::from_millis(due.saturating_sub(self.now()).max(1)));
            let poll_wait = next_poll.map(|at| at.saturating_duration_since(Instant::now()));
            worker.wait(match (stall, poll_wait) {
                (Some(stall), Some(poll)) => Some(stall.min(poll)),
                (one, other) => one.or(other),
            });
            if let (Some(interval), Some(at)) = (poll, next_poll) {
                if Instant::now() >= at {
                    next_poll = Some(Instant::now() + interval);
                    let changed =
                        std::panic::catch_unwind(|| sources::poll(topic)).unwrap_or(false);
                    if !worker.is_stopped() && changed {
                        self.hub.notify(topic.name());
                    }
                }
            }
        }
    }

    fn shutdown(self: &Arc<Self>) {
        self.shut_down.store(true, Ordering::Release);
        self.hub.shutdown();
        let drained: Vec<_> = self.workers().drain().collect();
        for (_, worker) in &drained {
            worker.stop();
        }
        // Deliberate detach: only admission closes, nothing waits. A dispatcher may be inside a blocking source
        // (COM, UI Automation, disk), no stop can interrupt that, and the graceful exit's final lane ends the
        // process at its 3 s deadline whether or not a worker finished. Every other worker wakes, sees the stop
        // flag and returns on its own; no frame is produced after `hub.shutdown()` (pump is a no-op).
        let _ = self.group.close();
        self.apply_demand();
        // The drained workers never reach `apply_demand`'s stop edge, so their sources are told here, outside the
        // `workers` lock: a topic's stop hook (media session, status sampler, virtual desktop watcher) runs on exit.
        let _gate = self
            .demand_gate
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        for (name, _) in drained {
            if let Some(topic) = StateTopic::from_name(name) {
                sources::demand_changed(&self.app, topic, false);
            }
        }
    }
}

/// Managed state of the feed (cheap to clone out of the app).
pub(crate) struct StateFeed(Arc<Shared>);

/// `Hub::subscribe`'s second check for the dynamic `secondary-bar-<n>` family: the label grammar on exactly the
/// strip topics (`topics::topic_admits_label`) AND a registered, live strip (`secondary_bars::is_live`), so a
/// concrete label that the `secondary-bar-*` ACL glob admits but no live strip owns is refused.
fn admit_secondary_bar(topic: &str, label: &str) -> bool {
    topics::topic_admits_label(topic, label) && crate::secondary_bars::is_live(label)
}

/// Creates the feed. Call once from setup, before any window can subscribe.
pub(crate) fn install(app: &tauri::App) {
    let shared = Arc::new(Shared {
        hub: Hub::with_admission(Config::DEFAULT, topics::TOPICS, admit_secondary_bar),
        origin: Instant::now(),
        app: app.handle().clone(),
        workers: Mutex::new(HashMap::new()),
        demand_gate: Mutex::new(()),
        group: crate::shutdown_workers::WorkerGroup::default(),
        shut_down: AtomicBool::new(false),
    });
    app.manage(StateFeed(shared));
}

fn feed<R: Runtime>(app: &AppHandle<R>) -> Option<Arc<Shared>> {
    app.try_state::<StateFeed>().map(|state| state.0.clone())
}

/// Records that `topic`'s state changed. O(1) and non-blocking: no source call, no serialisation. Safe to
/// call while holding any lock, which is how commit order is kept equal to version order.
pub(crate) fn notify<R: Runtime>(app: &AppHandle<R>, topic: StateTopic) {
    if let Some(shared) = feed(app) {
        if shared.hub.notify(topic.name()) == Notified::Pending {
            shared.wake(topic.name());
        }
    }
}

/// True while at least one window is subscribed to `topic`.
pub(crate) fn has_subscribers<R: Runtime>(app: &AppHandle<R>, topic: StateTopic) -> bool {
    feed(app).is_some_and(|shared| shared.hub.subscriber_count(topic.name()) > 0)
}

/// A window instance was destroyed: its subscriptions go with it, and a topic that lost its last
/// subscriber stops working.
pub(crate) fn drop_window<R: Runtime>(app: &AppHandle<R>, label: &str, instance: InstanceId) {
    if let Some(shared) = feed(app) {
        if shared.hub.drop_window(label, instance) > 0 {
            shared.apply_demand();
        }
    }
}

/// Graceful exit: every subscriber gets `closed{shutdown}`, workers stop, later subscriptions are refused.
/// Never waits for a dispatcher. Topic stop hooks run here, and the virtual desktop watcher's join is bounded (its
/// wait is interruptible; at worst it finishes a 100 ms debounce).
pub(crate) fn shutdown(app: &AppHandle) {
    if let Some(shared) = feed(app) {
        shared.shutdown();
    }
}

fn map_subscribe_error(error: SubscribeError) -> IpcError {
    match error {
        SubscribeError::Unauthorized => {
            IpcError::unauthorized("Unauthorized caller for this state topic")
        }
        SubscribeError::UnknownTopic => IpcError::not_found("Unknown state topic"),
        SubscribeError::InvalidOwner => IpcError::invalid("State owner must be nonzero"),
        SubscribeError::Duplicate => IpcError::invalid("This state subscription already exists"),
        SubscribeError::StaleOwner => IpcError::stale("A newer state subscription exists"),
        SubscribeError::ShuttingDown => IpcError::unavailable("JasonShell is exiting"),
    }
}

/// Subscribes the calling window to `topic`. The caller label comes from the webview, never from a
/// payload. The first snapshot follows on `channel` without any event.
#[tauri::command]
#[specta::specta]
pub fn subscribe_state(
    window: tauri::WebviewWindow,
    topic: StateTopic,
    owner: SafeU64,
    channel: Channel<StateFrame>,
) -> Result<StateSubscribed, IpcError> {
    crate::ipc::policy::authorize(&window, "subscribe_state")?;
    let app = window.app_handle();
    if crate::graceful_exit::is_exit_accepted(app) {
        return Err(IpcError::unavailable("JasonShell is exiting"));
    }
    // The updater status was read by commands that each verified the registered Settings window instance; the
    // feed keeps that check (a label alone is not the live Settings window).
    #[cfg(windows)]
    if topic == StateTopic::Updater {
        crate::windows_key_hook::authorize_settings_instance(&window, app)
            .map_err(IpcError::unauthorized)?;
    }
    let shared = feed(app).ok_or_else(|| IpcError::unavailable("State feed is not installed"))?;
    let instance = crate::lazy_windows::instance_of(app, window.label());
    let subscribed = shared
        .hub
        .subscribe(
            window.label(),
            instance,
            topic.name(),
            owner.0,
            Box::new(ChannelSink(channel)),
            shared.now(),
        )
        .map_err(map_subscribe_error)?;
    shared.apply_demand();
    shared.wake(topic.name());
    Ok(StateSubscribed {
        epoch: SafeU64(subscribed.epoch),
        version: SafeU64(subscribed.version),
    })
}

/// Cumulative acknowledgement of every frame up to `(epoch, version)`.
#[tauri::command]
#[specta::specta]
pub fn ack_state(
    window: tauri::WebviewWindow,
    topic: StateTopic,
    owner: SafeU64,
    epoch: SafeU64,
    version: SafeU64,
) -> Result<(), IpcError> {
    crate::ipc::policy::authorize(&window, "ack_state")?;
    if let Some(shared) = feed(window.app_handle()) {
        let advanced = shared.hub.ack(
            window.label(),
            topic.name(),
            owner.0,
            epoch.0,
            version.0,
            shared.now(),
        );
        if advanced {
            shared.wake(topic.name());
        }
    }
    Ok(())
}

/// Ends the subscription of `owner` (a stale owner cannot remove a newer subscription).
#[tauri::command]
#[specta::specta]
pub fn unsubscribe_state(
    window: tauri::WebviewWindow,
    topic: StateTopic,
    owner: SafeU64,
) -> Result<(), IpcError> {
    crate::ipc::policy::authorize(&window, "unsubscribe_state")?;
    if let Some(shared) = feed(window.app_handle()) {
        if shared
            .hub
            .unsubscribe(window.label(), topic.name(), owner.0)
        {
            shared.apply_demand();
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_topic_mirrors_the_inventory_exactly() {
        let names: Vec<&str> = StateTopic::ALL.iter().map(|topic| topic.name()).collect();
        let inventory: Vec<&str> = topics::TOPICS.iter().map(|(name, _)| *name).collect();
        assert_eq!(names, inventory);
        for topic in StateTopic::ALL {
            let wire = serde_json::to_string(&topic).expect("serialize topic");
            assert_eq!(wire, format!("\"{}\"", topic.name()));
            assert_eq!(StateTopic::from_name(topic.name()), Some(topic));
        }
    }

    #[test]
    fn every_authorised_window_is_a_known_surface() {
        for (name, windows) in topics::TOPICS {
            for window in *windows {
                assert!(
                    crate::contracts::surfaces::ALL.contains(window),
                    "{name} authorises unknown window {window}"
                );
            }
        }
    }

    #[test]
    fn wire_frames_use_kind_tags_and_snake_case_codes() {
        let frame = frame_for_wire(Frame {
            topic: "audio",
            owner: 3,
            epoch: 1,
            version: 7,
            body: Body::Error(ErrorCode::TooLarge),
        })
        .expect("known topic");
        let json = serde_json::to_value(frame).expect("serialize");
        assert_eq!(
            json,
            serde_json::json!({"kind":"error","topic":"audio","owner":3,"epoch":1,"version":7,"code":"too_large"})
        );
        let closed = frame_for_wire(Frame {
            topic: "ui-state",
            owner: 1,
            epoch: 2,
            version: 0,
            body: Body::Closed(CloseReason::Shutdown),
        })
        .expect("known topic");
        assert_eq!(
            serde_json::to_value(closed).expect("serialize")["reason"],
            "shutdown"
        );
        assert!(frame_for_wire(Frame {
            topic: "nope",
            owner: 1,
            epoch: 1,
            version: 0,
            body: Body::<Value>::Closed(CloseReason::Stalled),
        })
        .is_none());
    }

    #[test]
    fn a_panicking_source_becomes_an_unavailable_error_and_the_next_read_works() {
        let failed = guarded_snapshot(StateTopic::Audio, || panic!("source blew up"));
        assert_eq!(failed, Err(SourceError(ErrorCode::Unavailable)));
        let again = guarded_snapshot(StateTopic::Audio, || Ok(serde_json::json!(1)));
        assert_eq!(again, Ok(serde_json::json!(1)));
    }

    #[test]
    fn worker_wake_is_never_lost_and_stop_ends_the_wait() {
        let worker = Worker::new();
        worker.wake();
        worker.wait(Some(Duration::from_secs(5)));
        worker.clear();
        let started = Instant::now();
        worker.wait(Some(Duration::from_millis(20)));
        assert!(started.elapsed() >= Duration::from_millis(15));
        worker.stop();
        worker.wait(None);
        assert!(worker.is_stopped());
    }
}
