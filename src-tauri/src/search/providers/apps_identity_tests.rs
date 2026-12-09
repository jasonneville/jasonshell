//! Lane B (SB-04 / SB-05 / SB-09) RED tests: app identity, launching, and index freshness.
//!
//! Registered as a child of `providers::apps` so private index items are reachable:
//!   #[cfg(test)] #[path = "apps_identity_tests.rs"] mod apps_identity_tests;
//!
//! Seam API these tests require (see report for full contract):
//! - `AppIndexEntry` derives `Default`; new `#[serde(default)]` fields
//!   `arguments: String`, `target: Option<PathBuf>`, `aumid: Option<String>`.
//! - `ShortcutInfo { target, arguments, working_dir, aumid }` + `resolve_shortcut_info(&Path)`.
//! - `app_dedupe_key(path, arguments)`, `app_icon_path(entry)`.
//! - `is_valid_aumid`, `apps_folder_launch_string`, `app_entry_from_apps_folder_item`,
//!   `merge_apps_folder_entries`.
//! - `APP_INDEX_TTL` = 20 min, `AppIndexDirtyTracker`, `app_cache_snapshot`,
//!   `write_persisted_app_index_if_changed`.

use super::*;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const AUMID_CALC: &str = "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App";

fn unique_dir(name: &str) -> PathBuf {
    let id = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    env::current_dir()
        .unwrap()
        .join("target")
        .join(format!("apps-identity-{name}-{id}"))
}

fn entry(title: &str, path: &str, arguments: &str) -> AppIndexEntry {
    AppIndexEntry {
        title: title.to_string(),
        path: PathBuf::from(path),
        source: "currentUserStartMenu".to_string(),
        aliases: vec![title.to_string()],
        priority: 1_550,
        arguments: arguments.to_string(),
        ..Default::default()
    }
}

fn cache_of(entries: Vec<AppIndexEntry>, at: u64) -> CachedAppIndex {
    CachedAppIndex {
        indexed_at_epoch_secs: at,
        entries: entries.into(),
    }
}

fn root_for(path: PathBuf) -> AppRoot {
    AppRoot {
        path,
        extensions: &["lnk"],
        max_depth: 3,
        priority: 1_550,
        source: "testStartMenu",
    }
}

fn open_app_path(result: &SearchResult) -> String {
    match &result.action {
        SearchResultAction::OpenApp { path } => path.clone(),
        other => panic!("expected OpenApp action, got {other:?}"),
    }
}

// ---------------------------------------------------------------- SB-04 (real .lnk fixtures)

#[cfg(target_os = "windows")]
mod lnk_fixture {
    use std::path::{Path, PathBuf};
    use windows::core::{Interface, PCWSTR};
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, IPersistFile, CLSCTX_INPROC_SERVER,
        COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};

    fn wide(value: &str) -> Vec<u16> {
        value.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub fn cmd_exe() -> PathBuf {
        PathBuf::from(std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into()))
            .join(r"System32\cmd.exe")
    }

    /// Writes a real shell link via IShellLinkW.
    pub fn write_lnk(lnk: &Path, target: &Path, arguments: &str) {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)
                .expect("create IShellLink");
            link.SetPath(PCWSTR(wide(&target.display().to_string()).as_ptr()))
                .expect("SetPath");
            link.SetArguments(PCWSTR(wide(arguments).as_ptr()))
                .expect("SetArguments");
            let persist: IPersistFile = link.cast().expect("IPersistFile");
            persist
                .Save(PCWSTR(wide(&lnk.display().to_string()).as_ptr()), true)
                .expect("save .lnk");
        }
    }
}

#[cfg(target_os = "windows")]
#[test]
fn sb04_resolve_shortcut_info_returns_target_and_arguments() {
    let dir = unique_dir("info");
    fs::create_dir_all(&dir).unwrap();
    let lnk = dir.join("Alpha.lnk");
    lnk_fixture::write_lnk(&lnk, &lnk_fixture::cmd_exe(), "/c echo alpha");

    let info = resolve_shortcut_info(&lnk).expect("shortcut resolves");

    fs::remove_dir_all(&dir).ok();
    assert_eq!(
        info.target
            .map(|path| path.to_string_lossy().to_ascii_lowercase()),
        Some(
            lnk_fixture::cmd_exe()
                .to_string_lossy()
                .to_ascii_lowercase()
        )
    );
    assert_eq!(info.arguments.trim(), "/c echo alpha");
}

#[cfg(target_os = "windows")]
#[test]
fn sb04_two_shortcuts_to_same_exe_with_different_args_stay_two_rows() {
    let dir = unique_dir("two-args");
    fs::create_dir_all(&dir).unwrap();
    lnk_fixture::write_lnk(
        &dir.join("Work Profile.lnk"),
        &lnk_fixture::cmd_exe(),
        "/c profile-work",
    );
    lnk_fixture::write_lnk(
        &dir.join("Home Profile.lnk"),
        &lnk_fixture::cmd_exe(),
        "/c profile-home",
    );

    let entries = build_app_index(vec![root_for(dir.clone())], 100);

    fs::remove_dir_all(&dir).ok();
    assert_eq!(
        entries.len(),
        2,
        "same exe, different args must not collapse: {entries:?}"
    );
    let mut args = entries
        .iter()
        .map(|entry| entry.arguments.trim().to_string())
        .collect::<Vec<_>>();
    args.sort();
    assert_eq!(args, vec!["/c profile-home", "/c profile-work"]);
}

#[cfg(target_os = "windows")]
#[test]
fn sb04_indexed_entry_keeps_lnk_path_and_target_as_hint_and_row_launches_lnk() {
    let dir = unique_dir("launch-lnk");
    fs::create_dir_all(&dir).unwrap();
    let lnk = dir.join("Squirrel Thing.lnk");
    lnk_fixture::write_lnk(&lnk, &lnk_fixture::cmd_exe(), "--processStart Thing.exe");

    let entries = build_app_index(vec![root_for(dir.clone())], 100);
    let results = rank_apps(&entries, "squirrel thing", 5);

    fs::remove_dir_all(&dir).ok();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].path, lnk, "index must keep the .lnk path");
    assert_eq!(
        entries[0]
            .target
            .as_ref()
            .map(|path| path.to_string_lossy().to_ascii_lowercase()),
        Some(
            lnk_fixture::cmd_exe()
                .to_string_lossy()
                .to_ascii_lowercase()
        ),
        "resolved exe is only a dedupe/icon hint"
    );
    let row = results.first().expect("row");
    assert_eq!(open_app_path(row), lnk.display().to_string());
    assert_eq!(
        row.path.as_deref(),
        Some(lnk.display().to_string().as_str())
    );
}

#[test]
fn sb04_pure_app_row_action_path_is_entry_path_not_target() {
    let mut item = entry(
        "Discord",
        r"C:\Users\me\Start Menu\Discord.lnk",
        "--processStart Discord.exe",
    );
    item.target = Some(PathBuf::from(
        r"C:\Users\me\AppData\Local\Discord\Update.exe",
    ));

    let row = rank_apps(&[item], "discord", 1).pop().unwrap();

    assert_eq!(open_app_path(&row), r"C:\Users\me\Start Menu\Discord.lnk");
    assert_ne!(
        open_app_path(&row),
        r"C:\Users\me\AppData\Local\Discord\Update.exe"
    );
}

#[test]
fn sb04_icon_comes_from_target_when_known_else_entry_path() {
    let mut item = entry("Discord", r"C:\SM\Discord.lnk", "");
    assert_eq!(app_icon_path(&item), Path::new(r"C:\SM\Discord.lnk"));
    item.target = Some(PathBuf::from(r"C:\Apps\Discord.exe"));
    assert_eq!(app_icon_path(&item), Path::new(r"C:\Apps\Discord.exe"));
}

#[test]
fn sb04_dedupe_key_includes_arguments() {
    let path = Path::new(r"C:\Apps\Update.exe");
    assert_ne!(
        app_dedupe_key(path, "--processStart Slack.exe"),
        app_dedupe_key(path, "--processStart Discord.exe")
    );
    assert_eq!(
        app_dedupe_key(path, "--processStart Slack.exe"),
        app_dedupe_key(
            Path::new(r"c:\apps\UPDATE.exe"),
            "  --processStart Slack.exe "
        )
    );
    assert_ne!(app_dedupe_key(path, ""), app_dedupe_key(path, "--x"));
}

#[test]
fn sb04_identity_collapse_keeps_same_title_with_different_args() {
    let a = entry(
        "Chrome",
        r"C:\SM1\Chrome.lnk",
        "--profile-directory=Default",
    );
    let b = entry(
        "Chrome",
        r"C:\SM2\Chrome.lnk",
        "--profile-directory=\"Profile 1\"",
    );

    let collapsed = collapse_duplicate_app_identities(vec![a, b]);

    assert_eq!(collapsed.len(), 2);
}

#[test]
fn sb04_identity_collapse_still_merges_same_title_and_same_args() {
    let mut a = entry("Chrome", r"C:\SM1\Chrome.lnk", "");
    a.priority = 1_550;
    let mut b = entry("Chrome", r"C:\SM2\Chrome.lnk", "  ");
    b.priority = 1_545;
    b.aliases.push("Browser".to_string());

    let collapsed = collapse_duplicate_app_identities(vec![a, b]);

    assert_eq!(collapsed.len(), 1);
    assert!(collapsed[0].aliases.iter().any(|alias| alias == "Browser"));
}

#[test]
fn sb04_launch_policy_accepts_existing_lnk_with_arguments_shortcut() {
    // Regression: the audited launch path must keep allowing a real .lnk file.
    let dir = unique_dir("policy");
    fs::create_dir_all(&dir).unwrap();
    let lnk = dir.join("X.lnk");
    fs::write(&lnk, b"stub").unwrap();

    let ok = crate::shell_paths::classify_app_launch_target(&lnk.display().to_string()).is_ok();

    fs::remove_dir_all(&dir).ok();
    assert!(ok);
}

// ---------------------------------------------------------------- SB-05 (AppsFolder)

#[test]
fn sb05_valid_aumids_accepted() {
    for aumid in [
        AUMID_CALC,
        "Microsoft.WindowsTerminal_8wekyb3d8bbwe!App",
        "com.squirrel.slack.slack",
        "Microsoft.Office.WINWORD.EXE.15",
        "MSTeams_8wekyb3d8bbwe!MSTeams",
    ] {
        assert!(is_valid_aumid(aumid), "{aumid} should be valid");
    }
}

#[test]
fn sb05_aumid_rejects_traversal_separators_and_oversize() {
    let too_long = "a".repeat(257);
    let max_len = "a".repeat(256);
    assert!(is_valid_aumid(&max_len));
    for bad in [
        "",
        "   ",
        r"..\..\Windows\System32\cmd.exe",
        r"Pkg\App",
        "Pkg/App",
        "..",
        "Pkg..App\\x",
        r"C:\Windows\cmd.exe",
        "shell:Startup",
        "app id with spaces\"quote",
        "Pkg_8wekyb3d8bbwe!App\0",
        "Pkg%20App",
        too_long.as_str(),
    ] {
        assert!(!is_valid_aumid(bad), "{bad:?} must be rejected");
    }
}

#[test]
fn sb05_launch_string_is_shell_appsfolder_prefix_plus_aumid() {
    assert_eq!(
        apps_folder_launch_string(AUMID_CALC).as_deref(),
        Some(r"shell:AppsFolder\Microsoft.WindowsCalculator_8wekyb3d8bbwe!App")
    );
    assert_eq!(apps_folder_launch_string(r"..\evil"), None);
}

#[test]
fn sb05_apps_folder_item_becomes_row_titled_by_display_name_with_aumid_launch() {
    let item = app_entry_from_apps_folder_item("Calculator", AUMID_CALC).expect("valid item");

    assert_eq!(item.title, "Calculator");
    assert_eq!(item.aumid.as_deref(), Some(AUMID_CALC));
    assert_eq!(item.source, "appsFolder");
    assert_eq!(
        item.path,
        PathBuf::from(r"shell:AppsFolder\Microsoft.WindowsCalculator_8wekyb3d8bbwe!App")
    );

    let row = rank_apps(&[item], "calculator", 1).pop().expect("row");
    assert_eq!(row.title, "Calculator");
    assert_eq!(row.kind, SearchResultKind::App);
    assert_eq!(
        open_app_path(&row),
        r"shell:AppsFolder\Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"
    );
}

#[test]
fn sb05_apps_folder_item_with_invalid_aumid_or_blank_name_is_dropped() {
    assert!(app_entry_from_apps_folder_item("Evil", r"..\..\cmd.exe").is_none());
    assert!(app_entry_from_apps_folder_item("   ", AUMID_CALC).is_none());
    assert!(app_entry_from_apps_folder_item("Big", &"a".repeat(300)).is_none());
}

#[test]
fn sb05_apps_folder_item_duplicating_indexed_lnk_by_title_is_skipped() {
    let lnk = entry("Windows Terminal", r"C:\SM\Windows Terminal.lnk", "");
    let dup = app_entry_from_apps_folder_item(
        "windows terminal",
        "Microsoft.WindowsTerminal_8wekyb3d8bbwe!App",
    )
    .unwrap();
    let unique = app_entry_from_apps_folder_item("Calculator", AUMID_CALC).unwrap();

    let merged = merge_apps_folder_entries(vec![lnk], vec![dup, unique]);

    let titles = merged.iter().map(|e| e.title.as_str()).collect::<Vec<_>>();
    assert_eq!(merged.len(), 2, "{titles:?}");
    assert!(titles.contains(&"Windows Terminal"));
    assert!(titles.contains(&"Calculator"));
    let terminal = merged
        .iter()
        .find(|e| e.title == "Windows Terminal")
        .unwrap();
    assert_eq!(terminal.path, PathBuf::from(r"C:\SM\Windows Terminal.lnk"));
}

#[test]
fn sb05_apps_folder_item_duplicating_indexed_lnk_by_aumid_is_skipped() {
    let mut lnk = entry("Calc (Start Menu)", r"C:\SM\Calc.lnk", "");
    lnk.aumid = Some(AUMID_CALC.to_string());
    let folder = app_entry_from_apps_folder_item("Calculator", AUMID_CALC).unwrap();

    let merged = merge_apps_folder_entries(vec![lnk], vec![folder]);

    assert_eq!(merged.len(), 1);
    assert_eq!(merged[0].path, PathBuf::from(r"C:\SM\Calc.lnk"));
}

#[test]
fn sb05_apps_folder_items_deduped_among_themselves_by_aumid() {
    let a = app_entry_from_apps_folder_item("Calculator", AUMID_CALC).unwrap();
    let b = app_entry_from_apps_folder_item("Calculator", AUMID_CALC).unwrap();

    assert_eq!(merge_apps_folder_entries(Vec::new(), vec![a, b]).len(), 1);
}

#[test]
fn sb05_launch_policy_accepts_valid_appsfolder_target_and_rejects_others() {
    use crate::shell_paths::classify_app_launch_target as classify;
    assert!(classify(r"shell:AppsFolder\Microsoft.WindowsCalculator_8wekyb3d8bbwe!App").is_ok());
    for bad in [
        r"shell:AppsFolder\..\..\cmd.exe",
        r"shell:AppsFolder\a\b",
        r"shell:AppsFolder\",
        "shell:Startup",
        "shell:AppsFolder",
        r"ms-settings:display",
        r"shell:::{20D04FE0-3AEA-1069-A2D8-08002B30309D}",
    ] {
        assert!(classify(bad).is_err(), "{bad} must be refused");
    }
}

// ---------------------------------------------------------------- SB-09 (watcher / TTL / rewrite)

#[test]
fn sb09_safety_ttl_is_twenty_minutes_not_sixty_seconds() {
    assert_eq!(APP_INDEX_TTL, Duration::from_secs(20 * 60));
}

#[test]
fn sb09_no_refresh_before_safety_ttl_without_events() {
    let cached = cache_of(vec![entry("A", r"C:\a.lnk", "")], 1_000);

    let snap = app_cache_snapshot(Some(&cached), 1_000 + 19 * 60, false, false);

    assert_eq!(snap.cache_state, SearchProviderCacheState::Hit);
    assert!(!snap.refresh_needed);
}

#[test]
fn sb09_refresh_after_safety_ttl_elapses() {
    let cached = cache_of(vec![entry("A", r"C:\a.lnk", "")], 1_000);

    let snap = app_cache_snapshot(Some(&cached), 1_000 + 21 * 60, false, false);

    assert!(snap.refresh_needed);
    assert_eq!(snap.cache_state, SearchProviderCacheState::Refresh);
    assert_eq!(snap.entries.len(), 1, "stale rows still served");
}

#[test]
fn sb09_dirty_flag_triggers_refresh_even_when_cache_is_fresh() {
    let cached = cache_of(vec![entry("A", r"C:\a.lnk", "")], 1_000);

    let snap = app_cache_snapshot(Some(&cached), 1_005, false, true);

    assert!(snap.refresh_needed);
    assert_eq!(snap.entries.len(), 1);
}

#[test]
fn sb09_dirty_flag_does_not_double_refresh_while_in_flight() {
    let cached = cache_of(vec![entry("A", r"C:\a.lnk", "")], 1_000);

    let snap = app_cache_snapshot(Some(&cached), 1_005, true, true);

    assert!(!snap.refresh_needed);
    assert_eq!(snap.cache_state, SearchProviderCacheState::Refresh);
}

#[test]
fn sb09_cold_cache_still_misses_and_requests_refresh() {
    let snap = app_cache_snapshot(None, 100, false, false);

    assert_eq!(snap.cache_state, SearchProviderCacheState::Miss);
    assert!(snap.refresh_needed);
}

#[test]
fn sb09_tracker_starts_clean_and_change_marks_dirty() {
    let mut tracker = AppIndexDirtyTracker::new(500);
    assert!(!tracker.is_dirty());
    assert!(!tracker.take_refresh(10_000));

    tracker.note_change(1_000);

    assert!(tracker.is_dirty());
}

#[test]
fn sb09_tracker_waits_for_debounce_quiet_period() {
    let mut tracker = AppIndexDirtyTracker::new(500);
    tracker.note_change(1_000);

    assert!(!tracker.take_refresh(1_200), "inside debounce window");
    assert!(tracker.is_dirty(), "still dirty after a premature poll");
    assert!(tracker.take_refresh(1_500), "quiet period elapsed");
}

#[test]
fn sb09_tracker_coalesces_event_burst_into_one_refresh() {
    let mut tracker = AppIndexDirtyTracker::new(500);
    for i in 0..10 {
        tracker.note_change(1_000 + i * 100); // last event at 1_900
    }

    assert!(
        !tracker.take_refresh(2_300),
        "burst keeps extending the window"
    );
    assert!(tracker.take_refresh(2_400));
    assert!(
        !tracker.take_refresh(9_999),
        "burst yields exactly one refresh"
    );
    assert!(!tracker.is_dirty());
}

#[test]
fn sb09_change_during_refresh_keeps_index_dirty_for_next_round() {
    let mut tracker = AppIndexDirtyTracker::new(500);
    tracker.note_change(1_000);
    assert!(tracker.take_refresh(1_600)); // refresh begins, flag cleared
    tracker.note_change(1_700); // new install lands mid-refresh

    assert!(tracker.is_dirty());
    assert!(!tracker.take_refresh(1_800));
    assert!(tracker.take_refresh(2_200));
}

#[test]
fn sb09_unchanged_entries_skip_json_rewrite() {
    let dir = unique_dir("skip-rewrite");
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join(APP_INDEX_CACHE_FILE);
    let entries = vec![entry("A", r"C:\a.lnk", "")];
    let first = cache_of(entries.clone(), 100);
    assert!(write_persisted_app_index_if_changed(&path, None, &first).unwrap());
    let before = fs::read(&path).unwrap();

    let same_entries_new_stamp = cache_of(entries, 999);
    let wrote =
        write_persisted_app_index_if_changed(&path, Some(&first), &same_entries_new_stamp).unwrap();
    let after = fs::read(&path).unwrap();

    fs::remove_dir_all(&dir).ok();
    assert!(!wrote, "no write when entries are identical");
    assert_eq!(before, after);
}

#[test]
fn sb09_changed_entries_are_rewritten() {
    let dir = unique_dir("do-rewrite");
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join(APP_INDEX_CACHE_FILE);
    let first = cache_of(vec![entry("A", r"C:\a.lnk", "")], 100);
    write_persisted_app_index_if_changed(&path, None, &first).unwrap();
    let second = cache_of(
        vec![entry("A", r"C:\a.lnk", ""), entry("B", r"C:\b.lnk", "")],
        200,
    );

    let wrote = write_persisted_app_index_if_changed(&path, Some(&first), &second).unwrap();
    let loaded = read_persisted_app_index(&path).unwrap().unwrap();

    fs::remove_dir_all(&dir).ok();
    assert!(wrote);
    assert_eq!(loaded.entries.len(), 2);
}

#[test]
fn sb09_changed_arguments_count_as_change() {
    let dir = unique_dir("args-change");
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join(APP_INDEX_CACHE_FILE);
    let first = cache_of(vec![entry("A", r"C:\a.lnk", "")], 100);
    write_persisted_app_index_if_changed(&path, None, &first).unwrap();
    let second = cache_of(vec![entry("A", r"C:\a.lnk", "--new")], 200);

    let wrote = write_persisted_app_index_if_changed(&path, Some(&first), &second).unwrap();

    fs::remove_dir_all(&dir).ok();
    assert!(wrote);
}

#[test]
fn sb09_missing_cache_file_is_written_even_if_memory_entries_match() {
    let dir = unique_dir("missing-file");
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join(APP_INDEX_CACHE_FILE);
    let entries = vec![entry("A", r"C:\a.lnk", "")];
    let prev = cache_of(entries.clone(), 100);

    let wrote =
        write_persisted_app_index_if_changed(&path, Some(&prev), &cache_of(entries, 200)).unwrap();

    let exists = path.exists();
    fs::remove_dir_all(&dir).ok();
    assert!(wrote && exists);
}

// ---------------------------------------------------------------- persisted-format compatibility

#[test]
fn old_v2_persisted_index_without_new_fields_still_loads() {
    let dir = unique_dir("old-format");
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join(APP_INDEX_CACHE_FILE);
    fs::write(
        &path,
        br#"{"version":2,"indexedAtEpochSecs":42,"entries":[
            {"title":"Spotify","path":"C:\\Apps\\Spotify.exe","source":"currentUserStartMenu",
             "aliases":["Spotify"],"priority":1550}]}"#,
    )
    .unwrap();

    let loaded = read_persisted_app_index(&path)
        .unwrap()
        .expect("old cache loads");

    fs::remove_dir_all(&dir).ok();
    assert_eq!(
        loaded.indexed_at_epoch_secs, 0,
        "v2 stamp is discarded so the first search refreshes"
    );
    assert_eq!(loaded.entries.len(), 1);
    assert_eq!(loaded.entries[0].arguments, "");
    assert_eq!(loaded.entries[0].aumid, None);
    assert_eq!(loaded.entries[0].target, None);
    assert_eq!(
        loaded.entries[0].path,
        PathBuf::from(r"C:\Apps\Spotify.exe")
    );
}

#[test]
fn persisted_index_round_trips_new_identity_fields() {
    let dir = unique_dir("round-trip");
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join(APP_INDEX_CACHE_FILE);
    let mut item = entry(
        "Discord",
        r"C:\SM\Discord.lnk",
        "--processStart Discord.exe",
    );
    item.target = Some(PathBuf::from(r"C:\Apps\Update.exe"));
    let store = app_entry_from_apps_folder_item("Calculator", AUMID_CALC).unwrap();
    write_persisted_app_index(&path, &cache_of(vec![item, store], 5)).unwrap();

    let loaded = read_persisted_app_index(&path).unwrap().unwrap();

    fs::remove_dir_all(&dir).ok();
    assert_eq!(loaded.entries[0].arguments, "--processStart Discord.exe");
    assert_eq!(
        loaded.entries[0].target,
        Some(PathBuf::from(r"C:\Apps\Update.exe"))
    );
    assert_eq!(loaded.entries[1].aumid.as_deref(), Some(AUMID_CALC));
}

#[test]
fn unknown_future_persisted_version_is_still_rejected() {
    let dir = unique_dir("future-format");
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join(APP_INDEX_CACHE_FILE);
    fs::write(
        &path,
        br#"{"version":99,"indexedAtEpochSecs":1,"entries":[]}"#,
    )
    .unwrap();

    let read = read_persisted_app_index(&path);

    fs::remove_dir_all(&dir).ok();
    assert!(read.is_err());
}

// ---------------------------------------------------------------- review follow-ups

use super::super::apps_watch::{next_watch_backoff, WatchRetryState};

/// Seam: `apps_watch::next_watch_backoff(consecutive_failures: u32) -> Duration` (never gives up):
/// 0 failures -> the base 10 s; then doubles per failure (10, 20, 40 ...), capped at 300 s.
/// Seam: `WatchRetryState::default()`, `.on_failure() -> Duration` (increments the counter and returns
/// the backoff for it), `.on_success()` (resets the counter), `.consecutive_failures() -> u32`.
#[test]
fn watch_backoff_is_capped_exponential_and_never_gives_up() {
    assert_eq!(next_watch_backoff(0), Duration::from_secs(10));
    assert_eq!(next_watch_backoff(1), Duration::from_secs(10));
    assert_eq!(next_watch_backoff(2), Duration::from_secs(20));
    assert_eq!(next_watch_backoff(3), Duration::from_secs(40));
    assert_eq!(next_watch_backoff(6), Duration::from_secs(300));
    assert_eq!(next_watch_backoff(50), Duration::from_secs(300));
    assert_eq!(
        next_watch_backoff(u32::MAX),
        Duration::from_secs(300),
        "no overflow"
    );
}

#[test]
fn watch_retry_state_resets_after_success_and_keeps_retrying() {
    let mut state = WatchRetryState::default();
    let mut last = Duration::ZERO;
    for _ in 0..20 {
        last = state.on_failure();
    }
    assert_eq!(last, Duration::from_secs(300));
    assert_eq!(state.consecutive_failures(), 20);

    state.on_success();

    assert_eq!(state.consecutive_failures(), 0);
    assert_eq!(state.on_failure(), Duration::from_secs(10));
}

#[test]
fn v2_persisted_index_loads_entries_but_forces_refresh_on_first_search() {
    let dir = unique_dir("v2-forces-refresh");
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join(APP_INDEX_CACHE_FILE);
    let now = 5_000_000;
    fs::write(
        &path,
        format!(
            r#"{{"version":2,"indexedAtEpochSecs":{now},"entries":[
            {{"title":"Spotify","path":"C:\\Apps\\Spotify.exe","source":"x","aliases":[],"priority":1}}]}}"#
        ),
    )
    .unwrap();

    let loaded = read_persisted_app_index(&path).unwrap().unwrap();
    let snap = app_cache_snapshot(Some(&loaded), now + 1, false, false);

    fs::remove_dir_all(&dir).ok();
    assert_eq!(snap.entries.len(), 1, "rows still served while refreshing");
    assert!(snap.refresh_needed);
    assert_eq!(snap.cache_state, SearchProviderCacheState::Refresh);
}

#[test]
fn v3_persisted_index_fresh_cache_does_not_force_refresh() {
    let dir = unique_dir("v3-fresh");
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join(APP_INDEX_CACHE_FILE);
    let now = 5_000_000;
    write_persisted_app_index(&path, &cache_of(vec![entry("A", r"C:\a.lnk", "")], now)).unwrap();

    let loaded = read_persisted_app_index(&path).unwrap().unwrap();
    let snap = app_cache_snapshot(Some(&loaded), now + 5, false, false);

    fs::remove_dir_all(&dir).ok();
    assert_eq!(loaded.indexed_at_epoch_secs, now);
    assert!(!snap.refresh_needed);
    assert_eq!(snap.cache_state, SearchProviderCacheState::Hit);
}

fn windows_apps_lnk(title: &str, dir: &str, target: Option<&str>, priority: i32) -> AppIndexEntry {
    let mut item = entry(title, &format!(r"{dir}\{title}.lnk"), "");
    item.priority = priority;
    item.target = target.map(PathBuf::from);
    item
}

#[test]
fn windows_apps_target_behind_lnk_is_deprioritised_in_should_replace_entry() {
    let wa_target = r"C:\Users\me\AppData\Local\Microsoft\WindowsApps\Spotify.exe";
    let via_wa = windows_apps_lnk("Spotify", r"C:\SM1", Some(wa_target), 1_600);
    let native = windows_apps_lnk("Spotify", r"C:\SM2", Some(r"C:\Apps\Spotify.exe"), 1_500);

    assert!(
        should_replace_entry(&via_wa, &native),
        "native replaces WindowsApps-backed lnk"
    );
    assert!(
        !should_replace_entry(&native, &via_wa),
        "WindowsApps-backed lnk never replaces native"
    );
}

#[test]
fn windows_apps_target_behind_lnk_loses_in_identity_collapse_like_direct_exe() {
    let wa_target = r"C:\Users\me\AppData\Local\Microsoft\WindowsApps\Spotify.exe";
    let via_wa = windows_apps_lnk("Spotify", r"C:\SM1", Some(wa_target), 1_600);
    let native = windows_apps_lnk("Spotify", r"C:\SM2", Some(r"C:\Apps\Spotify.exe"), 1_500);

    let collapsed = collapse_duplicate_app_identities(vec![via_wa, native]);

    assert_eq!(collapsed.len(), 1);
    assert_eq!(collapsed[0].path, PathBuf::from(r"C:\SM2\Spotify.lnk"));
}

/// Seam: `enum DebounceStep { Wait, Refresh, Exit }` and
/// `fn debounce_tick(tracker: &mut AppIndexDirtyTracker, refresh_in_flight: bool, now_ms: u64) -> DebounceStep`
///  - not dirty -> Exit; dirty + refresh in flight -> Wait (flag kept);
///  - dirty + debounce not elapsed -> Wait; dirty + elapsed -> Refresh (clears dirty).
/// Seam: `fn debounce_needs_restart(tracker: &AppIndexDirtyTracker) -> bool` (== is_dirty): the debounce
/// thread calls it AFTER clearing APP_INDEX_DEBOUNCE_PENDING and, when true, re-arms (swap pending, respawn).
#[test]
fn debounce_tick_decisions() {
    let mut t = AppIndexDirtyTracker::new(500);
    assert_eq!(debounce_tick(&mut t, false, 0), DebounceStep::Exit);

    t.note_change(1_000);
    assert_eq!(debounce_tick(&mut t, true, 5_000), DebounceStep::Wait);
    assert!(t.is_dirty(), "in-flight refresh must not drop the change");
    assert_eq!(debounce_tick(&mut t, false, 1_200), DebounceStep::Wait);
    assert_eq!(debounce_tick(&mut t, false, 1_500), DebounceStep::Refresh);
    assert!(!t.is_dirty());
}

#[test]
fn change_noted_after_debounce_loop_decided_to_exit_is_not_lost() {
    let mut t = AppIndexDirtyTracker::new(500);
    assert_eq!(debounce_tick(&mut t, false, 0), DebounceStep::Exit);
    assert!(!debounce_needs_restart(&t));

    // Event lands between the loop's exit decision and pending being cleared (note_app_index_change
    // saw pending=true and did not spawn a new timer).
    t.note_change(10);

    assert!(
        debounce_needs_restart(&t),
        "exit path must re-check and re-arm"
    );
}
