use crate::search::contracts::{
    SearchProviderCacheState, SearchProviderHealth, SearchProviderHealthState, SearchProviderId,
    SearchProviderTiming, SearchResult, SearchResultAction, SearchResultKind,
};
use crate::search::icons::icon_url_for_path;
use crate::search::matcher::{
    acronym as matcher_acronym, best_match_prefolded, full_highlight,
    query_tokens as match_query_tokens, MatchData, MatchField, PrefoldedFields,
};
#[cfg(test)]
use crate::search::test_observer::{record, SearchOperation};
use crate::sync_ext::LockExt;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Manager};

use super::apps_folder::{apps_folder_launch_string, enumerate_apps_folder, is_apps_folder_path};
#[cfg(test)]
use super::apps_folder::is_valid_aumid;
#[cfg(target_os = "windows")]
use super::apps_folder::{link_aumid, ComScope};

/// Safety net only: the Start Menu watcher marks the index dirty on real changes.
const APP_INDEX_TTL: Duration = Duration::from_secs(20 * 60);
const APP_INDEX_DEBOUNCE_MS: u64 = 750;
const APPS_FOLDER_SOURCE: &str = "appsFolder";
const APPS_FOLDER_PRIORITY: i32 = 1_520;
const APP_INDEX_CACHE_FILE: &str = "search-app-index-v1.json";
/// v3 adds `arguments`/`target`/`aumid`; v2 files (no such fields) still load.
const APP_INDEX_CACHE_VERSION: u32 = 3;
const APP_INDEX_CACHE_MIN_VERSION: u32 = 2;
const MAX_INDEXED_APPS: usize = 4_000;
const MAX_VISITED_APP_DIRS: usize = 8_000;

static APP_INDEX_RUNTIME: OnceLock<Mutex<AppIndexRuntimeState>> = OnceLock::new();
static APP_INDEX_REFRESH_IN_FLIGHT: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct AppSearchIndexRefreshedPayload {
    provider_id: &'static str,
    entry_count: usize,
    generated_at_epoch_secs: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct AppIndexEntry {
    title: String,
    path: PathBuf,
    source: String,
    aliases: Vec<String>,
    priority: i32,
    #[serde(default)]
    arguments: String,
    #[serde(default)]
    target: Option<PathBuf>,
    #[serde(default)]
    aumid: Option<String>,
    /// Title and aliases folded once at build / cache load (SB-06); never persisted, ignored by `==`.
    #[serde(skip)]
    folded: PrefoldedFields,
}

impl AppIndexEntry {
    fn prefold(&mut self) {
        self.folded = PrefoldedFields::new(&self.title, &self.aliases);
    }
}

/// What a `.lnk` says about itself. `target` is only a dedupe/icon hint; launching uses the `.lnk`.
#[derive(Clone, Debug, Default, PartialEq)]
struct ShortcutInfo {
    target: Option<PathBuf>,
    arguments: String,
    working_dir: Option<PathBuf>,
    aumid: Option<String>,
}

/// Standalone resolve (own COM scope). The index build holds one scope and calls the inner fn.
fn resolve_shortcut_info(shortcut_path: &Path) -> Option<ShortcutInfo> {
    #[cfg(target_os = "windows")]
    {
        let _com = ComScope::enter();
        resolve_shortcut_info_in_com(shortcut_path)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = shortcut_path;
        None
    }
}

/// Resolved target of a `.lnk` for the ranker's identity check (ACC-08). The caller only asks for the few
/// rows whose title equals an indexed app; results are cached per (path, size, mtime) so a keystroke
/// never re-reads a link it has already seen. Empty for non-`.lnk` paths and off Windows.
pub(crate) fn cached_shortcut_target(path: &Path) -> Option<PathBuf> {
    type Stamp = (u64, Option<SystemTime>);
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, (Stamp, Option<PathBuf>)>>> = OnceLock::new();
    const MAX_CACHED_LINKS: usize = 256;

    let is_lnk = path
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("lnk"));
    if !is_lnk {
        return None;
    }
    let metadata = fs::metadata(path).ok()?;
    let stamp: Stamp = (metadata.len(), metadata.modified().ok());
    let cache = CACHE.get_or_init(Default::default);
    if let Some((cached_stamp, target)) = cache.lock().ok()?.get(path) {
        if *cached_stamp == stamp {
            return target.clone();
        }
    }
    let target = resolve_shortcut_info(path).and_then(|info| info.target);
    let mut guard = cache.lock().ok()?;
    if guard.len() >= MAX_CACHED_LINKS {
        guard.clear();
    }
    guard.insert(path.to_path_buf(), (stamp, target.clone()));
    target
}

/// Identity of a launch: normalised path plus trimmed arguments, so two shortcuts to one exe with
/// different arguments stay separate rows.
fn app_dedupe_key(path: &Path, arguments: &str) -> String {
    format!(
        "{}|{}",
        normalize_record_key(&path.display().to_string()),
        arguments.trim()
    )
}

/// Icons come from the resolved target when known, else from the entry path itself.
fn app_icon_path(entry: &AppIndexEntry) -> &Path {
    entry.target.as_deref().unwrap_or(&entry.path)
}

fn app_entry_from_apps_folder_item(display_name: &str, aumid: &str) -> Option<AppIndexEntry> {
    let title = display_name.trim();
    if title.is_empty() {
        return None;
    }
    let launch = apps_folder_launch_string(aumid)?;
    Some(AppIndexEntry {
        aliases: app_aliases(title, Path::new(title)),
        title: title.to_string(),
        path: PathBuf::from(launch),
        source: APPS_FOLDER_SOURCE.to_string(),
        priority: APPS_FOLDER_PRIORITY,
        arguments: String::new(),
        target: None,
        aumid: Some(aumid.to_string()),
        folded: PrefoldedFields::default(),
    })
}

/// Appends AppsFolder rows that do not duplicate an indexed shortcut (same normalised title or AUMID)
/// or each other (same AUMID).
fn merge_apps_folder_entries(
    mut indexed: Vec<AppIndexEntry>,
    apps_folder: Vec<AppIndexEntry>,
) -> Vec<AppIndexEntry> {
    let mut titles = indexed
        .iter()
        .map(|entry| normalize(&entry.title))
        .collect::<HashSet<_>>();
    let mut aumids = indexed
        .iter()
        .filter_map(|entry| entry.aumid.as_deref())
        .map(str::to_ascii_lowercase)
        .collect::<HashSet<_>>();
    for item in apps_folder {
        let aumid_key = item
            .aumid
            .as_deref()
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        if titles.contains(&normalize(&item.title)) || !aumids.insert(aumid_key) {
            continue;
        }
        titles.insert(normalize(&item.title));
        indexed.push(item);
    }
    indexed
}

fn sort_app_entries(entries: &mut [AppIndexEntry]) {
    entries.sort_by(|left, right| {
        right
            .priority
            .cmp(&left.priority)
            .then(left.title.cmp(&right.title))
            .then(left.path.cmp(&right.path))
    });
}

/// Cache snapshot with the watcher's dirty flag: a dirty index refreshes even while within the TTL,
/// unless a refresh is already running.
fn app_cache_snapshot(
    cached: Option<&CachedAppIndex>,
    now_epoch_secs: u64,
    refresh_in_flight: bool,
    dirty: bool,
) -> CachedAppEntriesSnapshot {
    let mut snapshot = cached_app_entries_from_cache(cached, now_epoch_secs, refresh_in_flight);
    if dirty && !refresh_in_flight && cached.is_some() {
        snapshot.cache_state = SearchProviderCacheState::Refresh;
        snapshot.refresh_needed = true;
    }
    snapshot
}

/// Debounce state machine for file-system change events. Times are caller-supplied milliseconds.
#[derive(Debug)]
struct AppIndexDirtyTracker {
    debounce_ms: u64,
    last_change_ms: Option<u64>,
}

impl AppIndexDirtyTracker {
    const fn new(debounce_ms: u64) -> Self {
        Self {
            debounce_ms,
            last_change_ms: None,
        }
    }

    fn note_change(&mut self, now_ms: u64) {
        self.last_change_ms = Some(now_ms);
    }

    fn is_dirty(&self) -> bool {
        self.last_change_ms.is_some()
    }

    /// True once, after events stop for the debounce window; clears the dirty flag.
    fn take_refresh(&mut self, now_ms: u64) -> bool {
        match self.last_change_ms {
            Some(last) if now_ms.saturating_sub(last) >= self.debounce_ms => {
                self.last_change_ms = None;
                true
            }
            _ => false,
        }
    }
}

/// Skips the JSON rewrite when the entries are unchanged and the file is still there.
fn write_persisted_app_index_if_changed(
    path: &Path,
    previous: Option<&CachedAppIndex>,
    next: &CachedAppIndex,
) -> Result<bool, String> {
    if previous.is_some_and(|previous| previous.entries == next.entries) && path.exists() {
        return Ok(false);
    }
    write_persisted_app_index(path, next).map(|()| true)
}

static APP_INDEX_DIRTY: Mutex<AppIndexDirtyTracker> =
    Mutex::new(AppIndexDirtyTracker::new(APP_INDEX_DEBOUNCE_MS));
static APP_INDEX_WATCHER_STARTED: AtomicBool = AtomicBool::new(false);
static APP_INDEX_DEBOUNCE_PENDING: AtomicBool = AtomicBool::new(false);

fn monotonic_ms() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

/// Watcher callback: marks the index dirty and makes sure one debounce timer is running.
fn note_app_index_change() {
    APP_INDEX_DIRTY.lock_or_recover().note_change(monotonic_ms());
    if APP_INDEX_DEBOUNCE_PENDING.swap(true, Ordering::AcqRel) {
        return;
    }
    crate::sync_ext::spawn_named("jasonshell-app-index-debounce", run_debounce_loop);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DebounceStep {
    Wait,
    Refresh,
    Exit,
}

/// One debounce poll. A running refresh keeps the dirty flag for the next round; `Refresh` clears it.
fn debounce_tick(
    tracker: &mut AppIndexDirtyTracker,
    refresh_in_flight: bool,
    now_ms: u64,
) -> DebounceStep {
    if !tracker.is_dirty() {
        return DebounceStep::Exit;
    }
    if refresh_in_flight {
        return DebounceStep::Wait;
    }
    if tracker.take_refresh(now_ms) {
        DebounceStep::Refresh
    } else {
        DebounceStep::Wait
    }
}

/// A change that landed after the timer decided to exit needs a new timer.
fn debounce_needs_restart(tracker: &AppIndexDirtyTracker) -> bool {
    tracker.is_dirty()
}

fn run_debounce_loop() {
    loop {
        loop {
            std::thread::sleep(Duration::from_millis(APP_INDEX_DEBOUNCE_MS / 2));
            let step = debounce_tick(
                &mut APP_INDEX_DIRTY.lock_or_recover(),
                APP_INDEX_REFRESH_IN_FLIGHT.load(Ordering::Acquire),
                monotonic_ms(),
            );
            match step {
                DebounceStep::Wait => {}
                DebounceStep::Refresh => {
                    warm_app_index_async();
                    break;
                }
                DebounceStep::Exit => break,
            }
        }
        APP_INDEX_DEBOUNCE_PENDING.store(false, Ordering::Release);
        let restart = debounce_needs_restart(&APP_INDEX_DIRTY.lock_or_recover());
        if !restart || APP_INDEX_DEBOUNCE_PENDING.swap(true, Ordering::AcqRel) {
            return;
        }
    }
}

fn start_app_index_watcher_once() {
    if APP_INDEX_WATCHER_STARTED.swap(true, Ordering::AcqRel) {
        return;
    }
    let roots = app_roots()
        .into_iter()
        .filter(|root| {
            matches!(
                root.source,
                "currentUserStartMenu" | "allUsersStartMenu" | "pinnedTaskbar"
            )
        })
        .map(|root| root.path)
        .collect();
    super::apps_watch::start_app_index_watcher(roots, note_app_index_change);
}

#[derive(Clone, Debug)]
struct CachedAppIndex {
    indexed_at_epoch_secs: u64,
    entries: Arc<[AppIndexEntry]>,
}

impl CachedAppIndex {
    fn is_fresh(&self, now_epoch_secs: u64) -> bool {
        cache_age_secs(self.indexed_at_epoch_secs, now_epoch_secs) <= APP_INDEX_TTL.as_secs()
    }

    fn age_ms(&self, now_epoch_secs: u64) -> u64 {
        cache_age_secs(self.indexed_at_epoch_secs, now_epoch_secs) * 1_000
    }
}

#[derive(Default)]
struct AppIndexRuntimeState {
    cache: Option<CachedAppIndex>,
    cache_path: Option<PathBuf>,
    app_handle: Option<AppHandle>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct PersistedAppIndexCache {
    version: u32,
    indexed_at_epoch_secs: u64,
    entries: Vec<AppIndexEntry>,
}

impl From<PersistedAppIndexCache> for CachedAppIndex {
    fn from(value: PersistedAppIndexCache) -> Self {
        Self {
            indexed_at_epoch_secs: value.indexed_at_epoch_secs,
            entries: value.entries.into(),
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct BorrowedPersistedAppIndexCache<'a> {
    version: u32,
    indexed_at_epoch_secs: u64,
    entries: &'a [AppIndexEntry],
}

impl<'a> From<&'a CachedAppIndex> for BorrowedPersistedAppIndexCache<'a> {
    fn from(value: &'a CachedAppIndex) -> Self {
        Self {
            version: APP_INDEX_CACHE_VERSION,
            indexed_at_epoch_secs: value.indexed_at_epoch_secs,
            entries: &value.entries,
        }
    }
}

#[derive(Clone, Debug)]
struct AppRoot {
    path: PathBuf,
    extensions: &'static [&'static str],
    max_depth: usize,
    priority: i32,
    source: &'static str,
}

#[derive(Clone, Debug)]
pub(crate) struct AppsSearchRun {
    pub(crate) results: Vec<SearchResult>,
    pub(crate) timing: SearchProviderTiming,
    pub(crate) health: SearchProviderHealth,
}

struct CachedAppEntriesSnapshot {
    entries: Arc<[AppIndexEntry]>,
    cache_state: SearchProviderCacheState,
    cache_age_ms: Option<u64>,
    refresh_needed: bool,
}

pub(crate) fn search_apps(query: &str, limit: usize) -> AppsSearchRun {
    #[cfg(test)]
    record(SearchOperation::Apps);
    let started_at = crate::search::contracts::iso_now();
    let started = Instant::now();
    let snapshot = cached_app_entries(current_epoch_secs());
    let refresh_needed = snapshot.refresh_needed;
    if refresh_needed {
        warm_app_index_async();
    }
    let results = rank_apps(&snapshot.entries, query, limit);
    let result_count = results.len();
    let health_state = match (snapshot.entries.is_empty(), snapshot.cache_state) {
        (true, SearchProviderCacheState::Disabled) => SearchProviderHealthState::Disabled,
        (true, SearchProviderCacheState::Miss | SearchProviderCacheState::Indexing) => {
            SearchProviderHealthState::Indexing
        }
        _ => SearchProviderHealthState::Ready,
    };

    AppsSearchRun {
        results,
        timing: SearchProviderTiming {
            provider_id: SearchProviderId::Apps,
            started_at,
            ended_at: Some(crate::search::contracts::iso_now()),
            duration_ms: started.elapsed().as_secs_f64() * 1000.0,
            cache: snapshot.cache_state,
            cache_age_ms: snapshot.cache_age_ms,
            result_count,
            applied: true,
            discarded_as_stale: false,
        },
        health: SearchProviderHealth {
            provider_id: SearchProviderId::Apps,
            state: health_state,
            reason_code: None,
            message: Some(cache_health_message(
                snapshot.entries.len(),
                snapshot.cache_state,
                snapshot.cache_age_ms,
            )),
        },
    }
}

pub(crate) fn initialize_app_index_cache(app_handle: &AppHandle) {
    let cache_path = app_index_cache_path(app_handle).ok();
    let persisted_cache =
        cache_path
            .as_ref()
            .and_then(|path| match read_persisted_app_index(path) {
                Ok(cache) => cache,
                Err(error) => {
                    tracing::warn!(
                        "ignoring corrupt app index cache {}: {error}",
                        path.display()
                    );
                    None
                }
            });

    let runtime = app_index_runtime();
    {
        let mut guard = runtime.lock_or_recover();
        guard.cache_path = cache_path;
        guard.app_handle = Some(app_handle.clone());
        guard.cache = persisted_cache;
    }
    start_app_index_watcher_once();
}

pub(crate) fn warm_app_index_async() {
    if APP_INDEX_REFRESH_IN_FLIGHT.swap(true, Ordering::AcqRel) {
        return;
    }

    crate::sync_ext::spawn_named("jasonshell-app-index-refresh", || {
        let entry_count = refresh_app_index_cache();
        APP_INDEX_REFRESH_IN_FLIGHT.store(false, Ordering::Release);
        emit_app_index_refreshed(entry_count);
    });
}

fn refresh_app_index_cache() -> usize {
    let indexed_at_epoch_secs = current_epoch_secs();
    // One COM apartment for the whole refresh: shortcut resolves and the AppsFolder walk share it.
    #[cfg(target_os = "windows")]
    let _com = ComScope::enter();
    let entries = build_app_index(app_roots(), MAX_INDEXED_APPS);
    let apps_folder = enumerate_apps_folder()
        .into_iter()
        .filter_map(|(name, aumid)| app_entry_from_apps_folder_item(&name, &aumid))
        .collect::<Vec<_>>();
    let mut entries = merge_apps_folder_entries(entries, apps_folder);
    sort_app_entries(&mut entries);
    entries.truncate(MAX_INDEXED_APPS);
    entries.iter_mut().for_each(AppIndexEntry::prefold);
    let entry_count = entries.len();
    let cache = CachedAppIndex {
        indexed_at_epoch_secs,
        entries: entries.into(),
    };

    let (cache_path, previous) = {
        let guard = app_index_runtime().lock_or_recover();
        (guard.cache_path.clone(), guard.cache.clone())
    };
    if let Some(path) = cache_path.as_ref() {
        // In-memory `indexed_at` still advances below even when the file write is skipped.
        let _ = write_persisted_app_index_if_changed(path, previous.as_ref(), &cache);
    }

    app_index_runtime().lock_or_recover().cache = Some(cache);
    entry_count
}

fn emit_app_index_refreshed(entry_count: usize) {
    let app_handle = app_index_runtime().lock_or_recover().app_handle.clone();
    if let Some(app_handle) = app_handle {
        let _ = crate::ipc::emit::to_label(
            &app_handle,
            crate::shell_windows::TOP_BAR_LABEL,
            crate::contracts::events::SEARCH_INDEX_REFRESHED,
            AppSearchIndexRefreshedPayload {
                provider_id: "apps",
                entry_count,
                generated_at_epoch_secs: current_epoch_secs(),
            },
        );
    }
}

fn cached_app_entries(now_epoch_secs: u64) -> CachedAppEntriesSnapshot {
    let guard = app_index_runtime().lock_or_recover();
    let refresh_in_flight = APP_INDEX_REFRESH_IN_FLIGHT.load(Ordering::Acquire);
    // A debounced change claims the refresh here; during a refresh the flag is left for the next round.
    let dirty = !refresh_in_flight
        && APP_INDEX_DIRTY
            .lock_or_recover()
            .take_refresh(monotonic_ms());
    app_cache_snapshot(
        guard.cache.as_ref(),
        now_epoch_secs,
        refresh_in_flight,
        dirty,
    )
}

fn cached_app_entries_from_cache(
    cached: Option<&CachedAppIndex>,
    now_epoch_secs: u64,
    refresh_in_flight: bool,
) -> CachedAppEntriesSnapshot {
    match cached {
        Some(cached) if refresh_in_flight => CachedAppEntriesSnapshot {
            entries: Arc::clone(&cached.entries),
            cache_state: SearchProviderCacheState::Refresh,
            cache_age_ms: Some(cached.age_ms(now_epoch_secs)),
            refresh_needed: false,
        },
        Some(cached) if cached.is_fresh(now_epoch_secs) => CachedAppEntriesSnapshot {
            entries: Arc::clone(&cached.entries),
            cache_state: SearchProviderCacheState::Hit,
            cache_age_ms: Some(cached.age_ms(now_epoch_secs)),
            refresh_needed: false,
        },
        Some(cached) => CachedAppEntriesSnapshot {
            entries: Arc::clone(&cached.entries),
            cache_state: SearchProviderCacheState::Refresh,
            cache_age_ms: Some(cached.age_ms(now_epoch_secs)),
            refresh_needed: true,
        },
        None if refresh_in_flight => CachedAppEntriesSnapshot {
            entries: Arc::default(),
            cache_state: SearchProviderCacheState::Indexing,
            cache_age_ms: None,
            refresh_needed: false,
        },
        None => CachedAppEntriesSnapshot {
            entries: Arc::default(),
            cache_state: SearchProviderCacheState::Miss,
            cache_age_ms: None,
            refresh_needed: true,
        },
    }
}

fn app_roots() -> Vec<AppRoot> {
    let mut roots = Vec::new();

    if let Some(appdata) = env_path("APPDATA") {
        roots.push(AppRoot {
            path: appdata.join(r"Microsoft\Windows\Start Menu\Programs"),
            extensions: &["lnk", "appref-ms", "url"],
            max_depth: 8,
            priority: 1_550,
            source: "currentUserStartMenu",
        });
        roots.push(AppRoot {
            path: appdata.join(r"Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar"),
            extensions: &["lnk"],
            max_depth: 3,
            priority: 1_560,
            source: "pinnedTaskbar",
        });
    }

    if let Some(programdata) = env_path("PROGRAMDATA") {
        roots.push(AppRoot {
            path: programdata.join(r"Microsoft\Windows\Start Menu\Programs"),
            extensions: &["lnk", "appref-ms", "url"],
            max_depth: 8,
            priority: 1_545,
            source: "allUsersStartMenu",
        });
    }

    if let Some(local_appdata) = env_path("LOCALAPPDATA") {
        roots.push(AppRoot {
            path: local_appdata.join(r"Microsoft\WindowsApps"),
            extensions: &["exe", "lnk", "appref-ms"],
            max_depth: 2,
            priority: 1_500,
            source: "windowsApps",
        });
    }

    for name in ["LOCALAPPDATA", "ProgramFiles", "ProgramFiles(x86)"] {
        if let Some(path) = env_path(name) {
            roots.push(AppRoot {
                path: path.join("Programs"),
                extensions: &["exe", "lnk", "appref-ms"],
                max_depth: 5,
                priority: 1_450,
                source: "programs",
            });
        }
    }

    roots
}

fn env_path(name: &str) -> Option<PathBuf> {
    env::var_os(name)
        .map(PathBuf::from)
        .filter(|path| path.exists())
}

fn build_app_index(roots: Vec<AppRoot>, limit: usize) -> Vec<AppIndexEntry> {
    let mut entries_by_key: HashMap<String, AppIndexEntry> = HashMap::new();
    // Shared COM apartment for every shortcut resolve in this build (nests under a refresh's scope).
    #[cfg(target_os = "windows")]
    let _com = ComScope::enter();

    for root in roots {
        if !root.path.exists() {
            continue;
        }
        collect_app_entries(&root, limit, &mut entries_by_key);
    }

    let entries = entries_by_key.into_values().collect::<Vec<_>>();
    let mut entries = collapse_duplicate_app_identities(entries);
    sort_app_entries(&mut entries);
    entries.truncate(limit);
    entries.iter_mut().for_each(AppIndexEntry::prefold);
    entries
}

fn collect_app_entries(
    root: &AppRoot,
    limit: usize,
    entries_by_key: &mut HashMap<String, AppIndexEntry>,
) {
    let mut stack = vec![(root.path.clone(), 0usize)];
    let mut visited = 0usize;

    while let Some((dir, depth)) = stack.pop() {
        visited += 1;
        if visited > MAX_VISITED_APP_DIRS || entries_by_key.len() >= limit {
            break;
        }

        let mut children = read_sorted_dir(&dir);
        children.reverse();
        for child in children {
            let path = child.path();
            if path.is_dir() {
                if depth < root.max_depth && !should_skip_dir(&path) {
                    stack.push((path, depth + 1));
                }
            } else if has_extension(&path, root.extensions) {
                push_app_entry(path, root, entries_by_key);
            }
        }
    }
}

fn push_app_entry(
    path: PathBuf,
    root: &AppRoot,
    entries_by_key: &mut HashMap<String, AppIndexEntry>,
) {
    let title = display_name(&path);
    // Shortcuts stay the launch path (arguments, working dir and AUMID apply); the resolved target is
    // only a dedupe/icon hint.
    let info = shortcut_info_for(&path);
    let dedupe_key = app_dedupe_key(info.target.as_deref().unwrap_or(&path), &info.arguments);
    let candidate = AppIndexEntry {
        aliases: app_aliases(&title, &path),
        title,
        path,
        source: root.source.to_string(),
        priority: root.priority,
        arguments: info.arguments,
        target: info.target,
        aumid: info.aumid,
        folded: PrefoldedFields::default(),
    };

    if let Some(existing) = entries_by_key.get_mut(&dedupe_key) {
        merge_aliases(existing, &candidate.aliases);
        if should_replace_entry(existing, &candidate) {
            let merged_aliases = merged_aliases(existing, &candidate.aliases);
            *existing = candidate;
            existing.aliases = merged_aliases;
        }
        return;
    }

    entries_by_key.insert(dedupe_key, candidate);
}

fn should_replace_entry(existing: &AppIndexEntry, candidate: &AppIndexEntry) -> bool {
    let existing_windows_apps = entry_is_windows_apps(existing);
    let candidate_windows_apps = entry_is_windows_apps(candidate);
    if existing_windows_apps != candidate_windows_apps {
        return !candidate_windows_apps;
    }
    if existing.priority == candidate.priority {
        return source_rank(&candidate.source) > source_rank(&existing.source);
    }
    candidate.priority > existing.priority
}

fn merge_aliases(existing: &mut AppIndexEntry, aliases: &[String]) {
    existing.aliases = merged_aliases(existing, aliases);
}

fn merged_aliases(existing: &AppIndexEntry, aliases: &[String]) -> Vec<String> {
    let mut merged = existing.aliases.clone();
    let mut seen = merged
        .iter()
        .map(|alias| alias.to_lowercase())
        .collect::<HashSet<_>>();
    for alias in aliases {
        let key = alias.to_lowercase();
        if seen.insert(key) {
            merged.push(alias.clone());
        }
    }
    merged
}

/// Shortcut details for `.lnk` files (COM scope must already be held); empty for everything else.
fn shortcut_info_for(path: &Path) -> ShortcutInfo {
    #[cfg(target_os = "windows")]
    {
        if has_lnk_extension(path) {
            return resolve_shortcut_info_in_com(path).unwrap_or_default();
        }
    }
    let _ = path;
    ShortcutInfo::default()
}

fn collapse_duplicate_app_identities(entries: Vec<AppIndexEntry>) -> Vec<AppIndexEntry> {
    let mut by_identity: HashMap<String, AppIndexEntry> = HashMap::new();
    for entry in entries {
        let identity_key = app_identity_key(&entry);
        if let Some(existing) = by_identity.get_mut(&identity_key) {
            merge_aliases(existing, &entry.aliases);
            if should_replace_entry(existing, &entry) {
                let merged = merged_aliases(existing, &entry.aliases);
                *existing = entry;
                existing.aliases = merged;
            }
            continue;
        }
        by_identity.insert(identity_key, entry);
    }
    by_identity.into_values().collect()
}

fn app_identity_key(entry: &AppIndexEntry) -> String {
    let title_key = normalize(&entry.title);
    let stem_key = entry
        .path
        .file_stem()
        .map(|stem| normalize(&stem.to_string_lossy()))
        .unwrap_or_default();
    format!("{title_key}|{stem_key}|{}", entry.arguments.trim())
}

/// WindowsApps alias either as the row path or behind a shortcut's resolved target.
fn entry_is_windows_apps(entry: &AppIndexEntry) -> bool {
    is_windows_apps_path(&entry.path)
        || entry
            .target
            .as_deref()
            .is_some_and(is_windows_apps_path)
}

fn is_windows_apps_path(path: &Path) -> bool {
    let normalized = path
        .to_string_lossy()
        .replace('/', r"\")
        .to_ascii_lowercase();
    normalized.contains(r"\microsoft\windowsapps\")
}

fn source_rank(source: &str) -> i32 {
    match source {
        "pinnedTaskbar" => 4,
        "currentUserStartMenu" => 3,
        "allUsersStartMenu" => 2,
        "programs" => 1,
        "windowsApps" => 0,
        _ => -1,
    }
}

fn rank_apps(entries: &[AppIndexEntry], query: &str, limit: usize) -> Vec<SearchResult> {
    let tokens = query_tokens(query);
    if tokens.is_empty() || limit == 0 {
        return Vec::new();
    }

    let path_like = query.contains([':', '\\', '/']);
    let mut results = entries
        .iter()
        .filter_map(|entry| {
            score_app(entry, &tokens, path_like).map(|(score, matched)| {
                let record_key = format!(
                    "app:{}",
                    normalize_record_key(&entry.path.display().to_string())
                );
                (entry, score, matched, record_key)
            })
        })
        .collect::<Vec<_>>();
    results.sort_by(|left, right| {
        right
            .1
            .cmp(&left.1)
            .then(
                left.0
                    .title
                    .to_lowercase()
                    .cmp(&right.0.title.to_lowercase()),
            )
            .then(left.0.title.cmp(&right.0.title))
            .then(left.3.cmp(&right.3))
    });
    results.truncate(limit);
    results
        .into_iter()
        .map(|(entry, score, matched, _)| app_result(entry, score, matched))
        .collect()
}

fn app_result(entry: &AppIndexEntry, score: i32, matched: MatchData) -> SearchResult {
    let path = entry.path.display().to_string();
    let record_key = format!("app:{}", normalize_record_key(&path));
    SearchResult {
        id: record_key.clone(),
        provider_id: SearchProviderId::Apps,
        kind: SearchResultKind::App,
        title: entry.title.clone(),
        subtitle: Some(format!("Application - {}", entry.source)),
        path: Some(path.clone()),
        action: SearchResultAction::OpenApp { path },
        // Title words only: install-path words made every app under `Program Files` an exact hit.
        terms: token_terms(&entry.title),
        aliases: entry.aliases.clone(),
        score,
        provider_signal: app_source_priority_signal(&entry.source),
        match_reason: matched.reason.to_string(),
        record_key,
        title_highlight_data: match matched.field {
            MatchField::Title => matched.highlight_data,
            MatchField::Hidden => full_highlight(&entry.title),
            MatchField::Subtitle => Vec::new(),
        },
        subtitle_highlight_data: Vec::new(),
        // AppsFolder rows have no file to extract an icon from.
        icon_url: if is_apps_folder_path(&entry.path.to_string_lossy()) {
            None
        } else {
            icon_url_for_path(app_icon_path(entry))
        },
        reserve: false,
    }
}

fn score_app(
    entry: &AppIndexEntry,
    tokens: &[String],
    path_like: bool,
) -> Option<(i32, MatchData)> {
    let query = tokens.join(" ");
    // Title and aliases only, unless the query itself looks like a path.
    let paths = if path_like {
        vec![entry.path.display().to_string()]
    } else {
        Vec::new()
    };
    let matched = best_match_prefolded(
        &entry.title,
        None,
        &entry.aliases,
        &paths,
        &query,
        tokens,
        true,
        Some(&entry.folded),
    )?;
    Some((entry.priority + matched.score, matched))
}

#[cfg(test)]
pub(crate) fn test_app_result_from_source(
    title: &str,
    path: &str,
    source: &str,
    query: &str,
) -> SearchResult {
    let entry = AppIndexEntry {
        title: title.to_string(),
        path: PathBuf::from(path),
        source: source.to_string(),
        aliases: app_aliases(title, Path::new(path)),
        priority: source_rank(source) * 100,
        ..Default::default()
    };
    let tokens = query_tokens(query);
    let path_like = query.contains([':', '\\', '/']);
    let (score, matched) =
        score_app(&entry, &tokens, path_like).expect("test app fixture must match query");
    app_result(&entry, score, matched)
}

#[cfg(test)]
pub(crate) fn test_app_source_priority_signal(source: &str) -> i32 {
    app_source_priority_signal(source)
}

fn app_source_priority_signal(source: &str) -> i32 {
    (source_rank(source).max(0) * 50) / 4
}

fn app_aliases(title: &str, path: &Path) -> Vec<String> {
    let mut aliases = vec![title.to_string()];
    // Raw title, not the lowercased one: CamelCase words (`PowerShell` -> `ps`) split on capitals.
    let title_acronym = matcher_acronym(title);
    if title_acronym.len() >= 2 {
        aliases.push(title_acronym.clone());
        aliases.push(
            title_acronym
                .chars()
                .map(|ch| ch.to_string())
                .collect::<Vec<_>>()
                .join(" "),
        );
    }
    if let Some(stem) = path
        .file_stem()
        .map(|value| value.to_string_lossy().to_string())
    {
        if stem != title {
            aliases.push(stem);
        }
    }
    aliases
}

fn display_name(path: &Path) -> String {
    path.file_stem()
        .or_else(|| path.file_name())
        .map(|value| value.to_string_lossy().to_string())
        .unwrap_or_else(|| path.display().to_string())
}

fn should_skip_dir(path: &Path) -> bool {
    let name = path
        .file_name()
        .map(|value| value.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    matches!(name.as_str(), "node_modules" | "target" | ".git")
}

fn has_extension(path: &Path, extensions: &[&str]) -> bool {
    path.extension()
        .map(|extension| extension.to_string_lossy().to_ascii_lowercase())
        .map(|extension| extensions.iter().any(|expected| extension == *expected))
        .unwrap_or(false)
}

#[cfg(target_os = "windows")]
fn has_lnk_extension(path: &Path) -> bool {
    path.extension()
        .map(|extension| extension.to_string_lossy().to_ascii_lowercase())
        .map(|extension| extension == "lnk")
        .unwrap_or(false)
}

#[cfg(target_os = "windows")]
fn resolve_shortcut_info_in_com(shortcut_path: &Path) -> Option<ShortcutInfo> {
    use windows::core::{Interface, PCWSTR};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Storage::FileSystem::WIN32_FIND_DATAW;
    use windows::Win32::System::Com::{
        CoCreateInstance, IPersistFile, CLSCTX_INPROC_SERVER, STGM_READ,
    };
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    use windows::Win32::UI::Shell::{SLR_NOLINKINFO, SLR_NOSEARCH, SLR_NOTRACK, SLR_NO_UI};

    let shell_link: IShellLinkW =
        unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) }.ok()?;
    let persist_file: IPersistFile = shell_link.cast().ok()?;
    let shortcut_wide = to_wide(shortcut_path);
    unsafe { persist_file.Load(PCWSTR(shortcut_wide.as_ptr()), STGM_READ) }.ok()?;
    // No link-tracking search, no UI, no network/volume probing: Resolve must stay fast and silent.
    unsafe {
        let _ = shell_link.Resolve(
            HWND::default(),
            (SLR_NOLINKINFO.0 | SLR_NO_UI.0 | SLR_NOSEARCH.0 | SLR_NOTRACK.0) as u32,
        );
    }

    let mut target_path = vec![0_u16; 1_024];
    let mut find_data = WIN32_FIND_DATAW::default();
    let target = unsafe { shell_link.GetPath(&mut target_path, &mut find_data, 0) }
        .ok()
        .map(|()| trim_wide_buffer(&target_path))
        .filter(|path| !path.is_empty())
        .map(PathBuf::from);
    let mut arguments = vec![0_u16; 2_048];
    let arguments = unsafe { shell_link.GetArguments(&mut arguments) }
        .ok()
        .map(|()| trim_wide_buffer(&arguments))
        .unwrap_or_default();
    let mut working_dir = vec![0_u16; 1_024];
    let working_dir = unsafe { shell_link.GetWorkingDirectory(&mut working_dir) }
        .ok()
        .map(|()| trim_wide_buffer(&working_dir))
        .filter(|path| !path.is_empty())
        .map(PathBuf::from);
    Some(ShortcutInfo {
        target,
        arguments,
        working_dir,
        aumid: link_aumid(&shell_link).filter(|aumid| is_valid_aumid_text(aumid)),
    })
}

#[cfg(target_os = "windows")]
fn is_valid_aumid_text(aumid: &str) -> bool {
    super::apps_folder::is_valid_aumid(aumid)
}

#[cfg(target_os = "windows")]
fn to_wide(path: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

#[cfg(target_os = "windows")]
fn trim_wide_buffer(buffer: &[u16]) -> String {
    let end = buffer
        .iter()
        .position(|value| *value == 0)
        .unwrap_or(buffer.len());
    String::from_utf16_lossy(&buffer[..end]).trim().to_string()
}

fn read_sorted_dir(path: &Path) -> Vec<fs::DirEntry> {
    let Ok(entries) = fs::read_dir(path) else {
        return Vec::new();
    };
    let mut entries = entries.filter_map(Result::ok).collect::<Vec<_>>();
    entries.sort_by_key(|entry| entry.file_name());
    entries
}

fn query_tokens(query: &str) -> Vec<String> {
    match_query_tokens(query)
}

fn token_terms(value: &str) -> Vec<String> {
    normalize(value)
        .split(' ')
        .filter(|token| !token.is_empty())
        .take(16)
        .map(str::to_string)
        .collect()
}

fn normalize_record_key(path: &str) -> String {
    path.trim().replace('/', r"\").to_lowercase()
}

fn normalize(value: &str) -> String {
    value
        .trim()
        .to_lowercase()
        .replace(['_', '-', '.', '/', '\\', ':'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn app_index_runtime() -> &'static Mutex<AppIndexRuntimeState> {
    APP_INDEX_RUNTIME.get_or_init(|| Mutex::new(AppIndexRuntimeState::default()))
}

fn app_index_cache_path(app_handle: &AppHandle) -> Result<PathBuf, String> {
    app_handle
        .path()
        .app_local_data_dir()
        .map(|dir| dir.join(APP_INDEX_CACHE_FILE))
        .map_err(|error| format!("failed to resolve app index cache path: {error}"))
}

fn read_persisted_app_index(path: &Path) -> Result<Option<CachedAppIndex>, String> {
    if !path.exists() {
        return Ok(None);
    }

    let bytes = fs::read(path)
        .map_err(|error| format!("failed to read persisted app index cache: {error}"))?;
    let persisted = serde_json::from_slice::<PersistedAppIndexCache>(&bytes)
        .map_err(|error| format!("failed to parse persisted app index cache: {error}"))?;
    if !(APP_INDEX_CACHE_MIN_VERSION..=APP_INDEX_CACHE_VERSION).contains(&persisted.version) {
        return Err(format!(
            "unsupported persisted app index cache version {}",
            persisted.version
        ));
    }
    let older_format = persisted.version < APP_INDEX_CACHE_VERSION;
    let mut persisted = persisted;
    persisted.entries.iter_mut().for_each(AppIndexEntry::prefold);
    let mut cache: CachedAppIndex = persisted.into();
    if older_format {
        // Rows are kept, but stamping them as ancient makes the first search rebuild the new fields.
        cache.indexed_at_epoch_secs = 0;
    }
    Ok(Some(cache))
}

fn write_persisted_app_index(path: &Path, cache: &CachedAppIndex) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("failed to create app index cache directory: {error}"))?;
    }
    let bytes = serde_json::to_vec(&BorrowedPersistedAppIndexCache::from(cache))
        .map_err(|error| format!("failed to serialize app index cache: {error}"))?;
    fs::write(path, bytes).map_err(|error| format!("failed to write app index cache: {error}"))
}

fn cache_health_message(
    entry_count: usize,
    cache_state: SearchProviderCacheState,
    cache_age_ms: Option<u64>,
) -> String {
    let age_suffix = cache_age_ms
        .map(|age_ms| format!(", age={}ms", age_ms))
        .unwrap_or_default();
    format!("cached app index has {entry_count} rows, state={cache_state:?}{age_suffix}")
}

fn cache_age_secs(indexed_at_epoch_secs: u64, now_epoch_secs: u64) -> u64 {
    now_epoch_secs.saturating_sub(indexed_at_epoch_secs)
}

fn current_epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn phase2_app_source_priority_signals_match_approved_cap_scale() {
        assert_eq!(test_app_source_priority_signal("pinnedTaskbar"), 50);
        assert_eq!(test_app_source_priority_signal("currentUserStartMenu"), 37);
        assert_eq!(test_app_source_priority_signal("allUsersStartMenu"), 25);
        assert_eq!(test_app_source_priority_signal("programs"), 12);
        assert_eq!(test_app_source_priority_signal("windowsApps"), 0);
        assert_eq!(test_app_source_priority_signal("unknown"), 0);
    }

    #[test]
    fn app_index_cache_freshness_is_bounded_by_ttl() {
        let cache = CachedAppIndex {
            indexed_at_epoch_secs: 100,
            entries: Vec::new().into(),
        };

        assert!(cache.is_fresh(105));
        assert!(cache.is_fresh(100 + 19 * 60));
        assert!(!cache.is_fresh(100 + 21 * 60));
    }

    #[test]
    fn indexes_start_menu_shortcuts_once_then_searches_in_memory() {
        let root = test_dir("apps");
        fs::create_dir_all(root.join("Media")).unwrap();
        fs::write(root.join("Media").join("Spotify.lnk"), b"shortcut").unwrap();
        let entries = build_app_index(
            vec![AppRoot {
                path: root.clone(),
                extensions: &["lnk"],
                max_depth: 4,
                priority: 1_550,
                source: "testStartMenu",
            }],
            100,
        );

        let results = rank_apps(&entries, "spotify", 5);

        fs::remove_dir_all(root).ok();
        assert_eq!(
            results.first().map(|result| result.title.as_str()),
            Some("Spotify")
        );
        assert_eq!(results[0].provider_id, SearchProviderId::Apps);
        assert!(results[0].score > 2_000);
    }

    #[test]
    fn cold_query_path_returns_cache_miss_without_scanning() {
        let snapshot = cached_app_entries_from_cache(None, 100, false);

        assert!(snapshot.entries.is_empty());
        assert_eq!(snapshot.cache_state, SearchProviderCacheState::Miss);
        assert!(snapshot.refresh_needed);
    }

    #[test]
    fn stale_app_cache_returns_existing_rows_while_refresh_is_deferred() {
        let cached = CachedAppIndex {
            indexed_at_epoch_secs: 100,
            entries: vec![AppIndexEntry {
                title: "Spotify".to_string(),
                path: PathBuf::from(r"C:\Apps\Spotify.lnk"),
                source: "test".to_string(),
                aliases: vec!["Spotify".to_string()],
                priority: 1_550,
                ..Default::default()
            }]
            .into(),
        };
        let snapshot = cached_app_entries_from_cache(Some(&cached), 100 + 21 * 60, false);

        assert_eq!(snapshot.entries.len(), 1);
        assert_eq!(snapshot.cache_state, SearchProviderCacheState::Refresh);
        assert_eq!(snapshot.cache_age_ms, Some(21 * 60 * 1_000));
        assert!(snapshot.refresh_needed);
    }

    #[test]
    fn empty_cache_reports_indexing_while_refresh_is_running() {
        let snapshot = cached_app_entries_from_cache(None, 100, true);

        assert!(snapshot.entries.is_empty());
        assert_eq!(snapshot.cache_state, SearchProviderCacheState::Indexing);
        assert!(!snapshot.refresh_needed);
    }

    #[test]
    fn fresh_cache_reports_refresh_while_startup_warm_is_running() {
        let cached = CachedAppIndex {
            indexed_at_epoch_secs: 99,
            entries: vec![AppIndexEntry {
                title: "Spotify".to_string(),
                path: PathBuf::from(r"C:\Apps\Spotify.lnk"),
                source: "test".to_string(),
                aliases: vec!["Spotify".to_string()],
                priority: 1_550,
                ..Default::default()
            }]
            .into(),
        };
        let snapshot = cached_app_entries_from_cache(Some(&cached), 100, true);

        assert_eq!(snapshot.entries.len(), 1);
        assert_eq!(snapshot.cache_state, SearchProviderCacheState::Refresh);
        assert_eq!(snapshot.cache_age_ms, Some(1_000));
        assert!(!snapshot.refresh_needed);
    }

    #[test]
    fn persisted_cache_round_trips_non_secret_metadata() {
        let root = test_dir("persisted-cache");
        fs::create_dir_all(&root).unwrap();
        let path = root.join(APP_INDEX_CACHE_FILE);
        let cache = CachedAppIndex {
            indexed_at_epoch_secs: 200,
            entries: vec![AppIndexEntry {
                title: "VS Code".to_string(),
                path: PathBuf::from(r"C:\Apps\Code.exe"),
                source: "windowsApps".to_string(),
                aliases: vec!["Code".to_string(), "VS Code".to_string()],
                priority: 1_500,
                ..Default::default()
            }]
            .into(),
        };

        write_persisted_app_index(&path, &cache).unwrap();
        let loaded = read_persisted_app_index(&path).unwrap().unwrap();

        fs::remove_dir_all(root).ok();
        assert_eq!(loaded.indexed_at_epoch_secs, 200);
        assert_eq!(loaded.entries.len(), 1);
        assert_eq!(loaded.entries[0].title, "VS Code");
        assert_eq!(loaded.entries[0].aliases, vec!["Code", "VS Code"]);
    }

    #[test]
    fn corrupt_persisted_cache_is_ignored() {
        let root = test_dir("corrupt-cache");
        fs::create_dir_all(&root).unwrap();
        let path = root.join(APP_INDEX_CACHE_FILE);
        fs::write(&path, b"{not-json").unwrap();

        let read = read_persisted_app_index(&path);

        fs::remove_dir_all(root).ok();
        assert!(read.is_err());
    }

    #[test]
    fn app_results_outrank_incidental_everything_scores() {
        let entry = AppIndexEntry {
            title: "Spotify".to_string(),
            path: PathBuf::from(
                r"C:\Users\me\AppData\Roaming\Microsoft\Windows\Start Menu\Programs\Spotify.lnk",
            ),
            source: "testStartMenu".to_string(),
            aliases: vec!["Spotify".to_string()],
            priority: 1_550,
            ..Default::default()
        };

        let result = rank_apps(&[entry], "spotify", 1).pop().unwrap();

        assert!(result.score > 2_000);
    }

    #[test]
    fn launcher_style_vs_code_query_matches_visual_studio_code() {
        let entry = AppIndexEntry {
            title: "Visual Studio Code".to_string(),
            path: PathBuf::from(r"C:\Apps\Code.exe"),
            source: "testStartMenu".to_string(),
            aliases: vec!["Code".to_string(), "Visual Studio Code".to_string()],
            priority: 1_550,
            ..Default::default()
        };

        let result = rank_apps(&[entry], "vs code", 1).pop().unwrap();

        assert_eq!(result.title, "Visual Studio Code");
        assert_eq!(result.match_reason, "tokenPrefix");
    }

    #[test]
    fn alias_only_app_match_gets_visible_highlight_fallback() {
        let entry = AppIndexEntry {
            title: "Spotify".to_string(),
            path: PathBuf::from(r"C:\Apps\Spotify.lnk"),
            source: "testStartMenu".to_string(),
            aliases: vec!["music player".to_string()],
            priority: 1_550,
            ..Default::default()
        };

        let result = rank_apps(&[entry], "music player", 1).pop().unwrap();

        assert_eq!(result.title, "Spotify");
        assert!(!result.title_highlight_data.is_empty());
    }

    #[test]
    fn app_index_collapses_duplicate_launch_paths_to_single_entry() {
        let mut deduped = HashMap::new();
        let root_a = AppRoot {
            path: PathBuf::from(r"C:\root-a"),
            extensions: &["lnk"],
            max_depth: 1,
            priority: 1_550,
            source: "startMenuA",
        };
        let root_b = AppRoot {
            path: PathBuf::from(r"C:\root-b"),
            extensions: &["lnk"],
            max_depth: 1,
            priority: 1_540,
            source: "startMenuB",
        };
        let launch_path = PathBuf::from(r"C:\Apps\Spotify.exe");
        push_app_entry(launch_path.clone(), &root_a, &mut deduped);
        push_app_entry(launch_path, &root_b, &mut deduped);

        assert_eq!(deduped.len(), 1);
        assert_eq!(
            deduped.values().next().map(|entry| entry.source.as_str()),
            Some("startMenuA")
        );
    }

    #[test]
    fn identity_collapse_prefers_non_windows_apps_path() {
        let windows_apps_entry = AppIndexEntry {
            title: "Spotify".to_string(),
            path: PathBuf::from(r"C:\Users\me\AppData\Local\Microsoft\WindowsApps\Spotify.exe"),
            source: "windowsApps".to_string(),
            aliases: vec!["Spotify".to_string()],
            priority: 1_550,
            ..Default::default()
        };
        let native_entry = AppIndexEntry {
            title: "Spotify".to_string(),
            path: PathBuf::from(r"C:\Users\me\AppData\Roaming\Spotify\Spotify.exe"),
            source: "currentUserStartMenu".to_string(),
            aliases: vec!["Spotify".to_string(), "Music".to_string()],
            priority: 1_500,
            ..Default::default()
        };

        let collapsed = collapse_duplicate_app_identities(vec![windows_apps_entry, native_entry]);

        assert_eq!(collapsed.len(), 1);
        assert!(collapsed[0]
            .path
            .to_string_lossy()
            .contains(r"\Roaming\Spotify\Spotify.exe"));
        assert!(collapsed[0].aliases.iter().any(|alias| alias == "Music"));
    }

    fn test_dir(name: &str) -> PathBuf {
        let id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        env::current_dir()
            .unwrap()
            .join("target")
            .join(format!("search-phase4-{name}-{id}"))
    }
}

#[cfg(test)]
#[path = "apps_identity_tests.rs"]
mod apps_identity_tests;

#[cfg(test)]
#[path = "apps_prefold_tests.rs"]
mod apps_prefold_tests;
