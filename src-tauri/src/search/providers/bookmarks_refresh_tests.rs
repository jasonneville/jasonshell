//! SB-12 RED tests: bookmark refresh must reuse one worker thread and must not rescan profile
//! directories every 2 s. Contract kept: searches serve the last snapshot, refresh never delays
//! Local, file stamps are still revalidated every `BOOKMARK_DISCOVERY_INTERVAL` (2 s).
//!
//! UNWIRED seam API the fixer adds in `providers/bookmarks.rs` (all `pub(crate)`):
//!   `const BOOKMARK_PROFILE_SCAN_INTERVAL: Duration = 60s`
//!       Profile-directory discovery (`bookmark_file_candidates`) is reused for this long.
//!       `BOOKMARK_DISCOVERY_INTERVAL` stays 2 s and now means only "background refreshes of
//!       one root are at least this far apart / file stamps are revalidated".
//!   `BookmarkCache::refresh_if_due_at(self: &Arc<Self>, root: &Path, now: Instant) -> bool`
//!       Same as `refresh_if_due` (which becomes `refresh_if_due_at(.., Instant::now())`) with an
//!       injectable clock. Must also drive discovery/throttle decisions from `now`.
//!   `BookmarkCache::refresh_workers_spawned(&self) -> usize`
//!       OS threads ever spawned for background refresh. One long-lived worker (parked on a
//!       channel/condvar, holding only a `Weak` or exiting when the cache drops), not one per call.
//!   `BookmarkCache::refresh_passes(&self) -> usize`
//!       Background passes fully landed. Incremented only AFTER the in-flight flag is cleared, so
//!       a due `refresh_if_due_at` issued once `refresh_passes() == k` is accepted.

use super::bookmarks::{
    BookmarkCache, BookmarkFileReader, BOOKMARK_DISCOVERY_INTERVAL, BOOKMARK_PROFILE_SCAN_INTERVAL,
};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

static NEXT: AtomicUsize = AtomicUsize::new(0);

struct Root(PathBuf);

impl Root {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "jasonshell-bm-refresh-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
    fn profile(&self, profile: &str, url: &str) {
        let dir = self
            .0
            .join("Google")
            .join("Chrome")
            .join("User Data")
            .join(profile);
        fs::create_dir_all(&dir).unwrap();
        let doc = format!(
            r#"{{"roots":{{"bookmark_bar":{{"type":"folder","children":[{{"type":"url","name":"t","url":"{url}"}}]}}}}}}"#
        );
        fs::write(dir.join("Bookmarks"), doc).unwrap();
    }
}

impl Drop for Root {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct PlainReader;

impl BookmarkFileReader for PlainReader {
    fn read(&self, path: &Path, _max: u64) -> io::Result<String> {
        fs::read_to_string(path)
    }
}

struct GatedReader {
    gate: Mutex<mpsc::Receiver<()>>,
    entered: AtomicUsize,
}

impl BookmarkFileReader for GatedReader {
    fn read(&self, path: &Path, _max: u64) -> io::Result<String> {
        self.entered.fetch_add(1, Ordering::SeqCst);
        let _ = self
            .gate
            .lock()
            .unwrap()
            .recv_timeout(Duration::from_secs(10));
        fs::read_to_string(path)
    }
}

fn wait_for(what: &str, mut cond: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !cond() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn plain_cache() -> Arc<BookmarkCache> {
    Arc::new(BookmarkCache::with_reader(Arc::new(PlainReader)))
}

fn urls(cache: &BookmarkCache, root: &Path) -> Vec<String> {
    cache
        .last_known(root)
        .map(|s| s.entries.into_iter().map(|e| e.url).collect())
        .unwrap_or_default()
}

/// Requests a refresh at `now` and waits for pass number `passes` to land.
fn pass(cache: &Arc<BookmarkCache>, root: &Path, now: Instant, passes: usize) {
    cache.refresh_if_due_at(root, now);
    wait_for("refresh pass to land", || cache.refresh_passes() >= passes);
}

#[test]
fn intervals_are_two_seconds_for_refresh_and_sixty_for_profile_discovery() {
    assert_eq!(BOOKMARK_DISCOVERY_INTERVAL, Duration::from_secs(2));
    assert_eq!(BOOKMARK_PROFILE_SCAN_INTERVAL, Duration::from_secs(60));
}

#[test]
fn rapid_refresh_requests_spawn_one_worker_and_coalesce_into_one_read() {
    let root = Root::new();
    root.profile("Default", "https://a.example/");
    let (release, gate) = mpsc::channel();
    let reader = Arc::new(GatedReader {
        gate: Mutex::new(gate),
        entered: AtomicUsize::new(0),
    });
    let cache = Arc::new(BookmarkCache::with_reader(reader.clone()));
    let t0 = Instant::now();
    let started = Instant::now();
    // 30 requests, each past the throttle interval, while the first pass is blocked in I/O.
    for k in 0..30u64 {
        cache.refresh_if_due_at(&root.0, t0 + Duration::from_secs(3 * k));
    }
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "callers must never wait on the worker"
    );
    assert_eq!(
        cache.refresh_workers_spawned(),
        1,
        "one worker, not one per request"
    );
    drop(release);
    wait_for("blocked pass to land", || cache.refresh_passes() >= 1);
    assert!(
        cache.refresh_passes() <= 2,
        "requests during a running pass coalesce into at most one follow-up, got {}",
        cache.refresh_passes()
    );
    assert_eq!(cache.refresh_workers_spawned(), 1);
    assert_eq!(
        urls(&cache, &root.0),
        vec!["https://a.example/".to_string()]
    );
}

#[test]
fn the_same_worker_serves_every_later_refresh_and_picks_up_file_changes() {
    let root = Root::new();
    root.profile("Default", "https://v0.example/");
    let cache = plain_cache();
    let t0 = Instant::now();
    pass(&cache, &root.0, t0, 1);
    assert_eq!(urls(&cache, &root.0), ["https://v0.example/"]);
    for round in 1..=6usize {
        // Different length each time so the stamp changes even on a coarse mtime clock.
        let url = format!("https://v{round}{}.example/", "x".repeat(round));
        root.profile("Default", &url);
        let now = t0 + Duration::from_secs(5 * round as u64);
        pass(&cache, &root.0, now, round + 1);
        assert_eq!(urls(&cache, &root.0), [url]);
    }
    assert_eq!(
        cache.refresh_workers_spawned(),
        1,
        "seven refreshes, still one thread"
    );
}

#[test]
fn refreshes_closer_than_the_interval_are_throttled() {
    let root = Root::new();
    root.profile("Default", "https://a.example/");
    let cache = plain_cache();
    let t0 = Instant::now();
    pass(&cache, &root.0, t0, 1);
    assert!(!cache.refresh_if_due_at(&root.0, t0 + Duration::from_secs(1)));
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(cache.refresh_passes(), 1);
    pass(&cache, &root.0, t0 + BOOKMARK_DISCOVERY_INTERVAL, 2);
    assert_eq!(cache.refresh_workers_spawned(), 1);
}

#[test]
fn profile_discovery_runs_once_per_sixty_seconds_while_file_stamps_refresh_every_two() {
    let root = Root::new();
    root.profile("Default", "https://a.example/");
    let cache = plain_cache();
    let t0 = Instant::now();
    assert_eq!(cache.snapshot_at(&root.0, t0).entries.len(), 1);
    assert_eq!(cache.discovery_scans(), 1);

    // A bookmark edit in a known profile is seen at the next 2 s refresh ...
    root.profile("Default", "https://changed-after-two-seconds.example/");
    let s = cache.snapshot_at(&root.0, t0 + Duration::from_secs(3));
    assert_eq!(
        s.entries[0].url,
        "https://changed-after-two-seconds.example/"
    );
    assert_eq!(cache.discovery_scans(), 1, "no directory rescan at +3 s");

    // ... a brand-new profile directory is not, until the discovery interval has passed.
    root.profile("Profile 1", "https://new-profile.example/");
    let edge = t0 + BOOKMARK_PROFILE_SCAN_INTERVAL - Duration::from_millis(1);
    assert_eq!(cache.snapshot_at(&root.0, edge).entries.len(), 1);
    assert_eq!(
        cache.discovery_scans(),
        1,
        "still reused one tick before 60 s"
    );
    let later = cache.snapshot_at(&root.0, t0 + BOOKMARK_PROFILE_SCAN_INTERVAL);
    assert_eq!(cache.discovery_scans(), 2);
    assert_eq!(later.entries.len(), 2);
}

#[test]
fn background_refreshes_every_few_seconds_do_not_rescan_profile_directories() {
    let root = Root::new();
    root.profile("Default", "https://a.example/");
    let cache = plain_cache();
    let t0 = Instant::now();
    pass(&cache, &root.0, t0, 1);
    for k in 1..=15usize {
        pass(
            &cache,
            &root.0,
            t0 + Duration::from_secs(3 * k as u64),
            k + 1,
        );
    }
    assert_eq!(
        cache.discovery_scans(),
        1,
        "16 refreshes over 45 s must scan the profile directories once"
    );
    root.profile("Profile 1", "https://late.example/");
    pass(
        &cache,
        &root.0,
        t0 + BOOKMARK_PROFILE_SCAN_INTERVAL + Duration::from_secs(1),
        17,
    );
    assert_eq!(cache.discovery_scans(), 2);
    assert_eq!(urls(&cache, &root.0).len(), 2);
    assert_eq!(cache.refresh_workers_spawned(), 1);
}

#[test]
fn rediscovery_runs_on_the_two_second_cadence_while_no_candidates_exist_then_slows_to_sixty() {
    let root = Root::new();
    let cache = plain_cache();
    let t0 = Instant::now();
    assert!(cache.snapshot_at(&root.0, t0).entries.is_empty());
    assert_eq!(cache.discovery_scans(), 1);
    let _ = cache.snapshot_at(&root.0, t0 + Duration::from_secs(1));
    assert_eq!(
        cache.discovery_scans(),
        1,
        "empty discovery still reused inside 2 s"
    );

    // A browser profile appears; an empty result must not be pinned for 60 s.
    root.profile("Default", "https://first.example/");
    let t1 = t0 + BOOKMARK_DISCOVERY_INTERVAL;
    assert_eq!(cache.snapshot_at(&root.0, t1).entries.len(), 1);
    assert_eq!(cache.discovery_scans(), 2, "empty discovery retried at 2 s");

    // Now candidates exist: the 60 s interval applies.
    root.profile("Profile 1", "https://second.example/");
    let _ = cache.snapshot_at(&root.0, t1 + Duration::from_secs(10));
    assert_eq!(cache.discovery_scans(), 2);
    let edge = t1 + BOOKMARK_PROFILE_SCAN_INTERVAL - Duration::from_millis(1);
    assert_eq!(cache.snapshot_at(&root.0, edge).entries.len(), 1);
    assert_eq!(
        cache
            .snapshot_at(&root.0, t1 + BOOKMARK_PROFILE_SCAN_INTERVAL)
            .entries
            .len(),
        2
    );
    assert_eq!(cache.discovery_scans(), 3);
}
