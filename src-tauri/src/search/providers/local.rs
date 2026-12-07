use crate::search::contracts::{
    SearchProviderCacheState, SearchProviderHealth, SearchProviderHealthState, SearchProviderId,
    SearchProviderTiming, SearchQueryContext, SearchResult, SearchResultAction, SearchResultKind,
};
use crate::search::icons::icon_url_for_path;
use crate::search::matcher::{best_match_with_aliases, query_tokens as match_query_tokens};
#[cfg(test)]
use crate::search::test_observer::{record, SearchOperation};
use std::env;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

/// Folder rows older than this are served stale while one background re-probe refreshes them.
pub(crate) const LOCAL_FOLDER_CACHE_TTL: Duration = Duration::from_secs(30);
const WORKSPACE_ROW_PREFIX: &str = "folder:workspace:";

/// Every filesystem check behind a folder row goes through this seam.
pub(crate) trait FolderProbe: Send + Sync {
    fn is_dir(&self, path: &Path) -> bool;
    fn exists(&self, path: &Path) -> bool;
}

struct StdFolderProbe;

impl FolderProbe for StdFolderProbe {
    fn is_dir(&self, path: &Path) -> bool {
        path.is_dir()
    }
    fn exists(&self, path: &Path) -> bool {
        path.exists()
    }
}

struct CacheEntry {
    roots: Vec<String>,
    rows: Vec<LocalRow>,
    at: Instant,
    generation: u64,
}

/// An in-flight probe older than this (by the caller's clock) is presumed hung and replaced.
pub(crate) const LOCAL_PROBE_WATCHDOG: Duration = Duration::from_secs(10);

/// At most this many probe threads may be outstanding (not yet returned) at once.
pub(crate) const LOCAL_MAX_HUNG_PROBES: usize = 3;

struct Flight {
    token: u64,
    started: Instant,
    roots: Vec<String>,
}

#[derive(Default)]
struct CacheState {
    entry: Option<CacheEntry>,
    flight: Option<Flight>,
    generation: u64,
    next_token: u64,
    /// Roots requested while a probe for other roots was in flight.
    wanted: Option<(Vec<String>, Instant)>,
}

/// Folder rows validated against the filesystem off the query path.
pub(crate) struct LocalFolderCache {
    probe: Arc<dyn FolderProbe>,
    ttl: Duration,
    watchdog: Duration,
    probe_calls: AtomicUsize,
    threads_spawned: AtomicUsize,
    /// Probe threads started and not yet returned.
    outstanding: AtomicUsize,
    passes: AtomicUsize,
    state: Mutex<CacheState>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poison| poison.into_inner())
}

/// Releases the flight if its probe thread panics (a superseded flight is left alone).
struct FlightGuard {
    cache: Arc<LocalFolderCache>,
    token: u64,
}

impl Drop for FlightGuard {
    fn drop(&mut self) {
        self.cache.outstanding.fetch_sub(1, Ordering::SeqCst);
        let mut state = lock(&self.cache.state);
        if state.flight.as_ref().is_some_and(|f| f.token == self.token) {
            state.flight = None;
        }
    }
}

/// Counts every probe call.
impl FolderProbe for LocalFolderCache {
    fn is_dir(&self, path: &Path) -> bool {
        self.probe_calls.fetch_add(1, Ordering::SeqCst);
        self.probe.is_dir(path)
    }
    fn exists(&self, path: &Path) -> bool {
        self.probe_calls.fetch_add(1, Ordering::SeqCst);
        self.probe.exists(path)
    }
}

impl LocalFolderCache {
    pub(crate) fn new() -> Self {
        Self::with_probe(Arc::new(StdFolderProbe), LOCAL_FOLDER_CACHE_TTL)
    }

    pub(crate) fn with_probe(probe: Arc<dyn FolderProbe>, ttl: Duration) -> Self {
        Self::with_probe_and_watchdog(probe, ttl, LOCAL_PROBE_WATCHDOG)
    }

    pub(crate) fn with_probe_and_watchdog(
        probe: Arc<dyn FolderProbe>,
        ttl: Duration,
        watchdog: Duration,
    ) -> Self {
        Self {
            probe,
            ttl,
            watchdog,
            probe_calls: AtomicUsize::new(0),
            threads_spawned: AtomicUsize::new(0),
            outstanding: AtomicUsize::new(0),
            passes: AtomicUsize::new(0),
            state: Mutex::default(),
        }
    }

    /// Background probe threads ever spawned.
    pub(crate) fn probe_threads_spawned(&self) -> usize {
        self.threads_spawned.load(Ordering::SeqCst)
    }

    /// Probe passes that finished, published or discarded.
    pub(crate) fn probe_passes(&self) -> usize {
        self.passes.load(Ordering::SeqCst)
    }

    /// Total `is_dir` + `exists` calls ever made through the probe.
    pub(crate) fn probe_calls(&self) -> usize {
        self.probe_calls.load(Ordering::SeqCst)
    }

    /// Drops the cached rows' freshness; the next search re-probes in the background.
    pub(crate) fn invalidate(&self) {
        lock(&self.state).generation += 1;
    }

    /// Fresh probe, never the cache. A vanished folder is evicted and reported by path.
    pub(crate) fn validate_for_activation(&self, path: &Path) -> Result<(), String> {
        if FolderProbe::is_dir(self, path) {
            return Ok(());
        }
        let wanted = path.display().to_string().to_lowercase();
        if let Some(entry) = lock(&self.state).entry.as_mut() {
            entry.rows.retain(|row| {
                row.path
                    .as_ref()
                    .is_none_or(|p| p.display().to_string().to_lowercase() != wanted)
            });
        }
        Err(format!("Folder is not accessible: {}", path.display()))
    }

    /// Cached rows for the query path (never probes) and whether a re-probe is needed.
    fn rows_for(
        self: &Arc<Self>,
        context: &SearchQueryContext,
        now: Instant,
    ) -> Vec<LocalRow> {
        let roots = context.workspace_roots.clone().unwrap_or_default();
        let mut state = lock(&self.state);
        let generation = state.generation;
        let (rows, fresh) = match state.entry.as_ref() {
            Some(entry) => {
                let same_roots = entry.roots == roots;
                let fresh = same_roots
                    && entry.generation == generation
                    && now.saturating_duration_since(entry.at) < self.ttl;
                let rows = entry
                    .rows
                    .iter()
                    .filter(|row| same_roots || !row.id.starts_with(WORKSPACE_ROW_PREFIX))
                    .cloned()
                    .collect();
                (rows, fresh)
            }
            None => (Vec::new(), false),
        };
        let replace_hung = state
            .flight
            .as_ref()
            .is_some_and(|f| now.saturating_duration_since(f.started) >= self.watchdog);
        match state.flight.as_ref() {
            Some(flight) if !replace_hung => {
                // Single flight: remember different roots; the landing pass chains one re-probe.
                state.wanted = (flight.roots != roots).then(|| (roots, now));
            }
            // Too many probes already stuck on a hung filesystem: keep serving stale rows.
            _ if self.outstanding.load(Ordering::SeqCst) >= LOCAL_MAX_HUNG_PROBES => {}
            None if fresh => {}
            _ => {
                // A new token supersedes any hung pass: its late result is discarded.
                state.next_token += 1;
                let token = state.next_token;
                state.wanted = None;
                let generation = state.generation;
                state.flight = Some(Flight {
                    token,
                    started: now,
                    roots: roots.clone(),
                });
                drop(state);
                if !self.spawn_refresh(roots, now, generation, token) {
                    let mut state = lock(&self.state);
                    if state.flight.as_ref().is_some_and(|f| f.token == token) {
                        state.flight = None;
                    }
                }
            }
        }
        rows
    }

    fn spawn_refresh(
        self: &Arc<Self>,
        roots: Vec<String>,
        now: Instant,
        generation: u64,
        token: u64,
    ) -> bool {
        // The guard's drop releases this, on thread exit, panic, or a failed spawn.
        self.outstanding.fetch_add(1, Ordering::SeqCst);
        let guard = FlightGuard {
            cache: Arc::clone(self),
            token,
        };
        let spawned = std::thread::Builder::new()
            .name("jasonshell-search-local-folders".into())
            .spawn(move || {
                let cache = Arc::clone(&guard.cache);
                let (mut roots, mut at, mut generation) = (roots, now, generation);
                loop {
                    let rows = folder_rows(cache.as_ref(), &roots);
                    let mut state = lock(&cache.state);
                    let current = state.flight.as_ref().is_some_and(|f| f.token == token);
                    let mut chained = None;
                    if current {
                        state.entry = Some(CacheEntry {
                            roots: roots.clone(),
                            rows,
                            at,
                            generation,
                        });
                        chained = state.wanted.take().filter(|(wanted, _)| *wanted != roots);
                        match &chained {
                            Some((wanted, wanted_at)) => {
                                if let Some(flight) = state.flight.as_mut() {
                                    flight.roots = wanted.clone();
                                    flight.started = *wanted_at;
                                }
                            }
                            None => state.flight = None,
                        }
                    }
                    let next_generation = state.generation;
                    drop(state);
                    cache.passes.fetch_add(1, Ordering::SeqCst);
                    match chained {
                        Some((wanted, wanted_at)) => {
                            roots = wanted;
                            at = wanted_at;
                            generation = next_generation;
                        }
                        None => break,
                    }
                }
                drop(guard);
            })
            .is_ok();
        if spawned {
            self.threads_spawned.fetch_add(1, Ordering::SeqCst);
        }
        spawned
    }
}

static LOCAL_FOLDER_CACHE: OnceLock<Arc<LocalFolderCache>> = OnceLock::new();

pub(crate) fn local_folder_cache() -> &'static Arc<LocalFolderCache> {
    LOCAL_FOLDER_CACHE.get_or_init(|| Arc::new(LocalFolderCache::new()))
}

/// Starts the first folder probe in the background so the first search has folder rows.
pub(crate) fn prewarm_local_folder_cache() {
    let _ = local_folder_cache().rows_for(&SearchQueryContext::default(), Instant::now());
}

#[derive(Clone, Debug)]
struct LocalRow {
    id: String,
    title: String,
    subtitle: String,
    path: Option<PathBuf>,
    kind: SearchResultKind,
    provider_id: SearchProviderId,
    action: SearchResultAction,
    aliases: Vec<String>,
    priority: i32,
}

#[derive(Clone, Debug)]
pub(crate) struct LocalSearchRun {
    pub(crate) results: Vec<SearchResult>,
    pub(crate) timing: SearchProviderTiming,
    pub(crate) health: SearchProviderHealth,
}

pub(crate) fn search_local(
    query: &str,
    limit: usize,
    context: &SearchQueryContext,
) -> LocalSearchRun {
    #[cfg(test)]
    record(SearchOperation::Local);
    search_local_run(local_folder_cache(), query, limit, context, Instant::now())
}

/// Never touches the filesystem: folder rows come from `cache`, which re-probes in the background.
pub(crate) fn search_local_with(
    cache: &Arc<LocalFolderCache>,
    query: &str,
    limit: usize,
    context: &SearchQueryContext,
    now: Instant,
) -> LocalSearchRun {
    search_local_run(cache, query, limit, context, now)
}

fn search_local_run(
    cache: &Arc<LocalFolderCache>,
    query: &str,
    limit: usize,
    context: &SearchQueryContext,
    now: Instant,
) -> LocalSearchRun {
    let started_at = crate::search::contracts::iso_now();
    let started = Instant::now();
    let mut rows = cache.rows_for(context, now);
    rows.push(settings_command_row());
    let results = rank_local_rows(&rows, query, limit);
    let result_count = results.len();

    LocalSearchRun {
        results,
        timing: SearchProviderTiming {
            provider_id: SearchProviderId::LocalFolders,
            started_at,
            ended_at: Some(crate::search::contracts::iso_now()),
            duration_ms: started.elapsed().as_secs_f64() * 1000.0,
            cache: SearchProviderCacheState::Hit,
            cache_age_ms: None,
            result_count,
            applied: true,
            discarded_as_stale: false,
        },
        health: SearchProviderHealth {
            provider_id: SearchProviderId::LocalFolders,
            state: SearchProviderHealthState::Ready,
            reason_code: None,
            message: Some("local shell folder and command rows are bounded".to_string()),
        },
    }
}

/// The only place folder rows touch the filesystem; runs on the background probe thread.
fn folder_rows(probe: &dyn FolderProbe, workspace_roots: &[String]) -> Vec<LocalRow> {
    let mut rows = Vec::new();
    push_existing_folder_with(
        probe,
        &mut rows,
        "folder:dev-root",
        "C:\\dev",
        PathBuf::from(r"C:\dev"),
        &["dev", "developer", "code", "c dev", "c:\\dev", "c://dev"],
        1_420,
    );
    if let Ok(current_dir) = env::current_dir() {
        push_existing_folder_with(
            probe,
            &mut rows,
            "folder:workspace-current",
            current_dir
                .file_name()
                .map(|value| value.to_string_lossy().to_string())
                .unwrap_or_else(|| current_dir.display().to_string()),
            current_dir,
            &["workspace", "repo", "project", "jasonshell"],
            1_430,
        );
    }
    if let Some(profile) = env_path(probe, "USERPROFILE") {
        push_existing_folder_with(
            probe,
            &mut rows,
            "folder:user-profile",
            profile
                .file_name()
                .map(|value| value.to_string_lossy().to_string())
                .unwrap_or_else(|| "User Profile".to_string()),
            profile.clone(),
            &["home", "profile", "user"],
            1_300,
        );
        push_existing_folder_with(
            probe,
            &mut rows,
            "folder:desktop",
            "Desktop",
            profile.join("Desktop"),
            &["desktop"],
            1_360,
        );
        push_existing_folder_with(
            probe,
            &mut rows,
            "folder:downloads",
            "Downloads",
            profile.join("Downloads"),
            &["downloads", "download"],
            1_360,
        );
        push_existing_folder_with(
            probe,
            &mut rows,
            "folder:documents",
            "Documents",
            profile.join("Documents"),
            &["documents", "docs"],
            1_340,
        );
    }
    for (index, root) in workspace_roots.iter().enumerate() {
        push_existing_folder_with(
            probe,
            &mut rows,
            &format!("{WORKSPACE_ROW_PREFIX}{index}"),
            PathBuf::from(root)
                .file_name()
                .map(|value| value.to_string_lossy().to_string())
                .unwrap_or_else(|| root.clone()),
            PathBuf::from(root),
            &["workspace", "repo", "project"],
            1_410,
        );
    }
    rows
}

fn settings_command_row() -> LocalRow {
    LocalRow {
        id: "command:open-settings".to_string(),
        title: "JasonShell Settings".to_string(),
        subtitle: "Open JasonShell settings".to_string(),
        path: None,
        kind: SearchResultKind::Command,
        provider_id: SearchProviderId::Commands,
        action: SearchResultAction::RunCommand {
            command_id: "command:open-settings".to_string(),
        },
        aliases: vec![
            "control plane".to_string(),
            "jasonshell control".to_string(),
            "dashboard".to_string(),
            "settings".to_string(),
            "jasonshell settings".to_string(),
            "preferences".to_string(),
        ],
        priority: 1_250,
    }
}

#[cfg(test)]
fn push_existing_folder(
    rows: &mut Vec<LocalRow>,
    id: &str,
    title: impl Into<String>,
    path: PathBuf,
    aliases: &[&str],
    priority: i32,
) {
    push_existing_folder_with(&StdFolderProbe, rows, id, title, path, aliases, priority);
}

fn push_existing_folder_with(
    probe: &dyn FolderProbe,
    rows: &mut Vec<LocalRow>,
    id: &str,
    title: impl Into<String>,
    path: PathBuf,
    aliases: &[&str],
    priority: i32,
) {
    if !probe.is_dir(&path) {
        return;
    }
    rows.push(LocalRow {
        id: id.to_string(),
        title: title.into(),
        subtitle: format!("Folder - {}", path.display()),
        path: Some(path.clone()),
        kind: SearchResultKind::Folder,
        provider_id: SearchProviderId::LocalFolders,
        action: SearchResultAction::OpenFolder {
            path: path.display().to_string(),
        },
        aliases: aliases.iter().map(|alias| (*alias).to_string()).collect(),
        priority,
    });
}

fn env_path(probe: &dyn FolderProbe, name: &str) -> Option<PathBuf> {
    env::var_os(name)
        .map(PathBuf::from)
        .filter(|path| probe.exists(path))
}

fn rank_local_rows(rows: &[LocalRow], query: &str, limit: usize) -> Vec<SearchResult> {
    let tokens = query_tokens(query);
    if tokens.is_empty() {
        return Vec::new();
    }

    let path_like = query.contains([':', '\\', '/']);
    let mut results = rows
        .iter()
        .filter_map(|row| {
            score_local_row(row, &tokens, path_like)
                .map(|(score, reason)| local_result(row, score, reason))
        })
        .collect::<Vec<_>>();
    results.sort_by(|left, right| {
        right
            .score
            .cmp(&left.score)
            .then(left.title.cmp(&right.title))
            .then(left.record_key.cmp(&right.record_key))
    });
    results.truncate(limit);
    results
}

fn local_result(row: &LocalRow, score: i32, reason: &'static str) -> SearchResult {
    let path_text = row.path.as_ref().map(|path| path.display().to_string());
    let icon_url = row.path.as_deref().and_then(icon_url_for_path);
    SearchResult {
        id: row.id.clone(),
        provider_id: row.provider_id,
        kind: row.kind,
        title: row.title.clone(),
        subtitle: Some(row.subtitle.clone()),
        path: path_text.clone(),
        action: row.action.clone(),
        terms: token_terms(&row.title),
        aliases: row.aliases.clone(),
        score,
        provider_signal: 0,
        match_reason: reason.to_string(),
        record_key: row
            .path
            .as_ref()
            .map(|path| {
                format!(
                    "folder:{}",
                    normalize_record_key(&path.display().to_string())
                )
            })
            .unwrap_or_else(|| row.id.clone()),
        title_highlight_data: Vec::new(),
        subtitle_highlight_data: Vec::new(),
        icon_url,
        reserve: false,
    }
}

fn score_local_row(
    row: &LocalRow,
    tokens: &[String],
    path_like: bool,
) -> Option<(i32, &'static str)> {
    let query = tokens.join(" ");
    // The folder path (and the subtitle that repeats it) only counts for a path-like query.
    let paths = if path_like {
        row.path
            .iter()
            .map(|path| path.display().to_string())
            .collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    let matched = best_match_with_aliases(
        &row.title,
        path_like.then_some(row.subtitle.as_str()),
        &row.aliases,
        &paths,
        &query,
        tokens,
        true,
    )?;
    Some((row.priority + matched.score, matched.reason))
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn important_folder_queries_match_existing_dev_root_only() {
        let root = test_dir("dev-root");
        fs::create_dir_all(&root).unwrap();
        let rows = vec![LocalRow {
            id: "folder:test-dev".to_string(),
            title: "dev".to_string(),
            subtitle: format!("Folder - {}", root.display()),
            path: Some(root.clone()),
            kind: SearchResultKind::Folder,
            provider_id: SearchProviderId::LocalFolders,
            action: SearchResultAction::OpenFolder {
                path: root.display().to_string(),
            },
            aliases: vec![
                "dev".to_string(),
                "c dev".to_string(),
                "c:\\dev".to_string(),
                "c://dev".to_string(),
            ],
            priority: 1_420,
        }];

        for query in [r"C:\dev", "C://dev", "c dev", "dev"] {
            let result = rank_local_rows(&rows, query, 1).pop().unwrap();
            assert_eq!(result.kind, SearchResultKind::Folder);
            assert!(result.score >= 1_600, "{query} scores as important folder");
        }

        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn missing_important_roots_emit_no_fake_rows() {
        let mut rows = Vec::new();
        push_existing_folder(
            &mut rows,
            "folder:missing",
            "Missing",
            PathBuf::from(r"C:\path-that-should-not-exist-jasonshell"),
            &["missing"],
            1_000,
        );

        assert!(rows.is_empty());
    }

    #[test]
    fn bounded_command_rows_match_without_filesystem_scan() {
        let rows = vec![LocalRow {
            id: "command:open-settings".to_string(),
            title: "JasonShell Settings".to_string(),
            subtitle: "Open JasonShell settings".to_string(),
            path: None,
            kind: SearchResultKind::Command,
            provider_id: SearchProviderId::Commands,
            action: SearchResultAction::RunCommand {
                command_id: "command:open-settings".to_string(),
            },
            aliases: vec!["control plane".to_string()],
            priority: 1_250,
        }];

        let result = rank_local_rows(&rows, "control plane", 1).pop().unwrap();

        assert_eq!(result.provider_id, SearchProviderId::Commands);
        assert!(result.action.is_safe());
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
