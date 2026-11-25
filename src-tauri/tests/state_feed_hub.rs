//! Tier 3 item 7: pure state-feed hub (RED until `src-tauri/src/state_feed/hub.rs` exists).
//!
//! # Contract for `src-tauri/src/state_feed/hub.rs`
//!
//! Included by path, exactly like `lazy_windows/policy.rs`: the module is `std` only (no `crate::`, no `tauri`,
//! no `windows`, no clock, no spawned threads). The glue (`state_feed/mod.rs`) owns Tauri `Channel`s, workers,
//! the clock (`Millis`, supplied by the caller) and all I/O. Every method is total (no panics on any input) and
//! never holds the hub lock while calling a `Sink` or a `Source`.
//!
//! ```text
//! pub type Millis = u64;
//! pub type Owner = u64;                 // renderer-chosen, nonzero
//! pub type InstanceId = u64;            // lazy window instance (0 for eager windows)
//! pub type TopicSpec = (&'static str, &'static [&'static str]);   // (topic, authorised window labels)
//! pub const IN_FLIGHT_WINDOW: usize = 2;
//! pub const STALL_MS: Millis = 15_000;
//!
//! pub struct Config { pub in_flight: usize, pub stall_ms: Millis }   // Config::DEFAULT = the two consts
//! pub enum ErrorCode { Unavailable, TooLarge, Failed }
//! pub enum CloseReason { Superseded, Stalled, Revoked, Shutdown }
//! pub enum Body<P> { Snapshot(P), Error(ErrorCode), Closed(CloseReason) }
//! pub struct Frame<P> { pub topic: &'static str, pub owner: Owner, pub epoch: u64, pub version: u64, pub body: Body<P> }
//! pub struct SinkClosed;                                            // Sink::send failure: subscriber is dropped
//! pub trait Sink<P>: Send { fn send(&mut self, frame: Frame<P>) -> Result<(), SinkClosed>; }
//! pub struct SourceError(pub ErrorCode);
//! pub trait Source<P>: Sync { fn snapshot(&self, topic: &'static str, label: &str) -> Result<P, SourceError>; }
//! pub enum SubscribeError { UnknownTopic, Unauthorized, InvalidOwner, StaleOwner, Duplicate, ShuttingDown }
//! pub struct Subscribed { pub epoch: u64, pub version: u64 }
//! pub struct Demand { pub topic: &'static str, pub active: bool }   // topic 0 -> 1 subscribers: true; 1 -> 0: false
//! pub struct Pumped { pub frames: usize, pub next_due: Option<Millis> }   // next_due: earliest stall deadline
//! pub enum Notified { Unknown, NoSubscribers, Pending }
//!
//! pub struct Hub<P> { .. }          // Send + Sync when P: Send
//! impl<P: Send + 'static> Hub<P> {
//!     pub fn new(config: Config, topics: &'static [TopicSpec]) -> Hub<P>;
//!     pub fn subscribe(&self, label: &str, instance: InstanceId, topic: &str, owner: Owner,
//!                      sink: Box<dyn Sink<P>>, now: Millis) -> Result<Subscribed, SubscribeError>;
//!     pub fn unsubscribe(&self, label: &str, topic: &str, owner: Owner) -> bool;   // matching owner only
//!     pub fn ack(&self, label: &str, topic: &str, owner: Owner, epoch: u64, version: u64, now: Millis) -> bool;
//!     pub fn notify(&self, topic: &str) -> Notified;          // version += 1
//!     pub fn reset_epoch(&self, topic: &str) -> Notified;     // epoch += 1, version = 0
//!     pub fn drop_window(&self, label: &str, instance: InstanceId) -> usize;
//!     pub fn pump(&self, topic: &str, source: &dyn Source<P>, now: Millis) -> Pumped;
//!     pub fn take_demand(&self) -> Vec<Demand>;               // drained in order
//!     pub fn shutdown(&self);                                 // idempotent
//!     pub fn subscriber_count(&self, topic: &str) -> usize;
//!     pub fn in_flight(&self, label: &str, topic: &str) -> Option<usize>;
//!     pub fn position(&self, topic: &str) -> Option<(u64, u64)>;   // current (epoch, version); initially (1, 0)
//! }
//! ```
//!
//! Semantics pinned below: subscribe queues an immediate snapshot that the next `pump` sends (no sink call from
//! `subscribe`); frames to one subscriber have strictly increasing keys; latest-wins coalescing; in-flight window
//! with cumulative ack; stall drop with `Closed(Stalled)`; owner tokens (duplicate, stale, superseding); per-topic
//! window authorisation; sink failure drops only that subscriber; window drop respects the instance id;
//! no subscribers means no source call and no wake; demand edges; shutdown; re-entrancy without deadlock.
#[path = "../src/state_feed/hub.rs"]
mod hub;

use hub::*;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;

const TOP: &str = "top-bar";
const BOTTOM: &str = "bottom-bar";
const AUDIO: &str = "audio-panel";

static TOPICS: &[TopicSpec] = &[("alpha", &[TOP, BOTTOM]), ("beta", &[AUDIO])];

// ---------------------------------------------------------------- test doubles

type Log = Arc<Mutex<Vec<Frame<String>>>>;

struct Recorder {
    log: Log,
    dead: Arc<AtomicBool>,
    /// Acks every snapshot immediately from inside `send` (a renderer that answers synchronously).
    auto_ack: Option<(Arc<Hub<String>>, &'static str)>,
}

impl Sink<String> for Recorder {
    fn send(&mut self, frame: Frame<String>) -> Result<(), SinkClosed> {
        if self.dead.load(Ordering::SeqCst) {
            return Err(SinkClosed);
        }
        let ack = frame.clone();
        self.log.lock().unwrap().push(frame);
        if let Some((hub, label)) = &self.auto_ack {
            if !matches!(ack.body, Body::Closed(_)) {
                hub.ack(label, ack.topic, ack.owner, ack.epoch, ack.version, 0);
            }
        }
        Ok(())
    }
}

struct Handle {
    log: Log,
    dead: Arc<AtomicBool>,
}

impl Handle {
    fn frames(&self) -> Vec<Frame<String>> {
        self.log.lock().unwrap().clone()
    }
    fn snapshots(&self) -> Vec<(u64, u64, String)> {
        self.frames()
            .into_iter()
            .filter_map(|frame| match frame.body {
                Body::Snapshot(value) => Some((frame.epoch, frame.version, value)),
                _ => None,
            })
            .collect()
    }
    fn versions(&self) -> Vec<(u64, u64)> {
        self.frames().iter().map(|f| (f.epoch, f.version)).collect()
    }
    fn last(&self) -> Frame<String> {
        self.frames().last().cloned().expect("a frame was sent")
    }
    fn kill(&self) {
        self.dead.store(true, Ordering::SeqCst);
    }
}

fn probe() -> (Box<dyn Sink<String>>, Handle) {
    let log: Log = Arc::default();
    let dead = Arc::new(AtomicBool::new(false));
    (
        Box::new(Recorder {
            log: log.clone(),
            dead: dead.clone(),
            auto_ack: None,
        }),
        Handle { log, dead },
    )
}

struct Store {
    values: Mutex<std::collections::HashMap<&'static str, String>>,
    calls: AtomicUsize,
    labels: Mutex<Vec<String>>,
    fail: Mutex<Option<ErrorCode>>,
    /// Called inside `snapshot` (re-entrancy probe).
    hook: Mutex<Option<Box<dyn Fn() + Send>>>,
}

impl Store {
    fn new() -> Arc<Store> {
        Arc::new(Store {
            values: Mutex::default(),
            calls: AtomicUsize::new(0),
            labels: Mutex::default(),
            fail: Mutex::default(),
            hook: Mutex::default(),
        })
    }
    fn set(&self, topic: &'static str, value: &str) {
        self.values.lock().unwrap().insert(topic, value.to_owned());
    }
    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

impl Source<String> for Store {
    fn snapshot(&self, topic: &'static str, label: &str) -> Result<String, SourceError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.labels.lock().unwrap().push(label.to_owned());
        if let Some(hook) = self.hook.lock().unwrap().as_ref() {
            hook();
        }
        if let Some(code) = *self.fail.lock().unwrap() {
            return Err(SourceError(code));
        }
        Ok(self
            .values
            .lock()
            .unwrap()
            .get(topic)
            .cloned()
            .unwrap_or_default())
    }
}

fn new_hub() -> Hub<String> {
    Hub::new(Config::DEFAULT, TOPICS)
}

fn sub(hub: &Hub<String>, label: &str, topic: &str, owner: Owner) -> Handle {
    let (sink, handle) = probe();
    hub.subscribe(label, 1, topic, owner, sink, 0)
        .unwrap_or_else(|e| panic!("subscribe {label}/{topic} failed: {e:?}"));
    handle
}

fn ack_all(hub: &Hub<String>, label: &str, topic: &str, owner: Owner, handle: &Handle) {
    let last = handle.last();
    assert!(hub.ack(label, topic, owner, last.epoch, last.version, 0));
}

// ---------------------------------------------------------------- immediate snapshot and ordering

#[test]
fn subscribe_queues_an_immediate_snapshot_that_the_first_pump_sends() {
    let hub = new_hub();
    let store = Store::new();
    store.set("alpha", "v0");
    let (sink, handle) = probe();
    let subscribed = hub.subscribe(TOP, 1, "alpha", 1, sink, 0).unwrap();
    assert_eq!(
        (subscribed.epoch, subscribed.version),
        hub.position("alpha").unwrap()
    );
    assert!(
        handle.frames().is_empty(),
        "subscribe never calls the sink itself"
    );
    assert_eq!(store.calls(), 0, "subscribe never calls the source itself");

    let pumped = hub.pump("alpha", &*store, 0);
    assert_eq!(pumped.frames, 1);
    let frame = handle.last();
    assert_eq!(frame.topic, "alpha");
    assert_eq!(frame.owner, 1);
    assert_eq!((frame.epoch, frame.version), hub.position("alpha").unwrap());
    assert_eq!(frame.body, Body::Snapshot("v0".to_owned()));
}

#[test]
fn a_late_subscriber_gets_the_current_version_not_a_replay() {
    let hub = new_hub();
    let store = Store::new();
    for _ in 0..7 {
        hub.notify("alpha");
    }
    store.set("alpha", "now");
    let handle = sub(&hub, TOP, "alpha", 1);
    hub.pump("alpha", &*store, 0);
    assert_eq!(handle.versions(), vec![hub.position("alpha").unwrap()]);
    assert_eq!(handle.snapshots()[0].1, 7);
}

#[test]
fn notified_changes_are_delivered_in_strictly_increasing_key_order() {
    let hub = new_hub();
    let store = Store::new();
    let handle = sub(&hub, TOP, "alpha", 1);
    hub.pump("alpha", &*store, 0);
    for step in 1..=20u64 {
        store.set("alpha", &format!("s{step}"));
        hub.notify("alpha");
        hub.pump("alpha", &*store, step);
        ack_all(&hub, TOP, "alpha", 1, &handle);
    }
    let keys = handle.versions();
    assert_eq!(keys.len(), 21);
    assert!(
        keys.windows(2).all(|pair| pair[0] < pair[1]),
        "keys must strictly increase: {keys:?}"
    );
    assert_eq!(handle.snapshots().last().unwrap().2, "s20");
}

#[test]
fn pump_only_serves_the_requested_topic() {
    let hub = new_hub();
    let store = Store::new();
    let alpha = sub(&hub, TOP, "alpha", 1);
    let beta = sub(&hub, AUDIO, "beta", 1);
    hub.pump("beta", &*store, 0);
    assert!(alpha.frames().is_empty());
    assert_eq!(beta.frames().len(), 1);
}

// ---------------------------------------------------------------- coalescing, window, ack

#[test]
fn latest_wins_coalescing_skips_intermediate_versions() {
    let hub = new_hub();
    let store = Store::new();
    let handle = sub(&hub, TOP, "alpha", 1);
    store.set("alpha", "a0");
    hub.pump("alpha", &*store, 0); // key (1,0), in flight 1
    store.set("alpha", "a1");
    hub.notify("alpha");
    hub.pump("alpha", &*store, 1); // key (1,1), in flight 2 (window full)
    for n in 2..=4 {
        store.set("alpha", &format!("a{n}"));
        hub.notify("alpha");
    }
    let calls_before = store.calls();
    hub.pump("alpha", &*store, 2);
    assert_eq!(
        store.calls(),
        calls_before,
        "a full window must not even produce a snapshot"
    );
    assert_eq!(handle.frames().len(), 2);

    ack_all(&hub, TOP, "alpha", 1, &handle); // cumulative ack frees both frames
    hub.pump("alpha", &*store, 3);
    let snapshots = handle.snapshots();
    assert_eq!(snapshots.len(), 3, "exactly one more frame: {snapshots:?}");
    assert_eq!(
        snapshots[2],
        (1, 4, "a4".to_owned()),
        "v2 and v3 were skipped"
    );
}

#[test]
fn in_flight_frames_never_exceed_the_window() {
    let hub = new_hub();
    let store = Store::new();
    let handle = sub(&hub, TOP, "alpha", 1);
    for _ in 0..50 {
        hub.notify("alpha");
        hub.pump("alpha", &*store, 0);
        assert!(hub.in_flight(TOP, "alpha").unwrap() <= IN_FLIGHT_WINDOW);
    }
    assert_eq!(handle.frames().len(), IN_FLIGHT_WINDOW);
}

#[test]
fn ack_is_cumulative_and_reports_whether_it_advanced() {
    let hub = new_hub();
    let store = Store::new();
    let handle = sub(&hub, TOP, "alpha", 1);
    hub.pump("alpha", &*store, 0);
    hub.notify("alpha");
    hub.pump("alpha", &*store, 1);
    assert_eq!(hub.in_flight(TOP, "alpha"), Some(2));
    assert!(hub.ack(TOP, "alpha", 1, 1, 0, 2), "acks the first frame");
    assert_eq!(hub.in_flight(TOP, "alpha"), Some(1));
    assert!(
        !hub.ack(TOP, "alpha", 1, 1, 0, 3),
        "repeating an ack changes nothing"
    );
    assert!(hub.ack(TOP, "alpha", 1, 1, 1, 4), "acks the second frame");
    assert_eq!(hub.in_flight(TOP, "alpha"), Some(0));
    assert!(
        !hub.ack(TOP, "alpha", 1, 1, 0, 5),
        "an older key never moves the position back"
    );
    assert_eq!(handle.frames().len(), 2);
}

#[test]
fn ack_beyond_what_was_sent_is_ignored() {
    let hub = new_hub();
    let store = Store::new();
    let _handle = sub(&hub, TOP, "alpha", 1);
    hub.pump("alpha", &*store, 0);
    assert!(!hub.ack(TOP, "alpha", 1, 1, 99, 1), "cannot ack the future");
    assert!(
        !hub.ack(TOP, "alpha", 1, 7, 0, 1),
        "cannot ack a future epoch"
    );
    assert_eq!(hub.in_flight(TOP, "alpha"), Some(1));
}

#[test]
fn ack_from_the_wrong_owner_window_or_topic_is_ignored() {
    let hub = new_hub();
    let store = Store::new();
    let _top = sub(&hub, TOP, "alpha", 5);
    hub.pump("alpha", &*store, 0);
    assert!(!hub.ack(TOP, "alpha", 4, 1, 0, 1), "older owner");
    assert!(
        !hub.ack(TOP, "alpha", 6, 1, 0, 1),
        "owner that never subscribed"
    );
    assert!(!hub.ack(BOTTOM, "alpha", 5, 1, 0, 1), "other window");
    assert!(!hub.ack(TOP, "beta", 5, 1, 0, 1), "other topic");
    assert!(
        !hub.ack("nobody", "nothing", 5, 1, 0, 1),
        "unknown everything is a no-op, not a panic"
    );
    assert_eq!(hub.in_flight(TOP, "alpha"), Some(1));
}

#[test]
fn a_slow_subscriber_does_not_delay_a_fast_one() {
    let hub = new_hub();
    let store = Store::new();
    let slow = sub(&hub, TOP, "alpha", 1);
    let fast = sub(&hub, BOTTOM, "alpha", 1);
    for step in 0..10u64 {
        store.set("alpha", &format!("s{step}"));
        hub.notify("alpha");
        hub.pump("alpha", &*store, step);
        ack_all(&hub, BOTTOM, "alpha", 1, &fast);
    }
    assert_eq!(
        slow.frames().len(),
        IN_FLIGHT_WINDOW,
        "slow one is parked at the window"
    );
    assert_eq!(
        fast.snapshots().last().unwrap().2,
        "s9",
        "fast one always had the latest"
    );
    assert_eq!(
        fast.versions().last(),
        hub.position("alpha").as_ref(),
        "fast one is current"
    );
}

#[test]
fn two_authorised_windows_see_the_same_key_sequence() {
    let hub = new_hub();
    let store = Store::new();
    let top = sub(&hub, TOP, "alpha", 1);
    let bottom = sub(&hub, BOTTOM, "alpha", 1);
    for step in 0..6u64 {
        store.set("alpha", &format!("s{step}"));
        hub.notify("alpha");
        hub.pump("alpha", &*store, step);
        ack_all(&hub, TOP, "alpha", 1, &top);
        ack_all(&hub, BOTTOM, "alpha", 1, &bottom);
    }
    assert_eq!(top.snapshots(), bottom.snapshots());
    assert_eq!(top.snapshots().len(), 6);
}

#[test]
fn source_is_called_once_per_subscribed_window_per_pump_with_that_label() {
    let hub = new_hub();
    let store = Store::new();
    let _top = sub(&hub, TOP, "alpha", 1);
    let _bottom = sub(&hub, BOTTOM, "alpha", 1);
    hub.pump("alpha", &*store, 0);
    assert_eq!(store.calls(), 2);
    let mut labels = store.labels.lock().unwrap().clone();
    labels.sort();
    assert_eq!(labels, vec![BOTTOM.to_owned(), TOP.to_owned()]);
}

// ---------------------------------------------------------------- stall, drop, reconnect

#[test]
fn a_subscriber_that_never_acks_is_dropped_at_the_stall_deadline_and_told() {
    let hub = new_hub();
    let store = Store::new();
    let stuck = sub(&hub, TOP, "alpha", 1);
    hub.pump("alpha", &*store, 1_000);
    hub.notify("alpha");
    let pumped = hub.pump("alpha", &*store, 2_000);
    assert_eq!(hub.in_flight(TOP, "alpha"), Some(2));
    assert_eq!(
        pumped.next_due,
        Some(1_000 + STALL_MS),
        "next_due is the stall deadline measured from the last ack or first unacked send"
    );
    let early = hub.pump("alpha", &*store, 1_000 + STALL_MS - 1);
    assert_eq!(hub.subscriber_count("alpha"), 1, "not yet");
    assert_eq!(early.next_due, Some(1_000 + STALL_MS));

    hub.take_demand();
    hub.pump("alpha", &*store, 1_000 + STALL_MS);
    assert_eq!(hub.subscriber_count("alpha"), 0);
    assert_eq!(stuck.last().body, Body::Closed(CloseReason::Stalled));
    assert_eq!(
        hub.take_demand(),
        vec![Demand {
            topic: "alpha",
            active: false
        }]
    );
}

#[test]
fn an_advancing_ack_restarts_the_stall_clock() {
    let hub = new_hub();
    let store = Store::new();
    let _handle = sub(&hub, TOP, "alpha", 1);
    hub.pump("alpha", &*store, 0); // (1,0) in flight, clock starts at 0
    hub.notify("alpha");
    hub.pump("alpha", &*store, 0); // (1,1) in flight, window full
    assert!(hub.ack(TOP, "alpha", 1, 1, 0, 10_000)); // progress at 10 s
    hub.notify("alpha");
    let pumped = hub.pump("alpha", &*store, 10_000); // (1,2) in flight, window full again
    assert_eq!(pumped.frames, 1);
    assert_eq!(pumped.next_due, Some(10_000 + STALL_MS));
    hub.pump("alpha", &*store, 10_000 + STALL_MS - 1);
    assert_eq!(
        hub.subscriber_count("alpha"),
        1,
        "measured from the last advancing ack, not from the first send"
    );
    hub.pump("alpha", &*store, 10_000 + STALL_MS);
    assert_eq!(hub.subscriber_count("alpha"), 0);
}

#[test]
fn an_idle_caught_up_subscriber_never_stalls() {
    let hub = new_hub();
    let store = Store::new();
    let handle = sub(&hub, TOP, "alpha", 1);
    hub.pump("alpha", &*store, 0);
    ack_all(&hub, TOP, "alpha", 1, &handle);
    let pumped = hub.pump("alpha", &*store, 10 * STALL_MS);
    assert_eq!(hub.subscriber_count("alpha"), 1);
    assert_eq!(
        pumped.next_due, None,
        "nothing pending, nothing to wake for"
    );
}

#[test]
fn reconnect_with_a_higher_owner_gets_one_current_snapshot_and_no_replay() {
    let hub = new_hub();
    let store = Store::new();
    let first = sub(&hub, TOP, "alpha", 1);
    hub.pump("alpha", &*store, 0);
    ack_all(&hub, TOP, "alpha", 1, &first);
    assert!(hub.unsubscribe(TOP, "alpha", 1));
    for _ in 0..5 {
        hub.notify("alpha");
    }
    store.set("alpha", "after");
    let second = sub(&hub, TOP, "alpha", 2);
    hub.pump("alpha", &*store, 1);
    assert_eq!(second.snapshots(), vec![(1, 5, "after".to_owned())]);
    assert_eq!(first.frames().len(), 1, "the old sink gets nothing more");
}

// ---------------------------------------------------------------- owner tokens

#[test]
fn zero_owner_is_rejected() {
    let hub = new_hub();
    let (sink, _) = probe();
    assert_eq!(
        hub.subscribe(TOP, 1, "alpha", 0, sink, 0).unwrap_err(),
        SubscribeError::InvalidOwner
    );
    assert_eq!(hub.subscriber_count("alpha"), 0);
}

#[test]
fn duplicate_subscribe_with_the_same_owner_changes_nothing() {
    let hub = new_hub();
    let store = Store::new();
    let original = sub(&hub, TOP, "alpha", 3);
    hub.pump("alpha", &*store, 0);
    let (sink, intruder) = probe();
    assert_eq!(
        hub.subscribe(TOP, 1, "alpha", 3, sink, 1).unwrap_err(),
        SubscribeError::Duplicate
    );
    assert_eq!(hub.subscriber_count("alpha"), 1);
    assert_eq!(hub.in_flight(TOP, "alpha"), Some(1), "state untouched");
    hub.notify("alpha");
    hub.pump("alpha", &*store, 2);
    assert!(intruder.frames().is_empty());
    assert_eq!(original.frames().len(), 2);
}

#[test]
fn a_lower_owner_cannot_replace_a_newer_subscription() {
    let hub = new_hub();
    let _newer = sub(&hub, TOP, "alpha", 9);
    let (sink, _) = probe();
    assert_eq!(
        hub.subscribe(TOP, 1, "alpha", 8, sink, 0).unwrap_err(),
        SubscribeError::StaleOwner
    );
    assert_eq!(hub.subscriber_count("alpha"), 1);
}

#[test]
fn a_higher_owner_supersedes_tells_the_old_sink_and_resets_in_flight() {
    let hub = new_hub();
    let store = Store::new();
    let old = sub(&hub, TOP, "alpha", 1);
    hub.pump("alpha", &*store, 0);
    hub.notify("alpha");
    hub.pump("alpha", &*store, 0);
    assert_eq!(hub.in_flight(TOP, "alpha"), Some(2));

    let new = sub(&hub, TOP, "alpha", 2);
    assert_eq!(old.last().body, Body::Closed(CloseReason::Superseded));
    assert_eq!(old.last().owner, 1);
    assert_eq!(
        hub.subscriber_count("alpha"),
        1,
        "still one subscription for (window, topic)"
    );
    assert_eq!(hub.in_flight(TOP, "alpha"), Some(0));
    hub.pump("alpha", &*store, 1);
    assert_eq!(new.frames().len(), 1);
    assert_eq!(new.last().owner, 2);
    // Superseding is not a 1 -> 0 -> 1 transition for the topic.
    assert_eq!(
        hub.take_demand(),
        vec![Demand {
            topic: "alpha",
            active: true
        }]
    );
}

#[test]
fn unsubscribe_only_acts_for_the_matching_owner() {
    let hub = new_hub();
    let store = Store::new();
    let live = sub(&hub, TOP, "alpha", 5);
    assert!(
        !hub.unsubscribe(TOP, "alpha", 4),
        "stale store cannot remove the newer one"
    );
    assert!(!hub.unsubscribe(BOTTOM, "alpha", 5), "other window");
    assert!(!hub.unsubscribe(TOP, "beta", 5), "other topic");
    assert_eq!(hub.subscriber_count("alpha"), 1);
    assert!(hub.unsubscribe(TOP, "alpha", 5));
    assert!(!hub.unsubscribe(TOP, "alpha", 5), "second time is a no-op");
    hub.notify("alpha");
    hub.pump("alpha", &*store, 0);
    assert!(live.frames().is_empty(), "no frames after unsubscribe");
}

// ---------------------------------------------------------------- authorisation

#[test]
fn subscribe_is_authorised_per_window_and_topic() {
    let hub = new_hub();
    let attempt = |label: &str, topic: &str| {
        let (sink, _) = probe();
        hub.subscribe(label, 1, topic, 1, sink, 0).map(|_| ())
    };
    assert_eq!(
        attempt("search-panel", "alpha"),
        Err(SubscribeError::Unauthorized)
    );
    assert_eq!(attempt(TOP, "beta"), Err(SubscribeError::Unauthorized));
    assert_eq!(attempt(AUDIO, "alpha"), Err(SubscribeError::Unauthorized));
    assert_eq!(
        attempt("top-bar2", "alpha"),
        Err(SubscribeError::Unauthorized),
        "prefix is not a match"
    );
    assert_eq!(
        attempt("snip-overlay-1", "alpha"),
        Err(SubscribeError::Unauthorized)
    );
    assert_eq!(attempt("", "alpha"), Err(SubscribeError::Unauthorized));
    assert_eq!(attempt(TOP, "gamma"), Err(SubscribeError::UnknownTopic));
    assert_eq!(attempt(TOP, ""), Err(SubscribeError::UnknownTopic));
    assert_eq!(attempt(TOP, "alpha"), Ok(()));
    assert_eq!(attempt(AUDIO, "beta"), Ok(()));
    assert_eq!(hub.subscriber_count("alpha"), 1);
    assert_eq!(hub.subscriber_count("beta"), 1);
}

#[test]
fn a_refused_subscribe_leaves_no_state_and_no_demand() {
    let hub = new_hub();
    let (sink, handle) = probe();
    let _ = hub.subscribe("search-panel", 1, "alpha", 1, sink, 0);
    assert_eq!(hub.subscriber_count("alpha"), 0);
    assert!(hub.take_demand().is_empty());
    assert!(handle.frames().is_empty());
}

// ---------------------------------------------------------------- epoch

#[test]
fn reset_epoch_restarts_versions_and_pushes_a_new_snapshot_to_every_subscriber() {
    let hub = new_hub();
    let store = Store::new();
    let top = sub(&hub, TOP, "alpha", 1);
    let bottom = sub(&hub, BOTTOM, "alpha", 1);
    for _ in 0..7 {
        hub.notify("alpha");
        hub.pump("alpha", &*store, 0);
        ack_all(&hub, TOP, "alpha", 1, &top);
        ack_all(&hub, BOTTOM, "alpha", 1, &bottom);
    }
    assert_eq!(hub.position("alpha"), Some((1, 7)));
    assert_eq!(hub.reset_epoch("alpha"), Notified::Pending);
    assert_eq!(hub.position("alpha"), Some((2, 0)));
    hub.pump("alpha", &*store, 1);
    for handle in [&top, &bottom] {
        assert_eq!(handle.versions().last(), Some(&(2, 0)));
        assert!(
            handle.versions().windows(2).all(|p| p[0] < p[1]),
            "tuple order across epochs"
        );
    }
    // An ack for the new epoch is accepted even though its version is below the old epoch's version.
    assert!(hub.ack(TOP, "alpha", 1, 2, 0, 2));
    assert_eq!(hub.in_flight(TOP, "alpha"), Some(0));
    // Late acks for the old epoch do not move the position back.
    assert!(!hub.ack(TOP, "alpha", 1, 1, 7, 3));
}

#[test]
fn reset_epoch_with_no_subscribers_is_cheap_and_silent() {
    let hub = new_hub();
    let store = Store::new();
    assert_eq!(hub.reset_epoch("alpha"), Notified::NoSubscribers);
    assert_eq!(hub.reset_epoch("nope"), Notified::Unknown);
    hub.pump("alpha", &*store, 0);
    assert_eq!(store.calls(), 0);
    assert_eq!(hub.position("alpha"), Some((2, 0)));
}

// ---------------------------------------------------------------- failures

#[test]
fn a_sink_failure_drops_only_that_subscriber_and_is_never_retried() {
    let hub = new_hub();
    let store = Store::new();
    let broken = sub(&hub, TOP, "alpha", 1);
    let healthy = sub(&hub, BOTTOM, "alpha", 1);
    hub.pump("alpha", &*store, 0);
    ack_all(&hub, TOP, "alpha", 1, &broken);
    ack_all(&hub, BOTTOM, "alpha", 1, &healthy);
    broken.kill();
    hub.take_demand();
    hub.notify("alpha");
    hub.pump("alpha", &*store, 1);
    assert_eq!(hub.subscriber_count("alpha"), 1);
    assert_eq!(hub.in_flight(TOP, "alpha"), None);
    assert_eq!(healthy.frames().len(), 2, "the other window is unaffected");
    assert!(hub.take_demand().is_empty(), "topic still has a subscriber");
    hub.notify("alpha");
    hub.pump("alpha", &*store, 2);
    assert_eq!(broken.frames().len(), 1, "never retried");
}

#[test]
fn losing_the_last_subscriber_to_a_sink_failure_emits_the_stop_demand() {
    let hub = new_hub();
    let store = Store::new();
    let only = sub(&hub, TOP, "alpha", 1);
    hub.pump("alpha", &*store, 0);
    ack_all(&hub, TOP, "alpha", 1, &only);
    only.kill();
    hub.take_demand();
    hub.notify("alpha");
    hub.pump("alpha", &*store, 1);
    assert_eq!(
        hub.take_demand(),
        vec![Demand {
            topic: "alpha",
            active: false
        }]
    );
}

#[test]
fn a_source_error_becomes_an_error_frame_keeps_the_subscription_and_retries_on_the_next_notify() {
    let hub = new_hub();
    let store = Store::new();
    let handle = sub(&hub, TOP, "alpha", 1);
    *store.fail.lock().unwrap() = Some(ErrorCode::Unavailable);
    hub.pump("alpha", &*store, 0);
    let frame = handle.last();
    assert_eq!(frame.body, Body::Error(ErrorCode::Unavailable));
    assert_eq!(frame.owner, 1);
    assert_eq!(hub.subscriber_count("alpha"), 1);
    assert_eq!(
        hub.in_flight(TOP, "alpha"),
        Some(1),
        "an error frame uses the window like any frame"
    );
    ack_all(&hub, TOP, "alpha", 1, &handle);

    *store.fail.lock().unwrap() = None;
    store.set("alpha", "recovered");
    hub.notify("alpha");
    hub.pump("alpha", &*store, 1);
    assert_eq!(handle.snapshots().last().unwrap().2, "recovered");
    assert!(handle.versions().windows(2).all(|p| p[0] < p[1]));
}

#[test]
fn error_codes_are_passed_through_verbatim() {
    let hub = new_hub();
    let store = Store::new();
    let handle = sub(&hub, TOP, "alpha", 1);
    *store.fail.lock().unwrap() = Some(ErrorCode::TooLarge);
    hub.pump("alpha", &*store, 0);
    assert_eq!(handle.last().body, Body::Error(ErrorCode::TooLarge));
}

// ---------------------------------------------------------------- window lifecycle

#[test]
fn dropping_a_window_removes_its_subscriptions_for_that_instance_only() {
    let hub = new_hub();
    let store = Store::new();
    let (old_sink, old) = probe();
    hub.subscribe(TOP, 7, "alpha", 1, old_sink, 0).unwrap();
    hub.pump("alpha", &*store, 0);
    // The window is destroyed and re-created (instance 8) and subscribes before the old destroy hook runs.
    let (new_sink, new) = probe();
    hub.subscribe(TOP, 8, "alpha", 2, new_sink, 1).unwrap();
    assert_eq!(
        hub.drop_window(TOP, 7),
        0,
        "the old instance is already gone (superseded)"
    );
    assert_eq!(hub.subscriber_count("alpha"), 1);
    assert_eq!(old.last().body, Body::Closed(CloseReason::Superseded));
    hub.pump("alpha", &*store, 2);
    assert_eq!(
        new.frames().len(),
        1,
        "the recreated window keeps its subscription"
    );
}

#[test]
fn dropping_a_window_removes_every_topic_it_held_and_reports_the_stop_demand() {
    let hub = new_hub();
    let (a, _) = probe();
    let (b, _) = probe();
    let (c, _) = probe();
    hub.subscribe(AUDIO, 3, "beta", 1, a, 0).unwrap();
    hub.subscribe(TOP, 3, "alpha", 1, b, 0).unwrap();
    hub.subscribe(BOTTOM, 4, "alpha", 1, c, 0).unwrap();
    hub.take_demand();
    assert_eq!(hub.drop_window(AUDIO, 3), 1);
    assert_eq!(hub.drop_window(TOP, 3), 1);
    assert_eq!(hub.drop_window(TOP, 3), 0, "idempotent");
    assert_eq!(hub.drop_window("nobody", 1), 0);
    assert_eq!(
        hub.subscriber_count("alpha"),
        1,
        "bottom-bar instance 4 is untouched"
    );
    assert_eq!(hub.subscriber_count("beta"), 0);
    assert_eq!(
        hub.take_demand(),
        vec![Demand {
            topic: "beta",
            active: false
        }]
    );
}

// ---------------------------------------------------------------- zero-subscriber laziness and demand

#[test]
fn with_no_subscribers_notify_does_no_work() {
    let hub = new_hub();
    let store = Store::new();
    for _ in 0..100 {
        assert_eq!(hub.notify("alpha"), Notified::NoSubscribers);
    }
    assert_eq!(hub.notify("unknown"), Notified::Unknown);
    let pumped = hub.pump("alpha", &*store, 0);
    assert_eq!(pumped.frames, 0);
    assert_eq!(pumped.next_due, None);
    assert_eq!(store.calls(), 0, "no subscriber, no snapshot");
    assert!(hub.take_demand().is_empty());
    assert_eq!(
        hub.position("alpha"),
        Some((1, 100)),
        "versions still count changes"
    );
}

#[test]
fn demand_edges_fire_exactly_on_zero_to_one_and_one_to_zero() {
    let hub = new_hub();
    let first = sub(&hub, TOP, "alpha", 1);
    let _second = sub(&hub, BOTTOM, "alpha", 1);
    assert_eq!(
        hub.take_demand(),
        vec![Demand {
            topic: "alpha",
            active: true
        }]
    );
    assert!(hub.unsubscribe(TOP, "alpha", 1));
    assert!(hub.take_demand().is_empty(), "one subscriber left");
    assert!(hub.unsubscribe(BOTTOM, "alpha", 1));
    assert_eq!(
        hub.take_demand(),
        vec![Demand {
            topic: "alpha",
            active: false
        }]
    );
    let _again = sub(&hub, TOP, "alpha", 2);
    assert_eq!(
        hub.take_demand(),
        vec![Demand {
            topic: "alpha",
            active: true
        }]
    );
    let _ = first;
}

#[test]
fn demand_is_tracked_per_topic() {
    let hub = new_hub();
    let _a = sub(&hub, TOP, "alpha", 1);
    let _b = sub(&hub, AUDIO, "beta", 1);
    assert_eq!(
        hub.take_demand(),
        vec![
            Demand {
                topic: "alpha",
                active: true
            },
            Demand {
                topic: "beta",
                active: true
            }
        ]
    );
}

// ---------------------------------------------------------------- concurrency and re-entrancy

#[test]
fn concurrent_publishers_never_lose_a_version_and_the_subscriber_converges() {
    let hub = Arc::new(new_hub());
    let store = Store::new();
    let handle = sub(&hub, TOP, "alpha", 1);
    let stop = Arc::new(AtomicBool::new(false));
    let pump = {
        let (hub, store, stop, log) =
            (hub.clone(), store.clone(), stop.clone(), handle.log.clone());
        thread::spawn(move || {
            while !stop.load(Ordering::SeqCst) {
                hub.pump("alpha", &*store, 0);
                let last = log.lock().unwrap().last().map(|f| (f.epoch, f.version));
                if let Some((epoch, version)) = last {
                    hub.ack(TOP, "alpha", 1, epoch, version, 0);
                }
                thread::yield_now();
            }
        })
    };
    let publishers: Vec<_> = (0..8)
        .map(|_| {
            let hub = hub.clone();
            thread::spawn(move || {
                for _ in 0..500 {
                    hub.notify("alpha");
                }
            })
        })
        .collect();
    for publisher in publishers {
        publisher.join().unwrap();
    }
    stop.store(true, Ordering::SeqCst);
    pump.join().unwrap();
    assert_eq!(
        hub.position("alpha"),
        Some((1, 4_000)),
        "no lost or duplicated version"
    );
    // Drain to the final state.
    for _ in 0..4 {
        hub.pump("alpha", &*store, 0);
        let last = handle.last();
        hub.ack(TOP, "alpha", 1, last.epoch, last.version, 0);
    }
    let keys = handle.versions();
    assert!(
        keys.windows(2).all(|p| p[0] < p[1]),
        "strictly increasing under concurrency"
    );
    assert_eq!(
        *keys.last().unwrap(),
        (1, 4_000),
        "converged on the final version"
    );
}

#[test]
fn a_source_may_call_notify_from_inside_snapshot_without_deadlock() {
    let hub = Arc::new(new_hub());
    let store = Store::new();
    let handle = sub(&hub, TOP, "alpha", 1);
    {
        let hub = hub.clone();
        *store.hook.lock().unwrap() = Some(Box::new(move || {
            hub.notify("alpha");
            hub.notify("beta");
        }));
    }
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    let worker = {
        let (hub, store) = (hub.clone(), store.clone());
        thread::spawn(move || {
            hub.pump("alpha", &*store, 0);
            done_tx.send(()).unwrap();
        })
    };
    done_rx
        .recv_timeout(std::time::Duration::from_secs(5))
        .expect("pump deadlocked: the hub lock was held while calling the source");
    worker.join().unwrap();
    assert_eq!(handle.frames().len(), 1);
    assert_eq!(
        hub.position("alpha").unwrap().1,
        1,
        "the re-entrant notify counted"
    );
}

#[test]
fn a_sink_may_ack_from_inside_send_without_deadlock() {
    let hub = Arc::new(new_hub());
    let store = Store::new();
    let log: Log = Arc::default();
    let sink = Recorder {
        log: log.clone(),
        dead: Arc::default(),
        auto_ack: Some((hub.clone(), TOP)),
    };
    hub.subscribe(TOP, 1, "alpha", 1, Box::new(sink), 0)
        .unwrap();
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    let worker = {
        let (hub, store) = (hub.clone(), store.clone());
        thread::spawn(move || {
            for _ in 0..10 {
                hub.notify("alpha");
                hub.pump("alpha", &*store, 0);
            }
            done_tx.send(()).unwrap();
        })
    };
    done_rx
        .recv_timeout(std::time::Duration::from_secs(5))
        .expect("pump deadlocked: the hub lock was held while calling the sink");
    worker.join().unwrap();
    assert_eq!(
        log.lock().unwrap().len(),
        10,
        "every change delivered because every frame was acked in-line"
    );
    assert_eq!(hub.in_flight(TOP, "alpha"), Some(0));
}

// ---------------------------------------------------------------- shutdown

#[test]
fn shutdown_closes_every_subscriber_stops_demand_and_rejects_new_work() {
    let hub = new_hub();
    let store = Store::new();
    let top = sub(&hub, TOP, "alpha", 1);
    let audio = sub(&hub, AUDIO, "beta", 1);
    hub.pump("alpha", &*store, 0);
    hub.take_demand();
    let calls = store.calls();

    hub.shutdown();
    assert_eq!(top.last().body, Body::Closed(CloseReason::Shutdown));
    assert_eq!(audio.last().body, Body::Closed(CloseReason::Shutdown));
    assert_eq!(hub.subscriber_count("alpha"), 0);
    assert_eq!(hub.subscriber_count("beta"), 0);
    let mut demand = hub.take_demand();
    demand.sort_by_key(|d| d.topic);
    assert_eq!(
        demand,
        vec![
            Demand {
                topic: "alpha",
                active: false
            },
            Demand {
                topic: "beta",
                active: false
            }
        ]
    );

    let (sink, late) = probe();
    assert_eq!(
        hub.subscribe(TOP, 1, "alpha", 2, sink, 0).unwrap_err(),
        SubscribeError::ShuttingDown
    );
    assert_eq!(hub.notify("alpha"), Notified::NoSubscribers);
    let pumped = hub.pump("alpha", &*store, 1);
    assert_eq!(pumped.frames, 0);
    assert_eq!(store.calls(), calls, "no source call after shutdown");
    assert!(late.frames().is_empty());

    let frames_after_first = (top.frames().len(), audio.frames().len());
    hub.shutdown();
    assert_eq!(
        (top.frames().len(), audio.frames().len()),
        frames_after_first,
        "idempotent: no second Closed"
    );
    assert!(hub.take_demand().is_empty());
}

#[test]
fn shutdown_tolerates_a_dead_sink() {
    let hub = new_hub();
    let handle = sub(&hub, TOP, "alpha", 1);
    handle.kill();
    hub.shutdown();
    assert_eq!(hub.subscriber_count("alpha"), 0);
}

// ---------------------------------------------------------------- a panic in a source or sink never wedges the hub
//
// The glue's dispatcher wraps pump in catch_unwind so one bad pump never leaves a subscribed topic without a
// worker. That is only sound if a panic that unwinds through the hub leaves it usable: poisoned locks are recovered,
// no frame is duplicated or lost for a healthy subscriber, and nothing deadlocks.

/// A source whose first read panics (the store behind it stays healthy: a panic never poisons a test double).
struct PanicsOnce {
    armed: AtomicBool,
    inner: Arc<Store>,
}

impl Source<String> for PanicsOnce {
    fn snapshot(&self, topic: &'static str, label: &str) -> Result<String, SourceError> {
        if self.armed.swap(false, Ordering::SeqCst) {
            panic!("source exploded");
        }
        self.inner.snapshot(topic, label)
    }
}

fn unwound<T>(run: impl FnOnce() -> T) -> bool {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)).is_err()
}

#[test]
fn a_source_panic_mid_pump_leaves_the_hub_usable_and_the_next_pump_serves_everyone_once() {
    let hub = new_hub();
    let store = Store::new();
    let first = sub(&hub, TOP, "alpha", 1);
    let second = sub(&hub, BOTTOM, "alpha", 1);
    let flaky = PanicsOnce {
        armed: AtomicBool::new(true),
        inner: store.clone(),
    };

    assert!(
        unwound(|| hub.pump("alpha", &flaky, 0)),
        "the panic propagates to the caller"
    );
    assert_eq!(
        hub.subscriber_count("alpha"),
        2,
        "a panic never drops a subscriber"
    );

    // Every other entry point still works on the (possibly poisoned) hub.
    assert_eq!(hub.notify("alpha"), Notified::Pending);
    assert_eq!(hub.position("alpha"), Some((1, 1)));
    assert!(
        !hub.ack(TOP, "alpha", 1, 9, 9, 0),
        "an ack beyond what was sent is still ignored"
    );
    let late = sub(&hub, AUDIO, "beta", 1);
    assert!(late.frames().is_empty(), "subscribe never calls a sink");
    assert!(hub.unsubscribe(AUDIO, "beta", 1));

    store.set("alpha", "after-panic");
    hub.pump("alpha", &flaky, 1);
    for handle in [&first, &second] {
        let snapshots = handle.snapshots();
        assert_eq!(
            snapshots.len(),
            1,
            "one frame per subscriber: none lost, none duplicated"
        );
        assert_eq!(
            snapshots[0].2, "after-panic",
            "the retry reads the current state"
        );
        assert_eq!(snapshots[0].0, 1);
        assert_eq!(
            snapshots[0].1, 1,
            "latest-wins: the missed key was never produced"
        );
    }
    assert!(hub.in_flight(TOP, "alpha").unwrap() <= IN_FLIGHT_WINDOW);
}

struct PanickingSink {
    armed: Arc<AtomicBool>,
    inner: Recorder,
}

impl Sink<String> for PanickingSink {
    fn send(&mut self, frame: Frame<String>) -> Result<(), SinkClosed> {
        if self.armed.swap(false, Ordering::SeqCst) {
            panic!("sink exploded");
        }
        self.inner.send(frame)
    }
}

#[test]
fn a_sink_panic_never_blocks_other_subscribers_and_a_cumulative_ack_unsticks_the_panicked_one() {
    let hub = new_hub();
    let store = Store::new();
    let log: Log = Arc::default();
    let sink = PanickingSink {
        armed: Arc::new(AtomicBool::new(true)),
        inner: Recorder {
            log: log.clone(),
            dead: Arc::new(AtomicBool::new(false)),
            auto_ack: None,
        },
    };
    hub.subscribe(TOP, 1, "alpha", 1, Box::new(sink), 0)
        .unwrap();
    let healthy = sub(&hub, BOTTOM, "alpha", 1);

    assert!(unwound(|| hub.pump("alpha", &*store, 0)));
    // The healthy subscriber is served by the next pump; the panicked one is never sent a duplicate key.
    hub.notify("alpha");
    hub.pump("alpha", &*store, 1);
    assert!(
        !healthy.frames().is_empty(),
        "a healthy subscriber is not starved by another's panic"
    );
    assert!(healthy.versions().windows(2).all(|pair| pair[0] < pair[1]));
    let delivered: Vec<_> = log
        .lock()
        .unwrap()
        .iter()
        .map(|f| (f.epoch, f.version))
        .collect();
    assert!(
        delivered.windows(2).all(|pair| pair[0] < pair[1]),
        "keys to the panicked sink stay strictly increasing: {delivered:?}"
    );
    assert!(
        hub.in_flight(TOP, "alpha").unwrap() <= IN_FLIGHT_WINDOW,
        "the window is never overdrawn"
    );

    // The reserved-but-undelivered frame only occupies a window slot: the next frame reaches the sink again and one
    // cumulative ack clears both, so the subscription is never stuck.
    assert!(
        !delivered.is_empty(),
        "the panicked subscriber is served again by the next pump"
    );
    let last = delivered.last().copied().unwrap();
    assert!(hub.ack(TOP, "alpha", 1, last.0, last.1, 2));
    assert_eq!(
        hub.in_flight(TOP, "alpha"),
        Some(0),
        "the ack also clears the frame that never arrived"
    );
    assert_eq!(hub.subscriber_count("alpha"), 2);
}

// ---------------------------------------------------------------- totality

#[test]
fn unknown_topics_and_labels_never_panic() {
    let hub = new_hub();
    let store = Store::new();
    assert_eq!(hub.position("nope"), None);
    assert_eq!(hub.in_flight(TOP, "nope"), None);
    assert_eq!(hub.subscriber_count("nope"), 0);
    assert_eq!(hub.pump("nope", &*store, 0).frames, 0);
    assert!(!hub.unsubscribe("x", "y", 1));
    assert!(!hub.ack("x", "y", 1, 1, 0, 0));
    assert_eq!(hub.drop_window("x", 0), 0);
}

#[test]
fn hub_is_send_and_sync_so_the_glue_can_share_it() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<Hub<String>>();
    let _ = OnceLock::<Hub<String>>::new();
}

// ---------------------------------------------------------------- glue seams: window instances, exit

#[test]
fn a_destroyed_and_recreated_window_resubscribes_cleanly_with_its_new_instance() {
    let hub = new_hub();
    let store = Store::new();
    // Order the glue guarantees: the Destroyed hook drops the old instance before the label can be created again.
    let (old_sink, old) = probe();
    hub.subscribe(AUDIO, 7, "beta", 41, old_sink, 0).unwrap();
    hub.pump("beta", &*store, 0);
    assert_eq!(
        hub.take_demand(),
        vec![Demand {
            topic: "beta",
            active: true
        }]
    );
    assert_eq!(hub.drop_window(AUDIO, 7), 1);
    assert_eq!(
        hub.take_demand(),
        vec![Demand {
            topic: "beta",
            active: false
        }]
    );

    // A fresh document of the same label restarts its owner counter at 1 (below the old window's owner).
    let (new_sink, new) = probe();
    hub.subscribe(AUDIO, 8, "beta", 1, new_sink, 1)
        .expect("an owner below the destroyed window's must be accepted");
    assert_eq!(
        hub.take_demand(),
        vec![Demand {
            topic: "beta",
            active: true
        }],
        "the topic works again for the new window"
    );
    hub.pump("beta", &*store, 1);
    assert_eq!(
        new.frames().len(),
        1,
        "immediate snapshot for the recreated window"
    );
    assert_eq!(
        old.frames().len(),
        1,
        "the destroyed window gets nothing more"
    );

    // The old window's late destroy hook (same instance as before) is a no-op for the new subscription.
    assert_eq!(hub.drop_window(AUDIO, 7), 0);
    assert_eq!(hub.subscriber_count("beta"), 1);
}

#[test]
fn eager_windows_use_instance_zero_and_are_only_dropped_as_instance_zero() {
    let hub = new_hub();
    let a = sub(&hub, TOP, "alpha", 1);
    assert_eq!(
        hub.drop_window(TOP, 5),
        0,
        "a lazy instance id never matches an eager subscription"
    );
    assert_eq!(hub.subscriber_count("alpha"), 1);
    assert_eq!(
        hub.drop_window(TOP, 1),
        1,
        "the helper subscribes with instance 1"
    );
    let _ = a;
}

#[test]
fn shutdown_returns_while_a_dispatcher_is_blocked_inside_a_source_and_that_pump_sends_nothing_afterwards(
) {
    let hub = Arc::new(new_hub());
    let handle = sub(&hub, TOP, "alpha", 1);
    let store = Store::new();
    let (entered_tx, entered_rx) = std::sync::mpsc::channel::<()>();
    let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
    let release_rx = Mutex::new(release_rx);
    *store.hook.lock().unwrap() = Some(Box::new(move || {
        let _ = entered_tx.send(());
        let _ = release_rx
            .lock()
            .unwrap()
            .recv_timeout(std::time::Duration::from_secs(10));
    }));
    let blocked = {
        let (hub, store) = (hub.clone(), store.clone());
        thread::spawn(move || hub.pump("alpha", &*store, 0))
    };
    entered_rx
        .recv_timeout(std::time::Duration::from_secs(5))
        .expect("the source was entered");

    let (done_tx, done_rx) = std::sync::mpsc::channel();
    let closer = {
        let hub = hub.clone();
        thread::spawn(move || {
            hub.shutdown();
            done_tx.send(()).unwrap();
        })
    };
    done_rx
        .recv_timeout(std::time::Duration::from_secs(2))
        .expect(
            "shutdown must not wait for a dispatcher stuck in a source (the exit budget is 3 s)",
        );
    closer.join().unwrap();
    assert_eq!(handle.last().body, Body::Closed(CloseReason::Shutdown));

    release_tx.send(()).unwrap();
    let pumped = blocked.join().unwrap();
    assert_eq!(
        pumped.frames, 0,
        "the released pump must not deliver after shutdown"
    );
    assert_eq!(
        handle.frames().len(),
        1,
        "only the Closed frame ever reached the sink"
    );
}
