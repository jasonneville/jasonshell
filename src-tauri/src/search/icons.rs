use std::path::{Path, PathBuf};

/// Icon URL for a search result path, through the shared icon store (search namespace).
///
/// Never extracts on the calling (query) thread: icon URLs are content hashes, so a URL cannot be handed out
/// before the PNG exists. A cache miss returns `None` and queues the path for the background icon worker; the
/// next search for the same rows finds the icon in the store.
pub(crate) fn icon_url_for_path(path: &Path) -> Option<String> {
    #[cfg(not(target_os = "windows"))]
    {
        let _ = path;
        None
    }

    #[cfg(target_os = "windows")]
    {
        icon_url_for_path_cached_only_with(
            crate::icon_store::global(),
            path,
            background::enqueue_extraction,
        )
    }
}

/// Cache-only lookup: the URL on a hit; on a miss `None`, `enqueue_miss` receives the path and the store's
/// extractor is never run.
#[cfg(any(target_os = "windows", test))]
pub(crate) fn icon_url_for_path_cached_only_with(
    store: &crate::icon_store::IconStore,
    path: &Path,
    enqueue_miss: impl FnOnce(PathBuf),
) -> Option<String> {
    use crate::icon_store::{IconRef, IconSource, Lookup};
    let key = normalize_icon_cache_key(path)?;
    match store.lookup(IconSource::Search, &key) {
        Lookup::Hit(icon) => icon.as_ref().map(IconRef::url_string),
        Lookup::Miss => {
            enqueue_miss(path.to_path_buf());
            None
        }
    }
}

/// Fills `icon_url` on rows that lack one, using a cache-only `lookup` (never extracts, never enqueues).
/// Only the first `limit` rows are considered.
#[cfg(any(target_os = "windows", test))]
pub(crate) fn backfill_icons(
    rows: &mut [crate::search::contracts::SearchResult],
    limit: usize,
    lookup: impl Fn(&Path) -> Option<String>,
) {
    for row in rows.iter_mut().take(limit) {
        if row.icon_url.is_some() {
            continue;
        }
        if let Some(path) = row.path.as_deref().filter(|p| !p.trim().is_empty()) {
            row.icon_url = lookup(Path::new(path));
        }
    }
}

/// [`backfill_icons`] against the global store: picks up icons the background worker finished meanwhile.
pub(crate) fn backfill_cached_icons(
    rows: &mut [crate::search::contracts::SearchResult],
    limit: usize,
) {
    #[cfg(target_os = "windows")]
    backfill_icons(rows, limit, |path| {
        icon_url_for_path_cached_only_with(crate::icon_store::global(), path, |_| {})
    });
    #[cfg(not(target_os = "windows"))]
    let _ = (rows, limit);
}

#[cfg(target_os = "windows")]
mod background {
    use super::{normalize_icon_cache_key, Path, PathBuf};
    use std::collections::HashSet;
    use std::panic::{catch_unwind, AssertUnwindSafe};
    use std::sync::mpsc::{sync_channel, Receiver, SyncSender, TrySendError};
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    /// Misses beyond this are dropped; the next search queues them again.
    const QUEUE_CAPACITY: usize = 256;
    /// After a failed thread spawn, misses are dropped for this long before spawning is retried.
    const SPAWN_RETRY_COOLDOWN: Duration = Duration::from_secs(5);

    /// Extracts PNG bytes for a path; a plain `fn` so tests can swap in a panicking or fake one.
    type Extractor = fn(&Path) -> Option<Vec<u8>>;
    type Job = (String, PathBuf, Extractor);

    fn shell_extractor(path: &Path) -> Option<Vec<u8>> {
        crate::task_windows::shell_file_icon_png(path).ok()
    }

    #[derive(Default)]
    struct State {
        sender: Option<SyncSender<Job>>,
        pending: HashSet<String>,
        spawn_retry_at: Option<Instant>,
    }

    static STATE: Mutex<Option<State>> = Mutex::new(None);

    fn lock() -> std::sync::MutexGuard<'static, Option<State>> {
        STATE.lock().unwrap_or_else(|poison| poison.into_inner())
    }

    fn clear_pending(key: &str) {
        if let Some(state) = lock().as_mut() {
            state.pending.remove(key);
        }
    }

    fn run_worker(receiver: Receiver<Job>) {
        // The shell extraction initializes COM itself (icon_store::hicon).
        for (key, path, extract) in receiver {
            // A panicking extraction must neither kill the worker nor leave the key pending forever.
            let _ = catch_unwind(AssertUnwindSafe(|| {
                crate::icon_store::global().resolve(
                    crate::icon_store::IconSource::Search,
                    &key,
                    || extract(&path),
                );
            }));
            clear_pending(&key);
        }
    }

    /// A live sender, spawning (or respawning) the worker when there is none.
    fn sender(state: &mut State) -> Option<SyncSender<Job>> {
        if let Some(sender) = &state.sender {
            return Some(sender.clone());
        }
        if state.spawn_retry_at.is_some_and(|at| Instant::now() < at) {
            return None;
        }
        let (sender, receiver) = sync_channel::<Job>(QUEUE_CAPACITY);
        match std::thread::Builder::new()
            .name("jasonshell-search-icon-worker".to_string())
            .spawn(move || run_worker(receiver))
        {
            Ok(_) => {
                state.spawn_retry_at = None;
                state.sender = Some(sender.clone());
                Some(sender)
            }
            Err(_) => {
                state.spawn_retry_at = Some(Instant::now() + SPAWN_RETRY_COOLDOWN);
                None
            }
        }
    }

    pub(super) fn enqueue_extraction(path: PathBuf) {
        enqueue_extraction_with(path, shell_extractor);
    }

    #[cfg(test)]
    pub(super) fn is_pending(key: &str) -> bool {
        lock()
            .as_ref()
            .is_some_and(|state| state.pending.contains(key))
    }

    pub(super) fn enqueue_extraction_with(path: PathBuf, extract: Extractor) {
        let Some(key) = normalize_icon_cache_key(&path) else {
            return;
        };
        let mut guard = lock();
        let state = guard.get_or_insert_with(State::default);
        if state.pending.contains(&key) {
            return;
        }
        let Some(sender) = sender(state) else {
            return;
        };
        match sender.try_send((key.clone(), path, extract)) {
            Ok(()) => {
                state.pending.insert(key);
            }
            Err(TrySendError::Full(_)) => {}
            Err(TrySendError::Disconnected(_)) => {
                // The worker thread is gone: forget it so the next miss respawns one.
                state.sender = None;
            }
        }
    }
}

#[cfg(any(target_os = "windows", test))]
fn normalize_icon_cache_key(path: &Path) -> Option<String> {
    let as_text = path.as_os_str().to_string_lossy().trim().to_string();
    if as_text.is_empty() {
        return None;
    }
    Some(as_text.replace('/', r"\").to_lowercase())
}

#[cfg(test)]
mod tests {
    use super::normalize_icon_cache_key;
    use std::path::Path;

    #[cfg(target_os = "windows")]
    #[test]
    fn a_panicking_extraction_clears_pending_and_the_worker_still_serves_the_next_job() {
        use crate::icon_store::{self, IconSource, Lookup};
        use std::time::{Duration, Instant};

        let path = std::path::PathBuf::from(r"C:\Golden\PanicRecovery\Unique-77b1e2.exe");
        let key = normalize_icon_cache_key(&path).unwrap();
        let wait_until = |done: &dyn Fn() -> bool| {
            let deadline = Instant::now() + Duration::from_secs(10);
            while !done() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(5));
            }
            assert!(done(), "timed out waiting for the icon worker");
        };

        super::background::enqueue_extraction_with(path.clone(), |_| panic!("extractor boom"));
        wait_until(&|| !super::background::is_pending(&key));
        assert_eq!(
            icon_store::global().lookup(IconSource::Search, &key),
            Lookup::Miss,
            "a panicked extraction stores nothing"
        );

        super::background::enqueue_extraction_with(path, |_| Some(vec![9, 8, 7]));
        wait_until(&|| {
            matches!(
                icon_store::global().lookup(IconSource::Search, &key),
                Lookup::Hit(Some(_))
            )
        });
        wait_until(&|| !super::background::is_pending(&key));
    }

    #[test]
    fn backfill_picks_up_an_icon_stored_after_the_first_miss_and_respects_the_limit() {
        use super::{backfill_icons, icon_url_for_path_cached_only_with};
        use crate::icon_store::{IconSource, IconStore, BLOB_BYTE_CAP};
        use crate::search::contracts::{
            SearchProviderId, SearchResult, SearchResultAction, SearchResultKind,
        };

        let row = |id: &str, path: &str| SearchResult {
            id: id.to_string(),
            provider_id: SearchProviderId::Apps,
            kind: SearchResultKind::App,
            title: id.to_string(),
            subtitle: None,
            path: Some(path.to_string()),
            action: SearchResultAction::OpenSetting { uri: String::new() },
            terms: Vec::new(),
            aliases: Vec::new(),
            score: 0,
            provider_signal: 0,
            match_reason: String::new(),
            record_key: id.to_string(),
            title_highlight_data: Vec::new(),
            subtitle_highlight_data: Vec::new(),
            icon_url: None,
            reserve: false,
        };
        let store = IconStore::new(BLOB_BYTE_CAP);
        let lookup = |path: &Path| icon_url_for_path_cached_only_with(&store, path, |_| {});
        let mut rows = vec![
            row("a", r"C:\Apps\A.exe"),
            row("b", r"C:\Apps\B.exe"),
            row("c", r"C:\Apps\C.exe"),
        ];

        backfill_icons(&mut rows, 2, &lookup);
        assert!(rows.iter().all(|r| r.icon_url.is_none()), "miss: no URL");

        store.store(
            IconSource::Search,
            r"c:\apps\a.exe".to_string(),
            Some(vec![1, 2, 3]),
        );
        store.store(
            IconSource::Search,
            r"c:\apps\c.exe".to_string(),
            Some(vec![4, 5, 6]),
        );
        backfill_icons(&mut rows, 2, &lookup);
        assert!(rows[0].icon_url.is_some(), "stored icon is backfilled");
        assert!(rows[1].icon_url.is_none());
        assert!(
            rows[2].icon_url.is_none(),
            "rows past the limit are untouched"
        );
        assert_eq!(
            store
                .stats
                .extractions
                .load(std::sync::atomic::Ordering::Relaxed),
            0
        );
    }

    #[test]
    fn search_icon_keys_ignore_case_and_slash_style_and_reject_blank_paths() {
        assert_eq!(
            normalize_icon_cache_key(Path::new("C:/Apps/Code.EXE")),
            normalize_icon_cache_key(Path::new(r"c:\apps\code.exe"))
        );
        assert!(normalize_icon_cache_key(Path::new("  ")).is_none());
        assert!(normalize_icon_cache_key(Path::new("")).is_none());
    }
}
