//! Wave-2 Lane E (ACC-07): per-scope reserve after the global 50-row cut. RED until implemented.
//!
//! Registered from `search/scoring.rs` (not `search/mod.rs`, which another lane owns):
//!   #[cfg(test)] #[path = "scope_reserve_tests.rs"] mod scope_reserve_tests;
//!
//! Contract (leader decision, `docs/audits/2026-12-06-search-speed-accuracy-audit.md` ACC-07):
//! - The ranker returns the top `N = 50` rows by global rank (unchanged), then, for each scope kind (apps,
//!   windows, settings, folders, commands, everything), up to `K = 15` ADDITIONAL best rows of that scope that
//!   are not already in the top N. Each such row carries `reserve: true` (new optional bool on
//!   `SearchResult`, camelCase on the wire, absent/false by default). Top-N rows are never flagged.
//! - Scope membership (mirrors the renderer's scope filter): apps = `kind App`; windows = `kind Window`;
//!   settings = `kind Setting`; folders = `kind Folder` (any provider); commands = `kind Command`;
//!   everything = `provider_id Everything` (any kind).
//! - Reserve rows follow the top N, in global rank order.
//! - The field is probed through serde JSON so these tests COMPILE before the field exists (runtime RED).
//! - The single seam the implementer may need to retarget is `rank()` below: reserve is requested with the
//!   production limit of 50. Calls with a smaller limit keep returning exactly `limit` rows (see
//!   `smaller_limits_stay_exact_and_unflagged`).

use super::{rank_visible_results, rank_visible_results_with_usage};
use crate::search::actions::{
    RegisteredResult, RegisteredSearch, ResultRegistry, MAX_REGISTERED_RESULTS,
};
use crate::search::contracts::{
    SearchOpenWindowContext, SearchProviderId, SearchResult, SearchResultAction, SearchResultKind,
};
use crate::search::providers::everything_reliability_tests::search_with_stub_sdk;
use crate::search::providers::{apps, open_windows};
use crate::search::usage::UsageBook;
use crate::search_sources::everything_ffi::{EverythingSdkRawResult, EverythingSdkResultKind};
use std::collections::HashSet;
use std::path::PathBuf;

const TOP_N: usize = 50;
const RESERVE_K: usize = 15;
const SCOPES: [&str; 6] = [
    "apps",
    "windows",
    "settings",
    "folders",
    "commands",
    "everything",
];

#[cfg(windows)]
fn shell_guard() -> std::sync::MutexGuard<'static, ()> {
    crate::icon_store::real_shell_icon_test_guard()
}
#[cfg(not(windows))]
fn shell_guard() {}

/// Production-shaped call: limit 50, default usage.
fn rank(query: &str, rows: Vec<SearchResult>) -> Vec<SearchResult> {
    rank_visible_results_with_usage(query, rows, TOP_N, &UsageBook::default())
}

/// The whole candidate set in global rank order (limit far above the row count, so nothing is cut).
fn full_order(query: &str, rows: &[SearchResult]) -> Vec<SearchResult> {
    rank_visible_results(query, rows.to_vec(), 10_000)
}

fn is_reserve(row: &SearchResult) -> bool {
    serde_json::to_value(row)
        .ok()
        .and_then(|value| value.get("reserve").and_then(|flag| flag.as_bool()))
        .unwrap_or(false)
}

fn in_scope(row: &SearchResult, scope: &str) -> bool {
    match scope {
        "apps" => row.kind == SearchResultKind::App,
        "windows" => row.kind == SearchResultKind::Window,
        "settings" => row.kind == SearchResultKind::Setting,
        "folders" => row.kind == SearchResultKind::Folder,
        "commands" => row.kind == SearchResultKind::Command,
        "everything" => row.provider_id == SearchProviderId::Everything,
        other => panic!("unknown scope {other}"),
    }
}

fn ids(rows: &[SearchResult]) -> Vec<String> {
    rows.iter().map(|row| row.id.clone()).collect()
}

fn describe(rows: &[SearchResult]) -> String {
    rows.iter()
        .enumerate()
        .map(|(index, row)| {
            format!(
                "#{index} {} [{:?}/{:?}] reserve={}",
                row.title,
                row.provider_id,
                row.kind,
                is_reserve(row)
            )
        })
        .collect::<Vec<_>>()
        .join("\n    ")
}

// ---- candidate builders (real constructors where possible; no struct literals) ----------------------

fn app_rows(count: usize, query: &str) -> Vec<SearchResult> {
    let _guard = shell_guard();
    (1..=count)
        .map(|n| {
            apps::test_app_result_from_source(
                &format!("{query} App {n:02}"),
                &format!(r"C:\Program Files\{query}{n:02}\{query}{n:02}.exe"),
                "allUsersStartMenu",
                query,
            )
        })
        .collect()
}

fn everything_rows(query: &str, raws: Vec<EverythingSdkRawResult>) -> Vec<SearchResult> {
    let _guard = shell_guard();
    search_with_stub_sdk(query, 100, 1, move |_, _| Ok(raws.clone()), |_| true).results
}

fn raw(path: String, kind: EverythingSdkResultKind) -> EverythingSdkRawResult {
    EverythingSdkRawResult {
        full_path: PathBuf::from(path),
        kind,
        run_count: 0,
        highlighted_file_name: None,
    }
}

fn everything_folders(query: &str, count: usize) -> Vec<SearchResult> {
    everything_rows(
        query,
        (1..=count)
            .map(|n| {
                raw(
                    format!(r"C:\data\{query} dir {n:02}"),
                    EverythingSdkResultKind::Folder,
                )
            })
            .collect(),
    )
}

fn everything_files(query: &str, count: usize) -> Vec<SearchResult> {
    everything_rows(
        query,
        (1..=count)
            .map(|n| {
                raw(
                    format!(r"C:\data\{query} notes {n:02}.txt"),
                    EverythingSdkResultKind::File,
                )
            })
            .collect(),
    )
}

fn window_rows(query: &str, count: usize) -> Vec<SearchResult> {
    let _guard = shell_guard();
    let windows: Vec<SearchOpenWindowContext> = (1..=count)
        .map(|n| SearchOpenWindowContext {
            id: format!("{n}"),
            title: format!("{query} window {n}"),
            app_name: Some("Test".to_string()),
            executable_path: Some(r"C:\WINDOWS\system32\notepad.exe".to_string()),
            icon_url: None,
        })
        .collect();
    open_windows::search_open_windows(query, 50, &windows).results
}

/// Re-tags an app row as a Setting / Command row (mutation only, so the struct can grow fields).
fn retag(
    base: &SearchResult,
    id: &str,
    title: &str,
    kind: SearchResultKind,
    provider: SearchProviderId,
    action: SearchResultAction,
) -> SearchResult {
    let mut row = base.clone();
    row.id = id.to_string();
    row.record_key = id.to_string();
    row.title = title.to_string();
    row.kind = kind;
    row.provider_id = provider;
    row.action = action;
    row.path = None;
    row.terms = vec![title.to_lowercase()];
    row.aliases = vec![title.to_string()];
    row.title_highlight_data = Vec::new();
    row
}

fn setting_rows(query: &str, count: usize) -> Vec<SearchResult> {
    let base = app_rows(1, query).remove(0);
    (1..=count)
        .map(|n| {
            retag(
                &base,
                &format!("setting:{query}-{n}"),
                &format!("{query} setting {n:02}"),
                SearchResultKind::Setting,
                SearchProviderId::Settings,
                SearchResultAction::OpenSetting {
                    uri: format!("ms-settings:{query}-{n}"),
                },
            )
        })
        .collect()
}

fn command_rows(query: &str, count: usize) -> Vec<SearchResult> {
    let base = app_rows(1, query).remove(0);
    (1..=count)
        .map(|n| {
            retag(
                &base,
                &format!("command:{query}-{n}"),
                &format!("{query} command {n:02}"),
                SearchResultKind::Command,
                SearchProviderId::Commands,
                SearchResultAction::RunCommand {
                    command_id: format!("command:{query}-{n}"),
                },
            )
        })
        .collect()
}

/// 60 apps plus a few windows/settings/commands fill the top 50; folders and Everything files (30 each) fall below the cut.
fn crowded_candidates(query: &str) -> Vec<SearchResult> {
    [
        app_rows(60, query),
        everything_folders(query, 30),
        everything_files(query, 30),
        window_rows(query, 3),
        setting_rows(query, 4),
        command_rows(query, 4),
    ]
    .concat()
}

/// The contract, derived from the plain ranking of the same candidates.
fn expected_reserve_ids(full: &[SearchResult]) -> Vec<String> {
    let top: HashSet<&str> = full.iter().take(TOP_N).map(|row| row.id.as_str()).collect();
    let mut wanted = HashSet::new();
    for scope in SCOPES {
        full.iter()
            .skip(TOP_N)
            .filter(|row| in_scope(row, scope) && !top.contains(row.id.as_str()))
            .take(RESERVE_K)
            .for_each(|row| {
                wanted.insert(row.id.clone());
            });
    }
    // Global rank order.
    full.iter()
        .skip(TOP_N)
        .filter(|row| wanted.contains(&row.id))
        .map(|row| row.id.clone())
        .collect()
}

// ---- tests --------------------------------------------------------------------------------------------

#[test]
fn crowded_fixture_is_crowded_as_designed() {
    // Guard on the fixture itself (green today): strong apps own the whole top N, so every other scope's
    // rows are below the cut and only the reserve can show them.
    let rows = crowded_candidates("alpha");
    let full = full_order("alpha", &rows);
    assert!(full.len() > TOP_N + 40, "fixture too small: {}", full.len());
    assert!(
        full.iter()
            .take(TOP_N)
            .all(|row| row.kind != SearchResultKind::Folder
                && row.provider_id != SearchProviderId::Everything),
        "top N must hold no folder and no Everything row:\n    {}",
        describe(&full[..TOP_N.min(full.len())])
    );
    for scope in ["folders", "everything", "apps"] {
        assert!(
            full.iter().skip(TOP_N).any(|row| in_scope(row, scope)),
            "{scope} rows must exist below the cut:\n    {}",
            describe(&full)
        );
    }
}

#[test]
fn top_n_stays_global_rank_and_unflagged() {
    let rows = crowded_candidates("alpha");
    let full = full_order("alpha", &rows);
    let ranked = rank("alpha", rows);
    assert!(
        ranked.len() > TOP_N,
        "reserve rows must follow the top N; got {}",
        ranked.len()
    );
    assert_eq!(
        ids(&ranked[..TOP_N]),
        ids(&full[..TOP_N]),
        "first N rows are the global top N, in order"
    );
    assert!(
        ranked[..TOP_N].iter().all(|row| !is_reserve(row)),
        "top-N rows are never flagged:\n    {}",
        describe(&ranked)
    );
}

#[test]
fn every_scope_gets_up_to_k_extra_best_rows_flagged_reserve_in_rank_order() {
    let rows = crowded_candidates("alpha");
    let full = full_order("alpha", &rows);
    let ranked = rank("alpha", rows);
    let reserve: Vec<&SearchResult> = ranked.iter().filter(|row| is_reserve(row)).collect();
    assert_eq!(
        reserve.iter().map(|row| row.id.clone()).collect::<Vec<_>>(),
        expected_reserve_ids(&full),
        "reserve set and order mismatch; ranking:\n    {}",
        describe(&ranked)
    );
    // Reserve rows come strictly after the top N.
    assert!(ranked.iter().take(TOP_N).all(|row| !is_reserve(row)));
    assert!(
        ranked.iter().skip(TOP_N).all(is_reserve),
        "everything past the top N is reserve"
    );
    assert!(ranked.len() <= TOP_N + SCOPES.len() * RESERVE_K);
}

#[test]
fn folders_and_everything_scopes_are_not_falsely_empty() {
    let rows = crowded_candidates("alpha");
    let ranked = rank("alpha", rows);
    let folders = ranked.iter().filter(|row| in_scope(row, "folders")).count();
    let everything = ranked
        .iter()
        .filter(|row| in_scope(row, "everything"))
        .count();
    assert_eq!(
        folders, RESERVE_K,
        "Folders scope shows K reserve rows although none made the top N"
    );
    assert!(
        everything >= RESERVE_K,
        "Everything scope shows at least K rows, got {everything}"
    );
    for scope in ["windows", "commands", "settings"] {
        assert!(
            ranked.iter().any(|row| in_scope(row, scope)),
            "{scope} scope must not be empty:\n    {}",
            describe(&ranked)
        );
    }
}

#[test]
fn per_scope_row_count_is_top_n_members_plus_at_most_k() {
    let rows = crowded_candidates("alpha");
    let full = full_order("alpha", &rows);
    let ranked = rank("alpha", rows);
    for scope in SCOPES {
        let candidates = full.iter().filter(|row| in_scope(row, scope)).count();
        let in_top = full
            .iter()
            .take(TOP_N)
            .filter(|row| in_scope(row, scope))
            .count();
        let shown = ranked.iter().filter(|row| in_scope(row, scope)).count();
        // A row can belong to two scopes (Everything folder), so shown can exceed the single-scope formula
        // only through the other scope's reserve, never fall below it.
        assert!(
            shown >= candidates.min(in_top + RESERVE_K),
            "{scope}: shown {shown} < min({candidates}, {in_top}+{RESERVE_K})"
        );
    }
}

#[test]
fn reserve_is_taken_in_rank_order_not_arbitrary_rows() {
    // Folders: reserve rows are the 15 BEST folders below the cut (dir 01..15 by title tie-break), not 15 of 30.
    let rows = crowded_candidates("alpha");
    let ranked = rank("alpha", rows);
    let folder_titles: Vec<String> = ranked
        .iter()
        .filter(|row| row.kind == SearchResultKind::Folder)
        .map(|row| row.title.clone())
        .collect();
    let expected: Vec<String> = (1..=RESERVE_K)
        .map(|n| format!("alpha dir {n:02}"))
        .collect();
    assert_eq!(
        folder_titles, expected,
        "best folders first, exactly K of them"
    );
}

#[test]
fn small_result_sets_have_no_reserve() {
    let rows = [
        app_rows(5, "alpha"),
        everything_folders("alpha", 5),
        window_rows("alpha", 2),
    ]
    .concat();
    let expected_len = full_order("alpha", &rows).len();
    let ranked = rank("alpha", rows);
    assert_eq!(ranked.len(), expected_len);
    assert!(expected_len >= 10 && expected_len < TOP_N);
    assert!(
        ranked.iter().all(|row| !is_reserve(row)),
        "all rows fit in the top N: {}",
        describe(&ranked)
    );
}

#[test]
fn exactly_fifty_candidates_have_no_reserve_and_fifty_one_has_one() {
    let at_n = rank("alpha", app_rows(TOP_N, "alpha"));
    assert_eq!(at_n.len(), TOP_N);
    assert!(at_n.iter().all(|row| !is_reserve(row)));
    let over = rank("alpha", app_rows(TOP_N + 1, "alpha"));
    assert_eq!(
        over.len(),
        TOP_N + 1,
        "the 51st app is reserved for the Apps scope"
    );
    assert_eq!(over.iter().filter(|row| is_reserve(row)).count(), 1);
    assert!(is_reserve(over.last().unwrap()));
}

#[test]
fn reserve_never_exceeds_k_per_scope_even_with_many_candidates() {
    let ranked = rank("alpha", app_rows(200, "alpha"));
    assert_eq!(
        ranked.len(),
        TOP_N + RESERVE_K,
        "apps: 50 + 15 reserve, not 200"
    );
    assert_eq!(
        ranked.iter().filter(|row| is_reserve(row)).count(),
        RESERVE_K
    );
}

#[test]
fn smaller_limits_stay_exact_and_unflagged() {
    let rows = crowded_candidates("alpha");
    let ranked = rank_visible_results("alpha", rows, 10);
    assert_eq!(
        ranked.len(),
        10,
        "a caller asking for 10 rows gets exactly 10"
    );
    assert!(ranked.iter().all(|row| !is_reserve(row)));
}

#[test]
fn reserve_flag_is_camel_case_on_the_wire_and_survives_a_round_trip() {
    let ranked = rank("alpha", crowded_candidates("alpha"));
    let reserve = ranked
        .iter()
        .find(|row| is_reserve(row))
        .expect("a reserve row");
    let json = serde_json::to_value(reserve).unwrap();
    assert_eq!(json["reserve"], serde_json::json!(true));
    let back: SearchResult = serde_json::from_value(json).unwrap();
    assert!(is_reserve(&back), "deserialize keeps reserve = true");
    // A normal row either omits the field or writes false; a payload without the field still deserializes.
    let normal = serde_json::to_value(&ranked[0]).unwrap();
    assert!(normal.get("reserve").is_none() || normal["reserve"] == serde_json::json!(false));
    let mut stripped = normal.clone();
    stripped.as_object_mut().unwrap().remove("reserve");
    let parsed: SearchResult = serde_json::from_value(stripped).unwrap();
    assert!(!is_reserve(&parsed), "missing field defaults to false");
}

#[test]
fn activation_registry_covers_top_n_plus_every_scope_reserve() {
    // Registry cap must hold 50 + 6 * 15 = 140 rows so reserve rows resolve like normal rows.
    assert!(MAX_REGISTERED_RESULTS >= TOP_N + SCOPES.len() * RESERVE_K);
    let ranked = rank("alpha", crowded_candidates("alpha"));
    let rows: Vec<RegisteredResult> = ranked
        .iter()
        .cloned()
        .map(|result| RegisteredResult {
            result,
            window_identity: None,
        })
        .collect();
    let last = ranked.last().unwrap().clone();
    let mut registry = ResultRegistry::new();
    assert!(registry.record(RegisteredSearch {
        sequence: 7,
        query: "alpha".to_string(),
        results: rows
    }));
    let resolved = registry
        .resolve(&last.id, &last.record_key, 7)
        .expect("last reserve row resolves");
    assert_eq!(resolved.result.id, last.id);
    assert!(
        ranked.iter().any(is_reserve),
        "registry check is only meaningful with reserve rows present"
    );
    for row in ranked.iter().filter(|row| is_reserve(row)) {
        assert!(
            registry.resolve(&row.id, &row.record_key, 7).is_ok(),
            "reserve row {} must resolve",
            row.title
        );
    }
}

// ---- folder scope ordering: match tier is never inverted by provider adjustments ---------------------------

fn local_folder_row(title: &str, path: &str) -> SearchResult {
    let mut row = everything_rows(
        "alpha",
        vec![raw(path.to_string(), EverythingSdkResultKind::Folder)],
    )
    .remove(0);
    row.provider_id = SearchProviderId::LocalFolders;
    row.id = format!("local:{path}");
    row.record_key = row.id.clone();
    row.title = title.to_string();
    row.terms = vec![title.to_lowercase()];
    row
}

#[test]
fn an_exact_everything_folder_outranks_a_weaker_local_folders_row() {
    let exact = everything_rows(
        "alpha",
        vec![raw(
            r"C:\data\alpha".to_string(),
            EverythingSdkResultKind::Folder,
        )],
    );
    let weak = local_folder_row("alpha archive 2019", r"C:\work\alpha archive 2019");
    let ranked = rank("alpha", [exact, vec![weak]].concat());
    assert_eq!(
        ranked[0].provider_id,
        SearchProviderId::Everything,
        "exact Everything folder first:\n    {}",
        describe(&ranked)
    );
    assert_eq!(ranked[0].title, "alpha");
}

#[test]
fn an_exact_local_folder_still_outranks_a_weaker_everything_folder() {
    let weak = everything_rows(
        "alpha",
        vec![raw(
            r"C:\data\alpha archive 2019".to_string(),
            EverythingSdkResultKind::Folder,
        )],
    );
    let exact = local_folder_row("alpha", r"C:\work\alpha");
    let ranked = rank("alpha", [weak, vec![exact]].concat());
    assert_eq!(ranked[0].title, "alpha", "{}", describe(&ranked));
    assert_eq!(ranked[0].provider_id, SearchProviderId::LocalFolders);
}
