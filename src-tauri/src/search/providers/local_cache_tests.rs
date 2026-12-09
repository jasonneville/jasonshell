//! SB-10 RED tests: the Local folders provider must not stat the filesystem on every keystroke.
//!
//! UNWIRED seam API the fixer adds in `providers/local.rs` (all `pub(crate)`):
//!   `trait FolderProbe: Send + Sync { fn is_dir(&self, p: &Path) -> bool; fn exists(&self, p: &Path) -> bool; }`
//!       (production impl = `std::fs`; every existence/dir check for a folder row goes through it)
//!   `const LOCAL_FOLDER_CACHE_TTL: Duration = 30s`
//!   `struct LocalFolderCache` with
//!       `fn with_probe(probe: Arc<dyn FolderProbe>, ttl: Duration) -> Self`
//!       `fn probe_calls(&self) -> usize`        (total is_dir + exists calls ever made through the probe)
//!       `fn invalidate(&self)`                  (drops cached rows; next search re-probes)
//!       `fn validate_for_activation(&self, path: &Path) -> Result<(), String>`
//!           (fresh probe, never the cache; Err names the path and evicts the row)
//!   `fn search_local_with(cache: &Arc<LocalFolderCache>, query: &str, limit: usize,
//!                         context: &SearchQueryContext, now: Instant) -> LocalSearchRun`
//!       Never blocks on a probe: a cold or expired cache serves the last rows (none when cold)
//!       and starts at most one background re-probe. `search_local` = this with a process-wide
//!       cache and `Instant::now()`.
//!   `LocalFolderCache::new() -> Self` = std::fs probe + LOCAL_FOLDER_CACHE_TTL (the process-wide one).
//!   WARN-round seams:
//!   `const LOCAL_PROBE_WATCHDOG: Duration = 10s`: an in-flight probe older than this (measured with the
//!       `now` passed to search_local_with) is presumed hung; the next search starts a fresh probe thread.
//!   `LocalFolderCache::with_probe_and_watchdog(probe, ttl, watchdog: Duration) -> Self`
//!       (`with_probe` = this with LOCAL_PROBE_WATCHDOG).
//!   `LocalFolderCache::probe_threads_spawned(&self) -> usize`  (background probe threads ever spawned)
//!   `LocalFolderCache::probe_passes(&self) -> usize`            (probe passes that finished, stale or not)
//!   A late pass from a superseded (watchdog-replaced) probe must NOT publish rows (generation token).
//!   A search whose roots differ from the in-flight pass's roots records the wanted roots; when the
//!   in-flight pass lands, exactly one chained re-probe for the wanted roots runs with no further search.
//!   `validate_for_activation` Err text is `Folder is not accessible: <path>`.
//!   Command rows (settings) need no probe and are always present.

use super::local::LOCAL_MAX_HUNG_PROBES;
use super::local::{
    search_local_with, FolderProbe, LocalFolderCache, LOCAL_FOLDER_CACHE_TTL, LOCAL_PROBE_WATCHDOG,
};
use crate::search::contracts::{SearchQueryContext, SearchResultKind};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

const ROOT: &str = r"Z:\jf-cache-fakeroot";

struct FakeProbe {
    calls: AtomicUsize,
    answer: AtomicBool,
    gate: Mutex<Option<mpsc::Receiver<()>>>,
    paths: Mutex<Vec<String>>,
    block_first_call_only: AtomicBool,
}

impl FakeProbe {
    fn new(answer: bool) -> Arc<Self> {
        Arc::new(Self {
            calls: AtomicUsize::new(0),
            answer: AtomicBool::new(answer),
            gate: Mutex::new(None),
            paths: Mutex::new(Vec::new()),
            block_first_call_only: AtomicBool::new(false),
        })
    }
    fn gated() -> (Arc<Self>, mpsc::Sender<()>) {
        let (tx, rx) = mpsc::channel();
        let probe = Self::new(true);
        *probe.gate.lock().unwrap() = Some(rx);
        (probe, tx)
    }
    fn hit_path(&self, path: &Path) -> bool {
        self.paths.lock().unwrap().push(path.display().to_string());
        self.hit()
    }
    fn hit(&self) -> bool {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if self.block_first_call_only.load(Ordering::SeqCst) {
            // Only the very first probe call (of the first, soon-hung pass) blocks.
            let first = self.calls.load(Ordering::SeqCst) == 1;
            if first {
                if let Some(rx) = self.gate.lock().unwrap().take() {
                    let _ = rx.recv_timeout(Duration::from_secs(10));
                }
            }
            return self.answer.load(Ordering::SeqCst);
        }
        if let Some(rx) = self.gate.lock().unwrap().as_ref() {
            let _ = rx.recv_timeout(Duration::from_secs(10));
        }
        self.answer.load(Ordering::SeqCst)
    }
}

impl FolderProbe for FakeProbe {
    fn is_dir(&self, p: &Path) -> bool {
        self.hit_path(p)
    }
    fn exists(&self, p: &Path) -> bool {
        self.hit_path(p)
    }
}

fn ctx() -> SearchQueryContext {
    SearchQueryContext {
        workspace_roots: Some(vec![ROOT.to_string()]),
        ..Default::default()
    }
}

fn has_folder(cache: &Arc<LocalFolderCache>, now: Instant) -> bool {
    search_local_with(cache, "jf-cache-fakeroot", 10, &ctx(), now)
        .results
        .iter()
        .any(|row| row.kind == SearchResultKind::Folder && row.title == "jf-cache-fakeroot")
}

fn wait_for(what: &str, mut cond: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !cond() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn warm(cache: &Arc<LocalFolderCache>, now: Instant) {
    wait_for("folder rows to be cached", || has_folder(cache, now));
}

#[test]
fn ttl_is_thirty_seconds() {
    assert_eq!(LOCAL_FOLDER_CACHE_TTL, Duration::from_secs(30));
}

#[test]
fn repeated_searches_inside_the_ttl_do_zero_probes_after_the_first_refresh() {
    let probe = FakeProbe::new(true);
    let cache = Arc::new(LocalFolderCache::with_probe(
        probe.clone(),
        LOCAL_FOLDER_CACHE_TTL,
    ));
    let t0 = Instant::now();
    warm(&cache, t0);
    let after_first = cache.probe_calls();
    assert!(after_first > 0, "first refresh must probe the roots");
    for step in 1..=25u64 {
        let now = t0 + Duration::from_millis(step * 100);
        assert!(has_folder(&cache, now));
    }
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(
        cache.probe_calls(),
        after_first,
        "keystrokes inside the TTL must not touch the filesystem"
    );
    assert_eq!(probe.calls.load(Ordering::SeqCst), after_first);
}

#[test]
fn rows_expire_after_the_ttl_and_are_reprobed_in_the_background() {
    let probe = FakeProbe::new(true);
    let cache = Arc::new(LocalFolderCache::with_probe(
        probe.clone(),
        LOCAL_FOLDER_CACHE_TTL,
    ));
    let t0 = Instant::now();
    warm(&cache, t0);
    let before = cache.probe_calls();
    let just_inside = t0 + LOCAL_FOLDER_CACHE_TTL - Duration::from_millis(1);
    assert!(has_folder(&cache, just_inside));
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(
        cache.probe_calls(),
        before,
        "no probe one tick before expiry"
    );

    probe.answer.store(false, Ordering::SeqCst);
    let expired = t0 + LOCAL_FOLDER_CACHE_TTL + Duration::from_secs(1);
    // Stale rows may still serve this very search, but a re-probe must start and win.
    let _ = has_folder(&cache, expired);
    wait_for("expired cache to re-probe", || cache.probe_calls() > before);
    wait_for("re-probe to drop the vanished folder", || {
        !has_folder(&cache, expired)
    });
}

#[test]
fn explicit_invalidation_forces_a_reprobe_inside_the_ttl() {
    let probe = FakeProbe::new(true);
    let cache = Arc::new(LocalFolderCache::with_probe(
        probe.clone(),
        LOCAL_FOLDER_CACHE_TTL,
    ));
    let t0 = Instant::now();
    warm(&cache, t0);
    let before = cache.probe_calls();
    probe.answer.store(false, Ordering::SeqCst);
    cache.invalidate();
    let _ = has_folder(&cache, t0 + Duration::from_secs(1));
    wait_for("invalidated cache to re-probe", || {
        cache.probe_calls() > before
    });
    wait_for("vanished folder to disappear", || {
        !has_folder(&cache, t0 + Duration::from_secs(1))
    });
}

#[test]
fn a_changed_workspace_root_set_is_picked_up_without_waiting_for_the_ttl() {
    let probe = FakeProbe::new(true);
    let cache = Arc::new(LocalFolderCache::with_probe(probe, LOCAL_FOLDER_CACHE_TTL));
    let t0 = Instant::now();
    warm(&cache, t0);
    let other = SearchQueryContext {
        workspace_roots: Some(vec![r"Z:\jf-cache-otherroot".to_string()]),
        ..Default::default()
    };
    wait_for("new root to appear", || {
        search_local_with(
            &cache,
            "jf-cache-otherroot",
            10,
            &other,
            t0 + Duration::from_secs(1),
        )
        .results
        .iter()
        .any(|row| row.title == "jf-cache-otherroot")
    });
}

#[test]
fn activation_revalidates_existence_and_fails_truthfully_when_the_folder_is_gone() {
    let probe = FakeProbe::new(true);
    let cache = Arc::new(LocalFolderCache::with_probe(
        probe.clone(),
        LOCAL_FOLDER_CACHE_TTL,
    ));
    let t0 = Instant::now();
    warm(&cache, t0);
    let before = cache.probe_calls();

    assert!(cache.validate_for_activation(Path::new(ROOT)).is_ok());
    assert!(
        cache.probe_calls() > before,
        "activation must probe fresh, not trust the cached row"
    );

    probe.answer.store(false, Ordering::SeqCst);
    let err = cache
        .validate_for_activation(Path::new(ROOT))
        .expect_err("a vanished folder must not open silently");
    assert!(
        err.contains("jf-cache-fakeroot"),
        "error names the path: {err}"
    );
    // Evicted: the dead row stops being offered even though the TTL has not elapsed.
    assert!(!has_folder(&cache, t0 + Duration::from_secs(1)));
}

#[test]
fn activation_validation_uses_the_real_filesystem_by_default() {
    let dir = std::env::temp_dir().join(format!("jf-activate-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let cache = Arc::new(LocalFolderCache::with_probe(
        FakeProbe::new(true),
        LOCAL_FOLDER_CACHE_TTL,
    ));
    // The seam under test: the production constructor wires the std::fs probe.
    let real = LocalFolderCache::new();
    assert!(real.validate_for_activation(&dir).is_ok());
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(real.validate_for_activation(&dir).is_err());
    drop(cache);
}

#[test]
fn a_hung_root_never_blocks_the_local_payload() {
    let (probe, release) = FakeProbe::gated();
    let cache = Arc::new(LocalFolderCache::with_probe(
        probe.clone(),
        LOCAL_FOLDER_CACHE_TTL,
    ));
    let started = Instant::now();
    let run = search_local_with(&cache, "settings", 10, &ctx(), started);
    for _ in 0..5 {
        let _ = search_local_with(&cache, "settings", 10, &ctx(), started);
    }
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "blocked probe stalled the query path for {:?}",
        started.elapsed()
    );
    assert!(
        run.results
            .iter()
            .any(|row| row.kind == SearchResultKind::Command),
        "command rows need no filesystem and must still arrive"
    );
    // Single flight: five more searches while the probe hangs start no extra probe workers.
    std::thread::sleep(Duration::from_millis(100));
    let during = cache.probe_calls();
    for _ in 0..5 {
        let _ = search_local_with(&cache, "settings", 10, &ctx(), started);
    }
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(
        cache.probe_calls(),
        during,
        "re-probe must be single-flight"
    );

    drop(release); // unblocks recv_timeout immediately
    warm(&cache, started);
}

fn settle(cache: &Arc<LocalFolderCache>) {
    let mut last = usize::MAX;
    wait_for("probe activity to settle", || {
        let now = cache.probe_calls();
        let stable = now == last;
        last = now;
        std::thread::sleep(Duration::from_millis(60));
        stable
    });
}

#[test]
fn watchdog_replaces_a_hung_probe_and_the_late_probe_cannot_overwrite_newer_rows() {
    assert_eq!(LOCAL_PROBE_WATCHDOG, Duration::from_secs(10));
    let probe = FakeProbe::new(true);
    let (tx, rx) = mpsc::channel();
    *probe.gate.lock().unwrap() = Some(rx);
    probe.block_first_call_only.store(true, Ordering::SeqCst);
    let cache = Arc::new(LocalFolderCache::with_probe_and_watchdog(
        probe.clone(),
        LOCAL_FOLDER_CACHE_TTL,
        LOCAL_PROBE_WATCHDOG,
    ));
    let t0 = Instant::now();
    let _ = has_folder(&cache, t0);
    wait_for("first probe to hang", || cache.probe_calls() >= 1);
    assert_eq!(cache.probe_threads_spawned(), 1);

    // Inside the watchdog: still single flight.
    let _ = has_folder(&cache, t0 + Duration::from_secs(5));
    assert_eq!(cache.probe_threads_spawned(), 1);

    // Past the watchdog: a fresh probe starts and its rows land while the first is still hung.
    let later = t0 + LOCAL_PROBE_WATCHDOG + Duration::from_secs(1);
    let _ = has_folder(&cache, later);
    assert_eq!(
        cache.probe_threads_spawned(),
        2,
        "watchdog must replace the hung probe"
    );
    wait_for("replacement probe rows", || has_folder(&cache, later));

    // The late, superseded probe now returns reporting the folder gone; it must not publish.
    probe.answer.store(false, Ordering::SeqCst);
    let passes = cache.probe_passes();
    drop(tx);
    wait_for("late probe to finish", || cache.probe_passes() > passes);
    settle(&cache);
    assert!(
        has_folder(&cache, later),
        "late probe overwrote newer rows (generation token missing)"
    );
}

#[test]
fn a_root_change_during_an_in_flight_probe_chains_exactly_one_reprobe_without_another_search() {
    let (probe, release) = FakeProbe::gated();
    let cache = Arc::new(LocalFolderCache::with_probe(
        probe.clone(),
        LOCAL_FOLDER_CACHE_TTL,
    ));
    let t0 = Instant::now();
    // Prewarm-like probe for default roots (no workspace roots), now hanging.
    let _ = search_local_with(&cache, "settings", 10, &SearchQueryContext::default(), t0);
    wait_for("prewarm probe to start", || cache.probe_calls() >= 1);
    // Searches with roots B while A is in flight: remember, do not spawn.
    for _ in 0..3 {
        let _ = search_local_with(&cache, "jf-cache-fakeroot", 10, &ctx(), t0);
    }
    assert_eq!(
        cache.probe_threads_spawned(),
        1,
        "single flight while A is in flight"
    );

    drop(release);
    // No further search from here: the chain alone must probe root B.
    wait_for("chained re-probe of the wanted roots", || {
        probe
            .paths
            .lock()
            .unwrap()
            .iter()
            .any(|p| p.contains("jf-cache-fakeroot"))
    });
    wait_for("both passes to finish", || cache.probe_passes() >= 2);
    settle(&cache);
    assert_eq!(cache.probe_passes(), 2, "exactly one chained re-probe");
    assert!(
        has_folder(&cache, t0),
        "workspace row for roots B must appear"
    );
}

#[test]
fn hung_probe_replacement_is_capped_and_resumes_after_threads_drain() {
    assert_eq!(LOCAL_MAX_HUNG_PROBES, 3);
    let (probe, release) = FakeProbe::gated();
    let cache = Arc::new(LocalFolderCache::with_probe_and_watchdog(
        probe,
        LOCAL_FOLDER_CACHE_TTL,
        LOCAL_PROBE_WATCHDOG,
    ));
    let t0 = Instant::now();
    for k in 0..10u64 {
        let _ = search_local_with(
            &cache,
            "settings",
            10,
            &ctx(),
            t0 + Duration::from_secs(11 * k),
        );
        std::thread::sleep(Duration::from_millis(20));
        assert!(
            cache.probe_threads_spawned() <= LOCAL_MAX_HUNG_PROBES,
            "search {k} spawned {} probe threads while the filesystem stays hung",
            cache.probe_threads_spawned()
        );
    }
    assert_eq!(cache.probe_threads_spawned(), LOCAL_MAX_HUNG_PROBES);

    drop(release); // every blocked probe returns
    wait_for("hung probes to drain", || {
        cache.probe_passes() >= LOCAL_MAX_HUNG_PROBES
    });
    settle(&cache);
    let far = t0 + Duration::from_secs(1_000);
    let _ = search_local_with(&cache, "settings", 10, &ctx(), far);
    wait_for("replacement to resume after drain", || {
        cache.probe_threads_spawned() > LOCAL_MAX_HUNG_PROBES
    });
}

#[test]
fn activation_refusal_says_the_folder_is_not_accessible() {
    let cache = LocalFolderCache::with_probe(FakeProbe::new(false), LOCAL_FOLDER_CACHE_TTL);
    let err = cache.validate_for_activation(Path::new(ROOT)).unwrap_err();
    assert!(err.contains("not accessible"), "{err}");
    assert!(err.contains(ROOT), "{err}");
}
