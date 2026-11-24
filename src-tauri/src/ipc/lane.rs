//! Keyed FIFO lanes for ordering-sensitive command streams.
//!
//! A lane hands out sequence tickets and runs the ticket holders' blocking work
//! strictly in ticket order, one at a time per key. Tickets are taken
//! synchronously ([`KeyedLane::ticket`]); the work may be submitted later and in
//! any order (async commands are spawned on a multi-thread runtime, so their
//! polling order is not their dispatch order). A ticket that is dropped without
//! work, including by a cancelled or panicking command, is skipped so the lane
//! never stalls.
//!
//! Ordering boundary: Tauri extracts the arguments of an `async fn` command
//! inside the spawned task, so a ticket cannot be minted at true IPC dispatch.
//! Commands therefore take their ticket at first poll (`KeyedLane::run`), which
//! gives FIFO among commands that are already in flight, and the TypeScript side
//! (`src/lib/ipcLane.ts`) chains calls of one stream so a call is only sent after
//! the previous one settled. Together they preserve invocation order.
use super::blocking::run_blocking;
use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};

#[derive(Default)]
struct TurnState {
    next_issue: u64,
    next_run: u64,
    done: BTreeSet<u64>,
}

#[derive(Default)]
struct Turnstile {
    state: Mutex<TurnState>,
    changed: Condvar,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // A panicking job must not poison the lane; its state is plain counters.
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl Turnstile {
    fn issue(&self) -> u64 {
        let mut state = lock(&self.state);
        let seq = state.next_issue;
        state.next_issue += 1;
        seq
    }

    fn wait_turn(&self, seq: u64) {
        let mut state = lock(&self.state);
        while state.next_run != seq {
            state = self
                .changed
                .wait(state)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
        }
    }

    fn complete(&self, seq: u64) {
        let mut state = lock(&self.state);
        state.done.insert(seq);
        loop {
            let next = state.next_run;
            if !state.done.remove(&next) {
                break;
            }
            state.next_run = next + 1;
        }
        drop(state);
        self.changed.notify_all();
    }
}

/// Owns one sequence number. Dropping it without running skips the slot.
pub struct LaneTicket {
    slot: SlotGuard,
}

struct SlotGuard {
    turnstile: Arc<Turnstile>,
    seq: u64,
}

impl Drop for SlotGuard {
    fn drop(&mut self) {
        // Runs exactly once per ticket: when the work finished, or when an
        // unused ticket (or an unspawned future) is dropped.
        self.turnstile.complete(self.seq);
    }
}

impl LaneTicket {
    /// Position of this ticket within its lane key (starts at 0).
    pub fn sequence(&self) -> u64 {
        self.slot.seq
    }

    /// Runs `work` on the blocking pool after every earlier ticket completed.
    pub async fn run<T, F>(self, name: &'static str, work: F) -> Result<T, String>
    where
        T: Send + 'static,
        F: FnOnce() -> Result<T, String> + Send + 'static,
    {
        let slot = self.slot;
        run_blocking(name, move || {
            slot.turnstile.wait_turn(slot.seq);
            work()
            // `slot` drops here, completing the sequence number.
        })
        .await
    }
}

/// A set of independent FIFO lanes addressed by key.
#[derive(Default)]
pub struct KeyedLane {
    lanes: Mutex<HashMap<String, Arc<Turnstile>>>,
}

const IDLE_SWEEP_THRESHOLD: usize = 64;
/// Upper bound on live coalescer keys (one per audio session at most).
const MAX_COALESCER_KEYS: usize = 256;

impl KeyedLane {
    pub fn new() -> Self {
        Self::default()
    }

    /// Takes the next ticket for `key`. Synchronous: call it where order is known.
    pub fn ticket(&self, key: &str) -> LaneTicket {
        let turnstile = {
            let mut lanes = lock(&self.lanes);
            if lanes.len() > IDLE_SWEEP_THRESHOLD {
                lanes.retain(|_, lane| Arc::strong_count(lane) > 1);
            }
            lanes.entry(key.to_owned()).or_default().clone()
        };
        let seq = turnstile.issue();
        LaneTicket {
            slot: SlotGuard { turnstile, seq },
        }
    }

    /// Takes a ticket and runs `work` in lane order. The ticket is taken when the
    /// returned future is first polled, before any await point.
    pub async fn run<T, F>(&self, key: &str, name: &'static str, work: F) -> Result<T, String>
    where
        T: Send + 'static,
        F: FnOnce() -> Result<T, String> + Send + 'static,
    {
        self.ticket(key).run(name, work).await
    }
}

/// Latest-wins bookkeeping for value streams such as a volume slider: every
/// request claims a number per key; only the request holding the newest claim
/// still needs to apply its value when its lane turn comes.
#[derive(Default)]
pub struct Coalescer {
    latest: Mutex<HashMap<String, u64>>,
    next: std::sync::atomic::AtomicU64,
}

impl Coalescer {
    pub fn new() -> Self {
        Self::default()
    }

    /// Claims the newest slot for `key`. Call at command start, before any await.
    pub fn claim(&self, key: &str) -> u64 {
        let id = self.next.fetch_add(1, std::sync::atomic::Ordering::AcqRel) + 1;
        let mut latest = lock(&self.latest);
        latest.insert(key.to_owned(), id);
        if latest.len() > MAX_COALESCER_KEYS {
            // Keys that never finished (a dropped command) must not accumulate
            // forever: forget the oldest claims first.
            let mut by_age: Vec<(String, u64)> =
                latest.iter().map(|(key, id)| (key.clone(), *id)).collect();
            by_age.sort_by_key(|(_, id)| *id);
            let excess = latest.len() - MAX_COALESCER_KEYS;
            for (stale, _) in by_age.into_iter().take(excess) {
                latest.remove(&stale);
            }
        }
        id
    }

    /// Releases the entry for `key` when `claim` is still the newest one. Call
    /// after the request has been handled so finished keys do not accumulate.
    pub fn finish(&self, key: &str, claim: u64) {
        let mut latest = lock(&self.latest);
        if latest.get(key).copied() == Some(claim) {
            latest.remove(key);
        }
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        lock(&self.latest).len()
    }

    /// True while no newer claim exists for `key`.
    pub fn is_latest(&self, key: &str, claim: u64) -> bool {
        lock(&self.latest).get(key).copied() == Some(claim)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coalescer_only_lets_the_newest_claim_apply() {
        let coalescer = Coalescer::new();
        let first = coalescer.claim("master");
        let second = coalescer.claim("master");
        let other = coalescer.claim("session:1");
        assert!(!coalescer.is_latest("master", first));
        assert!(coalescer.is_latest("master", second));
        assert!(coalescer.is_latest("session:1", other));
    }

    #[test]
    fn latest_wins_lane_drops_superseded_requests_but_runs_the_newest() {
        // The exact pattern `task_windows::activate_task_window_latest` uses.
        let lane = Arc::new(KeyedLane::new());
        let latest = Arc::new(Coalescer::new());
        let applied = Arc::new(Mutex::new(Vec::new()));
        tauri::async_runtime::block_on(async {
            let mut tasks = Vec::new();
            let blocker = lane.ticket("activate");
            let claims: Vec<u64> = (0..4).map(|_| latest.claim("activate")).collect();
            for (index, claim) in claims.iter().copied().enumerate() {
                let (lane, latest, applied) = (lane.clone(), latest.clone(), applied.clone());
                tasks.push(tauri::async_runtime::spawn(async move {
                    lane.run("activate", "activate", move || {
                        if latest.is_latest("activate", claim) {
                            lock(&applied).push(index);
                        }
                        Ok(())
                    })
                    .await
                }));
            }
            // The first activation is still running while four newer ones arrive.
            drop(blocker);
            for task in tasks {
                assert!(task.await.expect("join").is_ok());
            }
        });
        assert_eq!(
            *lock(&applied),
            vec![3],
            "only the newest activation applies"
        );
    }

    #[test]
    fn coalescer_forgets_finished_keys_and_bounds_abandoned_ones() {
        let coalescer = Coalescer::new();
        let first = coalescer.claim("session:1");
        let second = coalescer.claim("session:1");
        // A superseded request must not release the newer claim.
        coalescer.finish("session:1", first);
        assert!(coalescer.is_latest("session:1", second));
        coalescer.finish("session:1", second);
        assert_eq!(coalescer.len(), 0);
        // Claims that never finish are evicted oldest-first.
        let oldest = coalescer.claim("session:0");
        for index in 1..=MAX_COALESCER_KEYS + 10 {
            coalescer.claim(&format!("session:{index}"));
        }
        assert!(coalescer.len() <= MAX_COALESCER_KEYS);
        assert!(!coalescer.is_latest("session:0", oldest));
    }

    #[test]
    fn tickets_run_in_ticket_order_even_when_submitted_out_of_order() {
        let lane = Arc::new(KeyedLane::new());
        let log = Arc::new(Mutex::new(Vec::new()));
        tauri::async_runtime::block_on(async {
            const COUNT: usize = 48;
            let tickets: Vec<LaneTicket> = (0..COUNT).map(|_| lane.ticket("stream")).collect();
            let mut tasks = Vec::new();
            // Submit in reverse order on the multi-thread runtime.
            for (index, ticket) in tickets.into_iter().enumerate().rev() {
                let log = log.clone();
                tasks.push(tauri::async_runtime::spawn(async move {
                    ticket
                        .run("order", move || {
                            // Widen the race window for earlier tickets.
                            if index % 7 == 0 {
                                std::thread::sleep(std::time::Duration::from_millis(2));
                            }
                            lock(&log).push(index);
                            Ok(index)
                        })
                        .await
                }));
            }
            for task in tasks {
                assert!(task.await.expect("join").is_ok());
            }
            assert_eq!(*lock(&log), (0..COUNT).collect::<Vec<_>>());
        });
    }

    #[test]
    fn dropped_ticket_and_panicking_job_do_not_stall_the_lane() {
        let lane = Arc::new(KeyedLane::new());
        tauri::async_runtime::block_on(async {
            let skipped = lane.ticket("k");
            let panicking = lane.ticket("k");
            let last = lane.ticket("k");
            drop(skipped);
            let panic_result = panicking
                .run::<(), _>("panic", || panic!("expected test panic"))
                .await;
            assert!(panic_result.is_err());
            assert_eq!(last.run("last", || Ok(9)).await, Ok(9));
        });
    }

    #[test]
    fn keys_are_independent_lanes() {
        let lane = Arc::new(KeyedLane::new());
        tauri::async_runtime::block_on(async {
            let slow = lane.ticket("slow");
            let other = lane.ticket("other");
            let blocker = tauri::async_runtime::spawn(async move {
                slow.run("slow", move || {
                    std::thread::sleep(std::time::Duration::from_millis(80));
                    Ok(())
                })
                .await
            });
            // The other key must not wait for the slow one.
            assert_eq!(other.run("other", || Ok(1)).await, Ok(1));
            assert!(blocker.await.expect("join").is_ok());
        });
    }

    #[test]
    fn run_takes_its_ticket_at_first_poll() {
        let lane = Arc::new(KeyedLane::new());
        tauri::async_runtime::block_on(async {
            let first = lane.run("k", "first", || Ok(0));
            let explicit = lane.ticket("k");
            // `first` was not polled yet, so it holds no ticket: the explicit
            // ticket is first in line and must not wait for it.
            assert_eq!(explicit.sequence(), 0);
            assert_eq!(explicit.run("second", || Ok(1)).await, Ok(1));
            assert_eq!(first.await, Ok(0));
        });
    }
}
