//! The pure state-feed hub: `(epoch, version)` keys, per-subscriber latest-wins delivery with a bounded
//! in-flight window, owner tokens, per-topic window authorization, demand edges and shutdown.
//!
//! `std` only (no `tauri`, no `windows`, no `crate::` imports, no clock, no threads), so the integration
//! test `tests/state_feed_hub.rs` includes this file by path. The glue (`state_feed/mod.rs`) owns the Tauri
//! `Channel`s, the dispatcher workers and the clock (`Millis`, supplied by the caller).
//!
//! # Notify + pull-at-send
//!
//! Publishers call [`Hub::notify`] (O(1), never serialises, safe under any lock). The dispatcher calls
//! [`Hub::pump`], which asks the [`Source`] for a snapshot only at send time: N notifies while a frame is in
//! flight collapse into one snapshot, nothing sensitive is retained here, and with no subscriber nothing is
//! produced at all.
//!
//! # Locking
//!
//! The hub lock is never held while a [`Source`] or [`Sink`] runs. A source may call `notify` from inside
//! `snapshot`, and a sink may call `ack` from inside `send`. `pump` calls are serialised by a separate gate so
//! frames to one subscriber leave in key order.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard};

pub type Millis = u64;
/// Renderer-chosen subscription token: nonzero and strictly increasing per window document.
pub type Owner = u64;
/// Lazy window instance id (0 for an eager window).
pub type InstanceId = u64;
/// `(topic, authorised window labels)`.
pub type TopicSpec = (&'static str, &'static [&'static str]);

/// Unacknowledged frames allowed per subscriber.
pub const IN_FLIGHT_WINDOW: usize = 2;
/// A full window with no advancing ack for this long drops the subscriber.
pub const STALL_MS: Millis = 15_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Config {
    pub in_flight: usize,
    pub stall_ms: Millis,
}

impl Config {
    pub const DEFAULT: Config = Config {
        in_flight: IN_FLIGHT_WINDOW,
        stall_ms: STALL_MS,
    };
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorCode {
    Unavailable,
    TooLarge,
    // The glue's sources construct it; the integration test that includes this file by path does not.
    #[cfg_attr(test, allow(dead_code))]
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseReason {
    Superseded,
    Stalled,
    /// A window lost its authorization for a topic. Reserved wire value: grants are static per build, so
    /// nothing produces it today; the renderer treats it like a stall (resubscribe, then be refused).
    #[allow(dead_code)]
    Revoked,
    Shutdown,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Body<P> {
    Snapshot(P),
    Error(ErrorCode),
    Closed(CloseReason),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Frame<P> {
    pub topic: &'static str,
    pub owner: Owner,
    pub epoch: u64,
    pub version: u64,
    pub body: Body<P>,
}

/// A sink that can no longer deliver: its subscriber is dropped and never retried.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SinkClosed;

pub trait Sink<P>: Send {
    fn send(&mut self, frame: Frame<P>) -> Result<(), SinkClosed>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SourceError(pub ErrorCode);

pub trait Source<P>: Sync {
    fn snapshot(&self, topic: &'static str, label: &str) -> Result<P, SourceError>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubscribeError {
    UnknownTopic,
    Unauthorized,
    InvalidOwner,
    StaleOwner,
    Duplicate,
    ShuttingDown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Subscribed {
    pub epoch: u64,
    pub version: u64,
}

/// A topic went from no subscriber to one (`active`) or from one to none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Demand {
    pub topic: &'static str,
    pub active: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pumped {
    /// Frames delivered to a sink by this pump.
    pub frames: usize,
    /// Earliest stall deadline of a full subscriber, so a worker sleeps exactly that long.
    pub next_due: Option<Millis>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Notified {
    Unknown,
    NoSubscribers,
    Pending,
}

type SharedSink<P> = Arc<Mutex<Box<dyn Sink<P>>>>;
type Key = (u64, u64);

struct Sub<P> {
    id: u64,
    label: String,
    instance: InstanceId,
    owner: Owner,
    sink: SharedSink<P>,
    sent: Option<Key>,
    acked: Option<Key>,
    out: VecDeque<Key>,
    progress_at: Millis,
}

struct Topic<P> {
    name: &'static str,
    windows: &'static [&'static str],
    epoch: u64,
    version: u64,
    subs: Vec<Sub<P>>,
}

struct Inner<P> {
    topics: Vec<Topic<P>>,
    demand: Vec<Demand>,
    shutdown: bool,
    next_id: u64,
}

/// Extra per-`(topic, label)` admission for labels a static table cannot list (the dynamic `secondary-bar-<n>`
/// family). Called with the hub lock held: it must be quick and must never call back into the hub.
pub type Admission = fn(topic: &str, label: &str) -> bool;

#[allow(dead_code)] // `Hub::new`, used by tests/state_feed_hub.rs (the shell builds `with_admission`)
fn exact_only(_topic: &str, _label: &str) -> bool {
    false
}

pub struct Hub<P> {
    config: Config,
    inner: Mutex<Inner<P>>,
    gate: Mutex<()>,
    admit: Admission,
}

fn relock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // A poisoned lock only means a panic elsewhere; every transition below leaves the state consistent.
    mutex.lock().unwrap_or_else(|poison| poison.into_inner())
}

impl<P: Send + 'static> Hub<P> {
    /// A hub whose windows are exactly the table's.
    #[allow(dead_code)] // tests/state_feed_hub.rs; the shell builds `with_admission`
    pub fn new(config: Config, topics: &'static [TopicSpec]) -> Hub<P> {
        Self::with_admission(config, topics, exact_only)
    }

    /// A hub that also admits whatever `admit` accepts (on top of the exact table).
    pub fn with_admission(
        config: Config,
        topics: &'static [TopicSpec],
        admit: Admission,
    ) -> Hub<P> {
        let topics = topics
            .iter()
            .map(|(name, windows)| Topic {
                name,
                windows,
                epoch: 1,
                version: 0,
                subs: Vec::new(),
            })
            .collect();
        Hub {
            config,
            inner: Mutex::new(Inner {
                topics,
                demand: Vec::new(),
                shutdown: false,
                next_id: 1,
            }),
            gate: Mutex::new(()),
            admit,
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner<P>> {
        relock(&self.inner)
    }

    fn closed(topic: &Topic<P>, sub: &Sub<P>, reason: CloseReason) -> (SharedSink<P>, Frame<P>) {
        (
            sub.sink.clone(),
            Frame {
                topic: topic.name,
                owner: sub.owner,
                epoch: topic.epoch,
                version: topic.version,
                body: Body::Closed(reason),
            },
        )
    }

    /// Best-effort delivery of closing frames, always outside the hub lock.
    fn deliver(list: Vec<(SharedSink<P>, Frame<P>)>) {
        for (sink, frame) in list {
            let _ = relock(&sink).send(frame);
        }
    }

    /// Records the 1 -> 0 edge of `ti` after subscribers were removed (`was` = count before).
    fn edge(inner: &mut Inner<P>, ti: usize, was: usize) {
        let topic = &inner.topics[ti];
        if was > 0 && topic.subs.is_empty() {
            let name = topic.name;
            inner.demand.push(Demand {
                topic: name,
                active: false,
            });
        }
    }

    /// Registers `(label, topic)` and queues one immediate snapshot for the next `pump`. A higher owner
    /// supersedes the old subscription (its sink receives `Closed(Superseded)`). No source or sink call
    /// happens except that closing frame, after the hub lock is released.
    pub fn subscribe(
        &self,
        label: &str,
        instance: InstanceId,
        topic: &str,
        owner: Owner,
        sink: Box<dyn Sink<P>>,
        _now: Millis,
    ) -> Result<Subscribed, SubscribeError> {
        let mut guard = self.lock();
        if guard.shutdown {
            return Err(SubscribeError::ShuttingDown);
        }
        if owner == 0 {
            return Err(SubscribeError::InvalidOwner);
        }
        let id = guard.next_id;
        let inner = &mut *guard;
        let Some(entry) = inner.topics.iter_mut().find(|entry| entry.name == topic) else {
            return Err(SubscribeError::UnknownTopic);
        };
        if !entry.windows.contains(&label) && !(self.admit)(topic, label) {
            return Err(SubscribeError::Unauthorized);
        }
        let mut close = Vec::new();
        let was_empty = entry.subs.is_empty();
        if let Some(position) = entry.subs.iter().position(|sub| sub.label == label) {
            let old = &entry.subs[position];
            if old.owner == owner {
                return Err(SubscribeError::Duplicate);
            }
            if old.owner > owner {
                return Err(SubscribeError::StaleOwner);
            }
            let old = entry.subs.remove(position);
            close.push(Self::closed(entry, &old, CloseReason::Superseded));
        }
        entry.subs.push(Sub {
            id,
            label: label.to_owned(),
            instance,
            owner,
            sink: Arc::new(Mutex::new(sink)),
            sent: None,
            acked: None,
            out: VecDeque::new(),
            progress_at: 0,
        });
        let subscribed = Subscribed {
            epoch: entry.epoch,
            version: entry.version,
        };
        if was_empty {
            let name = entry.name;
            inner.demand.push(Demand {
                topic: name,
                active: true,
            });
        }
        inner.next_id += 1;
        drop(guard);
        Self::deliver(close);
        Ok(subscribed)
    }

    /// Removes the subscription only when `owner` matches the live one, so a stale store cannot remove a
    /// newer subscription.
    pub fn unsubscribe(&self, label: &str, topic: &str, owner: Owner) -> bool {
        let mut guard = self.lock();
        let Some(ti) = guard.topics.iter().position(|entry| entry.name == topic) else {
            return false;
        };
        let was = guard.topics[ti].subs.len();
        let Some(position) = guard.topics[ti]
            .subs
            .iter()
            .position(|sub| sub.label == label && sub.owner == owner)
        else {
            return false;
        };
        guard.topics[ti].subs.remove(position);
        Self::edge(&mut guard, ti, was);
        true
    }

    /// Cumulative ack. Returns true when it advanced the acked position (the caller should wake the
    /// dispatcher: the window may have room again). An ack above what was sent, from another owner, or not
    /// advancing is ignored.
    pub fn ack(
        &self,
        label: &str,
        topic: &str,
        owner: Owner,
        epoch: u64,
        version: u64,
        now: Millis,
    ) -> bool {
        let mut guard = self.lock();
        let Some(entry) = guard.topics.iter_mut().find(|entry| entry.name == topic) else {
            return false;
        };
        let Some(sub) = entry
            .subs
            .iter_mut()
            .find(|sub| sub.label == label && sub.owner == owner)
        else {
            return false;
        };
        let key = (epoch, version);
        if sub.sent.is_none_or(|sent| key > sent) {
            return false;
        }
        if sub.acked.is_some_and(|acked| key <= acked) {
            return false;
        }
        sub.out.retain(|pending| *pending > key);
        sub.acked = Some(key);
        sub.progress_at = now;
        true
    }

    /// `version += 1`. O(1): no serialisation, no source call, no wake by itself.
    pub fn notify(&self, topic: &str) -> Notified {
        let mut guard = self.lock();
        let Some(entry) = guard.topics.iter_mut().find(|entry| entry.name == topic) else {
            return Notified::Unknown;
        };
        entry.version += 1;
        if entry.subs.is_empty() {
            Notified::NoSubscribers
        } else {
            Notified::Pending
        }
    }

    /// `epoch += 1`, `version = 0`: the source history was invalidated, every subscriber gets a fresh snapshot.
    ///
    /// No topic needs it today: every source here is read at send time and its version only grows (a store
    /// reload, rollback or history clear does not exist in this app). It stays a pinned part of the hub contract
    /// (`tests/state_feed_hub.rs`, which includes this file) for a future topic whose source can rewind; the glue
    /// exposes no producer until one does.
    #[allow(dead_code)]
    pub fn reset_epoch(&self, topic: &str) -> Notified {
        let mut guard = self.lock();
        let Some(entry) = guard.topics.iter_mut().find(|entry| entry.name == topic) else {
            return Notified::Unknown;
        };
        entry.epoch += 1;
        entry.version = 0;
        if entry.subs.is_empty() {
            Notified::NoSubscribers
        } else {
            Notified::Pending
        }
    }

    /// Removes the subscriptions of one window instance only, so a late destroy of an old window never
    /// kills the subscription of a recreated window with the same label.
    pub fn drop_window(&self, label: &str, instance: InstanceId) -> usize {
        let mut guard = self.lock();
        let mut dropped = 0;
        for ti in 0..guard.topics.len() {
            let was = guard.topics[ti].subs.len();
            guard.topics[ti].subs.retain(|sub| {
                let hit = sub.label == label && sub.instance == instance;
                if hit {
                    dropped += 1;
                }
                !hit
            });
            Self::edge(&mut guard, ti, was);
        }
        dropped
    }

    /// Drains the demand edges recorded since the last call, in order.
    pub fn take_demand(&self) -> Vec<Demand> {
        std::mem::take(&mut self.lock().demand)
    }

    /// Best-effort `Closed(Shutdown)` to every sink, removes everything and rejects later subscriptions.
    /// Idempotent.
    pub fn shutdown(&self) {
        let mut guard = self.lock();
        if guard.shutdown {
            return;
        }
        guard.shutdown = true;
        let mut close = Vec::new();
        for ti in 0..guard.topics.len() {
            let was = guard.topics[ti].subs.len();
            for sub in std::mem::take(&mut guard.topics[ti].subs) {
                close.push(Self::closed(&guard.topics[ti], &sub, CloseReason::Shutdown));
            }
            Self::edge(&mut guard, ti, was);
        }
        drop(guard);
        Self::deliver(close);
    }

    pub fn subscriber_count(&self, topic: &str) -> usize {
        self.lock()
            .topics
            .iter()
            .find(|entry| entry.name == topic)
            .map_or(0, |entry| entry.subs.len())
    }

    /// Unacknowledged frames of one subscriber (used by `tests/state_feed_hub.rs`, which includes this file).
    #[cfg(test)]
    #[allow(dead_code)]
    pub fn in_flight(&self, label: &str, topic: &str) -> Option<usize> {
        self.lock()
            .topics
            .iter()
            .find(|entry| entry.name == topic)?
            .subs
            .iter()
            .find(|sub| sub.label == label)
            .map(|sub| sub.out.len())
    }

    /// Current `(epoch, version)` of a topic.
    pub fn position(&self, topic: &str) -> Option<(u64, u64)> {
        self.lock()
            .topics
            .iter()
            .find(|entry| entry.name == topic)
            .map(|entry| (entry.epoch, entry.version))
    }

    /// Sends one latest-wins snapshot to every subscriber of `topic` that is behind and has room, drops
    /// stalled subscribers and reports the next stall deadline. Serialised: one pump at a time per hub.
    pub fn pump(&self, topic: &str, source: &dyn Source<P>, now: Millis) -> Pumped {
        let _gate = relock(&self.gate);
        let none = Pumped {
            frames: 0,
            next_due: None,
        };
        let mut work = Vec::new();
        let mut close = Vec::new();
        let (name, ti);
        {
            let mut guard = self.lock();
            if guard.shutdown {
                return none;
            }
            let Some(index) = guard.topics.iter().position(|entry| entry.name == topic) else {
                return none;
            };
            ti = index;
            name = guard.topics[index].name;
            let was = guard.topics[index].subs.len();
            let key = (guard.topics[index].epoch, guard.topics[index].version);
            let (stall, window) = (self.config.stall_ms, self.config.in_flight);
            let entry = &mut guard.topics[index];
            let mut position = 0;
            while position < entry.subs.len() {
                let sub = &entry.subs[position];
                if sub.out.len() >= window && now >= sub.progress_at + stall {
                    let sub = entry.subs.remove(position);
                    close.push(Self::closed(entry, &sub, CloseReason::Stalled));
                } else {
                    position += 1;
                }
            }
            for sub in &entry.subs {
                if sub.out.len() < window && sub.sent != Some(key) {
                    work.push((sub.id, sub.label.clone(), sub.owner, sub.sink.clone(), key));
                }
            }
            Self::edge(&mut guard, ti, was);
        }
        Self::deliver(close);
        let mut frames = 0;
        for (id, label, owner, sink, key) in work {
            let body = match source.snapshot(name, &label) {
                Ok(payload) => Body::Snapshot(payload),
                Err(error) => Body::Error(error.0),
            };
            {
                let mut guard = self.lock();
                let Some(sub) = guard.topics[ti].subs.iter_mut().find(|sub| sub.id == id) else {
                    continue;
                };
                if sub.out.is_empty() {
                    sub.progress_at = now;
                }
                sub.sent = Some(key);
                sub.out.push_back(key);
            }
            let frame = Frame {
                topic: name,
                owner,
                epoch: key.0,
                version: key.1,
                body,
            };
            if relock(&sink).send(frame).is_ok() {
                frames += 1;
            } else {
                let mut guard = self.lock();
                let was = guard.topics[ti].subs.len();
                guard.topics[ti].subs.retain(|sub| sub.id != id);
                Self::edge(&mut guard, ti, was);
            }
        }
        let guard = self.lock();
        let window = self.config.in_flight;
        let next_due = guard.topics[ti]
            .subs
            .iter()
            .filter(|sub| sub.out.len() >= window)
            .map(|sub| sub.progress_at + self.config.stall_ms)
            .min();
        Pumped { frames, next_due }
    }
}
