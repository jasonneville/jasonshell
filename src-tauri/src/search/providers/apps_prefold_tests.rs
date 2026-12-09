//! Wave-2 Lane E (SB-06): app index entries carry pre-folded title/alias data, computed once at index/build
//! time (and after a persisted-cache load), so matching an entry does not re-fold its title per keystroke.
//!
//! NOT registered by default, because it names a seam that does not exist yet (compile-RED would block the
//! whole bin test target for every lane). Register it next to `apps_identity_tests` at the end of `apps.rs`:
//!   #[cfg(test)] #[path = "apps_prefold_tests.rs"] mod apps_prefold_tests;
//!
//! SEAM REQUIRED (the only new names):
//! - `crate::search::matcher::test_fold_builds() -> usize` and `test_reset_fold_builds()`: `#[cfg(test)]`
//!   thread-local counter incremented by EVERY `FoldedField::new` (ASCII fast path included) and every
//!   `fold_with_map` call. Thread-local, so parallel tests do not interfere.
//! - Pre-folded data lives in a NON-serialized (`#[serde(skip)]`) cache on `AppIndexEntry`, filled by
//!   `build_app_index` and by `read_persisted_app_index`; `best_match_with_aliases` consumes it for the title
//!   and aliases. Ranking is unchanged (golden 16/16, MRR 1.000 must still hold).
//! Not asserted: hidden path text for a path-like query (folded on demand; path-like queries are rare).

use super::*;
use crate::search::matcher::{test_fold_builds, test_reset_fold_builds};
use std::time::{SystemTime, UNIX_EPOCH};

/// Per rank call: the query itself may be folded a few times (once per tier at worst), never per entry.
const QUERY_SIDE_BUDGET: usize = 8;

fn unique_dir(name: &str) -> PathBuf {
    let id = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    env::current_dir()
        .unwrap()
        .join("target")
        .join(format!("apps-prefold-{name}-{id}"))
}

fn exe_root(path: PathBuf) -> AppRoot {
    AppRoot {
        path,
        extensions: &["exe"],
        max_depth: 2,
        priority: 1_550,
        source: "testPrograms",
    }
}

/// `count` empty `.exe` files named `Foo Tool NNN.exe` (real index build, no COM needed for plain exes).
fn built_index(name: &str, count: usize) -> (PathBuf, Vec<AppIndexEntry>) {
    let dir = unique_dir(name);
    fs::create_dir_all(&dir).unwrap();
    for n in 0..count {
        fs::write(dir.join(format!("Foo Tool {n:03}.exe")), b"").unwrap();
    }
    let entries = build_app_index(vec![exe_root(dir.clone())], count + 10);
    assert_eq!(entries.len(), count, "fixture index size");
    (dir, entries)
}

fn fold_builds_during(entries: &[AppIndexEntry], query: &str) -> (usize, Vec<SearchResult>) {
    test_reset_fold_builds();
    let rows = rank_apps(entries, query, 50);
    (test_fold_builds(), rows)
}

#[test]
fn matching_a_built_index_does_not_refold_titles_per_entry() {
    let (dir, entries) = built_index("build", 300);
    for query in ["f", "fo", "foo", "foo t", "ft"] {
        let (builds, rows) = fold_builds_during(&entries, query);
        assert!(!rows.is_empty(), "`{query}` must still match the fixture");
        assert!(
            builds <= QUERY_SIDE_BUDGET,
            "`{query}`: {builds} fold builds over 300 entries (budget {QUERY_SIDE_BUDGET}); titles are re-folded per keystroke"
        );
    }
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn fold_work_does_not_grow_with_the_number_of_entries() {
    let (small_dir, small) = built_index("small", 20);
    let (large_dir, large) = built_index("large", 400);
    let (small_builds, _) = fold_builds_during(&small, "foo");
    let (large_builds, _) = fold_builds_during(&large, "foo");
    assert_eq!(
        small_builds, large_builds,
        "fold work must be independent of the index size (20 -> {small_builds}, 400 -> {large_builds})"
    );
    let _ = fs::remove_dir_all(small_dir);
    let _ = fs::remove_dir_all(large_dir);
}

#[test]
fn a_persisted_cache_load_prefolds_too() {
    let (dir, entries) = built_index("persist", 200);
    let cache_path = dir.join("app-index.json");
    write_persisted_app_index(
        &cache_path,
        &CachedAppIndex {
            indexed_at_epoch_secs: 1,
            entries: entries.into(),
        },
    )
    .unwrap();
    let loaded = read_persisted_app_index(&cache_path)
        .unwrap()
        .expect("cache loads");
    let (builds, rows) = fold_builds_during(&loaded.entries, "foo");
    assert!(!rows.is_empty());
    assert!(
        builds <= QUERY_SIDE_BUDGET,
        "{builds} fold builds after loading the persisted cache: the folded data was not rebuilt on load"
    );
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn prefolded_data_is_never_persisted() {
    let (dir, entries) = built_index("serde", 3);
    let value = serde_json::to_value(&entries[0]).unwrap();
    let keys: Vec<&str> = value
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    for key in &keys {
        assert!(
            [
                "title",
                "path",
                "source",
                "aliases",
                "priority",
                "arguments",
                "target",
                "aumid"
            ]
            .contains(key),
            "unexpected persisted key `{key}`: the pre-folded cache must be #[serde(skip)]"
        );
    }
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn prefolding_does_not_change_ranking() {
    let (dir, entries) = built_index("same", 120);
    let rows = rank_apps(&entries, "foo", 50);
    let titles: Vec<&str> = rows.iter().map(|row| row.title.as_str()).collect();
    let expected: Vec<String> = (0..50).map(|n| format!("Foo Tool {n:03}")).collect();
    assert_eq!(
        titles,
        expected.iter().map(String::as_str).collect::<Vec<_>>(),
        "equal-tier titles keep title order"
    );
    // Accent folding still works through the cache.
    let accented = build_accented_index();
    let rows = rank_apps(&accented, "cafe", 5);
    assert_eq!(rows.first().map(|row| row.title.as_str()), Some("Café"));
    let _ = fs::remove_dir_all(dir);
}

fn build_accented_index() -> Vec<AppIndexEntry> {
    let dir = unique_dir("accent");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("Café.exe"), b"").unwrap();
    fs::write(dir.join("Cafeteria Menu.exe"), b"").unwrap();
    let entries = build_app_index(vec![exe_root(dir.clone())], 10);
    let _ = fs::remove_dir_all(dir);
    entries
}
