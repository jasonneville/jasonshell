//! Wave-2 Lane E (ACC-08): the same program must not show up as several rows. RED until implemented.
//!
//! Registered from `search/scoring.rs`:
//!   #[cfg(test)] #[path = "app_identity_dedupe_tests.rs"] mod app_identity_dedupe_tests;
//!
//! Contract (leader decisions):
//! - An Everything App row for a `.lnk` under a Start Menu / Desktop root whose canonical identity (resolved
//!   target, or title + target stem) matches an indexed app maps onto that app: ONE row, the indexed (Apps
//!   provider) row wins, and its record key / usage key is the one kept. No `everything:app:` twin remains.
//!   At ranker level the only identity both sides always carry is the normalized TITLE, so these tests build
//!   the Everything `.lnk` titles (file stem) equal to the indexed app title.
//! - Helper executables (`*_proxy.exe`, `*_launcher.exe`, `*_pwa_launcher.exe`, `crashpad_handler.exe`,
//!   `elevation_service.exe`, `notification_helper.exe`) rank below EVERY non-helper visible row, or are
//!   dropped from the App kind (both satisfy `helpers_never_outrank_a_non_helper_row`).
//! - The top row must not change between the Local payload (indexed app only) and the Complete payload (plus
//!   Everything's Start Menu `.lnk`, Desktop `.lnk` and `chrome_proxy.exe`).

use super::{rank_visible_results, rank_visible_results_with_usage};
use crate::search::contracts::{SearchProviderId, SearchResult, SearchResultKind};
use crate::search::providers::apps;
use crate::search::providers::everything_reliability_tests::search_with_stub_sdk;
use crate::search::usage::{usage_key, UsageBook};
use crate::search_sources::everything_ffi::{EverythingSdkRawResult, EverythingSdkResultKind};
use std::path::PathBuf;

const SM_LNK: &str = r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\Google Chrome.lnk";
const USER_SM_LNK: &str =
    r"C:\Users\jason\AppData\Roaming\Microsoft\Windows\Start Menu\Programs\Google Chrome.lnk";
const DESKTOP_LNK: &str = r"C:\Users\jason\Desktop\Google Chrome.lnk";
const CHROME_EXE: &str = r"C:\Program Files\Google\Chrome\Application\chrome.exe";
const PROXY: &str = r"C:\Users\jason\AppData\Local\Google\Chrome\Application\chrome_proxy.exe";
const PWA: &str = r"C:\Users\jason\AppData\Local\Google\Chrome\Application\chrome_pwa_launcher.exe";
const CRASHPAD: &str = r"C:\Program Files\Google\Chrome\Application\125.0\crashpad_handler.exe";
const ELEVATION: &str = r"C:\Program Files\Google\Chrome\Application\125.0\elevation_service.exe";
const NOTIFY: &str = r"C:\Program Files\Google\Chrome\Application\125.0\notification_helper.exe";

const HELPER_STEMS: [&str; 6] = [
    "chrome_proxy",
    "chrome_pwa_launcher",
    "crashpad_handler",
    "elevation_service",
    "notification_helper",
    "msedge_proxy",
];

#[cfg(windows)]
fn shell_guard() -> std::sync::MutexGuard<'static, ()> {
    crate::icon_store::real_shell_icon_test_guard()
}
#[cfg(not(windows))]
fn shell_guard() {}

fn indexed(title: &str, path: &str, query: &str) -> SearchResult {
    let _guard = shell_guard();
    apps::test_app_result_from_source(title, path, "allUsersStartMenu", query)
}

fn everything(query: &str, files: &[&str]) -> Vec<SearchResult> {
    let _guard = shell_guard();
    let raws: Vec<EverythingSdkRawResult> = files
        .iter()
        .map(|path| EverythingSdkRawResult {
            full_path: PathBuf::from(path),
            kind: if path.ends_with("Extensions") {
                EverythingSdkResultKind::Folder
            } else {
                EverythingSdkResultKind::File
            },
            run_count: 0,
            highlighted_file_name: None,
        })
        .collect();
    search_with_stub_sdk(query, 50, 1, move |_, _| Ok(raws.clone()), |_| true).results
}

fn describe(rows: &[SearchResult]) -> String {
    rows.iter()
        .map(|row| {
            format!(
                "{} [{:?}/{:?}] id={} score={}",
                row.title, row.provider_id, row.kind, row.id, row.score
            )
        })
        .collect::<Vec<_>>()
        .join("\n    ")
}

fn is_helper(row: &SearchResult) -> bool {
    let stem = row
        .path
        .as_deref()
        .and_then(|path| std::path::Path::new(path).file_stem())
        .map(|stem| stem.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    HELPER_STEMS.contains(&stem.as_str())
}

static FIXTURE_ID: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static FIXTURE_ROOT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// One fixture root per test process: `target/acc08-fixtures/<pid>`. Statics never drop, so instead of
/// cleaning up at exit, the first fixture of each run deletes earlier runs' roots (skipping any touched in
/// the last hour, which may belong to a concurrent run). At most one stale set stays on disk.
fn fixture_root() -> &'static PathBuf {
    FIXTURE_ROOT.get_or_init(|| {
        let parent = std::env::current_dir()
            .unwrap()
            .join("target")
            .join("acc08-fixtures");
        let own = std::process::id().to_string();
        let stale_before = std::time::SystemTime::now() - std::time::Duration::from_secs(60 * 60);
        for entry in std::fs::read_dir(&parent).into_iter().flatten().flatten() {
            let modified = entry.metadata().and_then(|meta| meta.modified());
            if entry.file_name() != own.as_str() && modified.is_ok_and(|time| time < stale_before) {
                let _ = std::fs::remove_dir_all(entry.path());
            }
        }
        let root = parent.join(own);
        let _ = std::fs::remove_dir_all(&root);
        root
    })
}

/// Writes a REAL shell link (so `resolve_shortcut_info` can read its target) under a Desktop / Start Menu
/// style folder, which is what Everything's `is_app_candidate` requires for a `.lnk`.
/// METADATA THE FIXER MUST CARRY: the ranker has to see an Everything `.lnk` row's resolved target (and the
/// indexed row's path or target) to decide "same program"; a title match alone is not enough.
fn real_lnk(folder: &str, file: &str, target: &str) -> String {
    let id = FIXTURE_ID.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let dir = fixture_root().join(id.to_string()).join(folder);
    std::fs::create_dir_all(&dir).unwrap();
    let lnk = dir.join(file);
    write_lnk(&lnk, std::path::Path::new(target));
    lnk.display().to_string()
}

fn write_lnk(lnk: &std::path::Path, target: &std::path::Path) {
    use windows::core::{Interface, PCWSTR};
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, IPersistFile, CLSCTX_INPROC_SERVER,
        COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    let wide =
        |value: &str| -> Vec<u16> { value.encode_utf16().chain(std::iter::once(0)).collect() };
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let link: IShellLinkW =
            CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).expect("IShellLink");
        link.SetPath(PCWSTR(wide(&target.display().to_string()).as_ptr()))
            .expect("SetPath");
        let persist: IPersistFile = link.cast().expect("IPersistFile");
        persist
            .Save(PCWSTR(wide(&lnk.display().to_string()).as_ptr()), true)
            .expect("save .lnk");
    }
}

fn desktop_lnk(target: &str) -> String {
    real_lnk(r"Users\jason\Desktop", "Google Chrome.lnk", target)
}

fn start_menu_lnk(target: &str) -> String {
    real_lnk(
        r"Users\jason\AppData\Roaming\Microsoft\Windows\Start Menu\Programs",
        "Google Chrome.lnk",
        target,
    )
}

/// Indexed app (path = its resolved target `indexed_path`) plus what Everything returns for `chrome`: the
/// Start Menu `.lnk` and the Desktop `.lnk` (both REAL links targeting `CHROME_EXE`), two helpers.
fn chrome_rows(indexed_path: &str) -> Vec<SearchResult> {
    let mut rows = vec![indexed("Google Chrome", indexed_path, "chrome")];
    let start = start_menu_lnk(CHROME_EXE);
    let desktop = desktop_lnk(CHROME_EXE);
    rows.extend(everything("chrome", &[&start, &desktop, PROXY, PWA]));
    rows
}

fn google_chrome_rows(rows: &[SearchResult]) -> Vec<&SearchResult> {
    rows.iter()
        .filter(|row| row.title == "Google Chrome")
        .collect()
}

// ---- ACC-08: one row per program -----------------------------------------------------------------------

#[test]
fn fixture_everything_returns_the_lnk_rows_as_app_rows() {
    // Green guard: the real Everything mapping turns Start Menu / Desktop `.lnk` and helper exes into App rows,
    // which is exactly what makes the duplicates.
    let rows = everything("chrome", &[SM_LNK, DESKTOP_LNK, PROXY]);
    assert_eq!(rows.len(), 3);
    assert!(
        rows.iter().all(|row| row.kind == SearchResultKind::App
            && row.provider_id == SearchProviderId::Everything),
        "{}",
        describe(&rows)
    );
}

#[test]
fn everything_row_with_the_indexed_rows_own_path_is_dropped_case_and_slash_insensitively() {
    let start = start_menu_lnk(CHROME_EXE);
    let mangled = start.replace('\\', "/").to_uppercase();
    let mut rows = vec![indexed("Google Chrome", &start, "chrome")];
    rows.extend(everything("chrome", &[&mangled, PROXY, PWA]));
    let ranked = rank_visible_results("chrome", rows, 50);
    let same = google_chrome_rows(&ranked);
    assert_eq!(
        same.len(),
        1,
        "one Google Chrome row, got:\n    {}",
        describe(&ranked)
    );
    assert_eq!(
        same[0].provider_id,
        SearchProviderId::Apps,
        "the indexed row wins"
    );
    assert!(
        same[0].record_key.starts_with("app:"),
        "indexed record key kept: {}",
        same[0].record_key
    );
}

#[test]
fn indexed_target_exe_row_absorbs_everything_start_menu_and_desktop_lnk_rows() {
    // Older index shape: the indexed row's path is the resolved target, not the `.lnk`.
    let ranked = rank_visible_results("chrome", chrome_rows(CHROME_EXE), 50);
    let same = google_chrome_rows(&ranked);
    assert_eq!(
        same.len(),
        1,
        "one Google Chrome row, got:\n    {}",
        describe(&ranked)
    );
    assert_eq!(same[0].provider_id, SearchProviderId::Apps);
    assert!(
        !ranked
            .iter()
            .any(|row| row.id.starts_with("everything:app:") && row.title == "Google Chrome"),
        "no everything:app twin of the indexed app:\n    {}",
        describe(&ranked)
    );
}

#[test]
fn merged_row_keeps_the_indexed_usage_key() {
    let indexed_row = indexed("Google Chrome", CHROME_EXE, "chrome");
    let want = usage_key(&indexed_row).expect("apps are usage-counted");
    let ranked = rank_visible_results("chrome", chrome_rows(CHROME_EXE), 50);
    assert_eq!(
        google_chrome_rows(&ranked).len(),
        1,
        "one merged row:
    {}",
        describe(&ranked)
    );
    let winner = google_chrome_rows(&ranked)[0].clone();
    assert_eq!(
        usage_key(&winner),
        Some(want),
        "usage must not split between app: and everything:app: keys"
    );
    assert_eq!(winner.id, indexed_row.id);
}

#[test]
fn usage_recorded_for_the_indexed_row_lifts_the_merged_row_only_once() {
    let mut book = UsageBook::default();
    let indexed_row = indexed("Google Chrome", CHROME_EXE, "chrome");
    book.record(&usage_key(&indexed_row).expect("usage key"));
    let ranked = rank_visible_results_with_usage("chrome", chrome_rows(CHROME_EXE), 50, &book);
    assert_eq!(google_chrome_rows(&ranked).len(), 1);
    assert_eq!(ranked[0].title, "Google Chrome");
}

#[test]
fn distinct_programs_with_similar_names_are_not_merged() {
    let mut rows = vec![indexed("Google Chrome", SM_LNK, "chrome")];
    rows.extend(everything(
        "chrome",
        &[
            r"C:\Users\jason\Desktop\Google Chrome Canary.lnk",
            r"C:\Users\jason\Desktop\Chrome Remote Desktop.lnk",
        ],
    ));
    let ranked = rank_visible_results("chrome", rows, 50);
    let titles: Vec<&str> = ranked.iter().map(|row| row.title.as_str()).collect();
    for wanted in [
        "Google Chrome",
        "Google Chrome Canary",
        "Chrome Remote Desktop",
    ] {
        assert!(
            titles.contains(&wanted),
            "`{wanted}` must stay its own row: {titles:?}"
        );
    }
}

#[test]
fn an_everything_lnk_without_an_indexed_counterpart_is_kept() {
    let rows = everything("chrome", &[DESKTOP_LNK]);
    let ranked = rank_visible_results("chrome", rows, 50);
    assert_eq!(ranked.len(), 1, "{}", describe(&ranked));
    assert_eq!(ranked[0].title, "Google Chrome");
}

// ---- ACC-08: helper executables --------------------------------------------------------------------------

#[test]
fn helpers_never_outrank_a_non_helper_row() {
    let mut rows = chrome_rows(CHROME_EXE);
    rows.extend(everything("chrome", &[CRASHPAD, ELEVATION, NOTIFY]));
    // Weak non-helper rows: an Everything file and a folder that only partly match.
    rows.extend(everything(
        "chrome",
        &[r"C:\data\chrome notes.txt", r"C:\data\Chrome Extensions"],
    ));
    let ranked = rank_visible_results("chrome", rows, 50);
    let last_non_helper = ranked
        .iter()
        .rposition(|row| !is_helper(row))
        .expect("a non-helper row");
    let first_helper = ranked.iter().position(is_helper);
    if let Some(first_helper) = first_helper {
        assert!(
            first_helper > last_non_helper,
            "helper at #{first_helper} outranks non-helper at #{last_non_helper}:\n    {}",
            describe(&ranked)
        );
    }
    // The program itself leads.
    assert_eq!(ranked[0].title, "Google Chrome", "{}", describe(&ranked));
}

#[test]
fn a_helper_alone_is_still_findable_but_never_first_against_a_real_app() {
    let rows = [
        vec![indexed("Chrome Remote Desktop", SM_LNK, "chrome")],
        everything("chrome", &[PROXY]),
    ]
    .concat();
    let ranked = rank_visible_results("chrome", rows, 50);
    assert_eq!(
        ranked[0].title,
        "Chrome Remote Desktop",
        "{}",
        describe(&ranked)
    );
}

// ---- ACC-08: interim -> final churn ------------------------------------------------------------------------

#[test]
fn top_row_is_the_same_in_local_and_complete_payloads_for_chrome() {
    let local = vec![indexed("Google Chrome", CHROME_EXE, "chrome")];
    let complete = chrome_rows(CHROME_EXE);
    let before = rank_visible_results("chrome", local, 50);
    let after = rank_visible_results("chrome", complete, 50);
    assert_eq!(before[0].title, "Google Chrome");
    assert_eq!(
        (&after[0].title, &after[0].id, after[0].provider_id),
        (&before[0].title, &before[0].id, before[0].provider_id),
        "top row churned between Local and Complete:\n  local:\n    {}\n  complete:\n    {}",
        describe(&before),
        describe(&after)
    );
}

#[test]
fn top_row_is_stable_for_the_target_exe_index_shape_too() {
    let before = rank_visible_results(
        "chrome",
        vec![indexed("Google Chrome", CHROME_EXE, "chrome")],
        50,
    );
    let after = rank_visible_results("chrome", chrome_rows(CHROME_EXE), 50);
    assert_eq!(
        (&after[0].id, after[0].provider_id),
        (&before[0].id, before[0].provider_id),
        "{}",
        describe(&after)
    );
}

#[test]
fn ranking_does_not_depend_on_provider_arrival_order() {
    let rows = chrome_rows(CHROME_EXE);
    let mut reversed = rows.clone();
    reversed.reverse();
    let a = rank_visible_results("chrome", rows, 50);
    let b = rank_visible_results("chrome", reversed, 50);
    assert_eq!(
        a.iter().map(|row| row.id.clone()).collect::<Vec<_>>(),
        b.iter().map(|row| row.id.clone()).collect::<Vec<_>>()
    );
}

// ---- ACC-08 narrowing: drop only on a path/target relationship --------------------------------------------

const PORTABLE_EXE: &str =
    r"D:\Users\jason\AppData\Local\PortableApps\Google Chrome\Google Chrome.exe";

#[test]
fn a_same_title_row_with_an_unrelated_path_is_kept_but_ranked_below_the_indexed_row() {
    // A portable second install: same title, no path or target relationship to the indexed app.
    let mut rows = vec![indexed("Google Chrome", CHROME_EXE, "chrome")];
    rows.extend(everything("chrome", &[PORTABLE_EXE]));
    let ranked = rank_visible_results("chrome", rows, 50);
    let same = google_chrome_rows(&ranked);
    assert_eq!(
        same.len(),
        2,
        "the portable install stays visible:\n    {}",
        describe(&ranked)
    );
    assert_eq!(
        same[0].provider_id,
        SearchProviderId::Apps,
        "indexed row first"
    );
    assert_eq!(same[1].provider_id, SearchProviderId::Everything);
    assert!(
        same[0].score > same[1].score,
        "demoted below the indexed row:\n    {}",
        describe(&ranked)
    );
}

#[test]
fn a_desktop_lnk_targeting_an_unrelated_exe_is_kept_while_one_targeting_the_indexed_exe_is_dropped()
{
    let related = desktop_lnk(CHROME_EXE);
    let unrelated = real_lnk(
        r"Users\jason\Desktop\Portable",
        "Google Chrome.lnk",
        PORTABLE_EXE,
    );
    let mut rows = vec![indexed("Google Chrome", CHROME_EXE, "chrome")];
    rows.extend(everything("chrome", &[&related, &unrelated]));
    let ranked = rank_visible_results("chrome", rows, 50);
    let paths: Vec<String> = google_chrome_rows(&ranked)
        .iter()
        .filter(|row| row.provider_id == SearchProviderId::Everything)
        .filter_map(|row| row.path.clone())
        .collect();
    assert_eq!(
        paths,
        vec![unrelated.clone()],
        "only the unrelated .lnk survives:\n    {}",
        describe(&ranked)
    );
    assert_eq!(
        google_chrome_rows(&ranked)[0].provider_id,
        SearchProviderId::Apps
    );
}

#[test]
fn an_unrelated_same_title_row_survives_into_the_everything_scope_even_under_crowding() {
    // 60 stronger apps fill the top N; the demoted portable row must still be reserved for the Everything scope.
    let mut rows: Vec<SearchResult> = (1..=60)
        .map(|n| {
            indexed(
                &format!("chrome app {n:02}"),
                &format!(r"C:\Program Files\Chrome{n:02}\app{n:02}.exe"),
                "chrome",
            )
        })
        .collect();
    rows.push(indexed("Google Chrome", CHROME_EXE, "chrome"));
    rows.extend(everything("chrome", &[PORTABLE_EXE]));
    let ranked = rank_visible_results("chrome", rows, 50);
    assert!(
        ranked
            .iter()
            .any(|row| row.provider_id == SearchProviderId::Everything
                && row.title == "Google Chrome"),
        "portable Everything row missing from the payload (top N + reserve)"
    );
}

// ---- helper demotion is skipped when the query IS the helper ------------------------------------------------

fn helper_vs_weaker_rows(query: &str) -> Vec<SearchResult> {
    everything(
        query,
        &[
            PROXY,
            r"C:\data\chrome_proxy tools notes.txt",
            r"C:\data\old chrome proxy docs.txt",
        ],
    )
}

#[test]
fn a_query_equal_to_the_helper_stem_ranks_it_normally_and_first() {
    for query in ["chrome_proxy", "chrome proxy", "Chrome_Proxy"] {
        let ranked = rank_visible_results(query, helper_vs_weaker_rows(query), 50);
        assert_eq!(
            ranked.first().map(|row| row.title.as_str()),
            Some("chrome_proxy"),
            "`{query}` must find the helper it names, top-1:\n    {}",
            describe(&ranked)
        );
        assert!(
            ranked[0].score > 100,
            "not the demotion floor: {}",
            describe(&ranked)
        );
    }
}

#[test]
fn a_partial_query_still_demotes_the_helper_below_every_non_helper_row() {
    let ranked = rank_visible_results("chrome", helper_vs_weaker_rows("chrome"), 50);
    let helper_at = ranked.iter().position(is_helper).expect("helper present");
    assert_eq!(helper_at, ranked.len() - 1, "{}", describe(&ranked));
}

#[test]
fn usage_boost_is_preserved_for_a_helper_found_by_its_own_stem() {
    let plain = rank_visible_results("chrome_proxy", helper_vs_weaker_rows("chrome_proxy"), 50);
    let helper = plain
        .iter()
        .find(|row| is_helper(row))
        .expect("helper")
        .clone();
    let mut book = UsageBook::default();
    book.record(&usage_key(&helper).expect("usage key"));
    let boosted = rank_visible_results_with_usage(
        "chrome_proxy",
        helper_vs_weaker_rows("chrome_proxy"),
        50,
        &book,
    );
    let boosted_helper = boosted.iter().find(|row| is_helper(row)).expect("helper");
    assert!(
        boosted_helper.score > helper.score,
        "boost lost: {} vs {}",
        boosted_helper.score,
        helper.score
    );
    assert_eq!(boosted[0].title, "chrome_proxy");
}
