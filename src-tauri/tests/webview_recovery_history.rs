//! WIN-24: relaunch history file (RED until implemented).
//!
//! # Contract for `src-tauri/src/webview_recovery/history.rs` (std only, included by path)
//!
//! A tiny file `webview-relaunches` in the per-user JasonShell state dir (same dir as the taskbar marker): one epoch
//! millisecond per line. It caps relaunch loops: at most 2 relaunches in the previous 10 minutes. Only the
//! WebView2-failure path ever reads or writes it; normal, update and installer exits never touch it.
//!
//! ```text
//! pub const FILE_NAME: &str = "webview-relaunches";
//! pub const MAX_ENTRIES: usize = 16;
//! pub const MAX_RELAUNCHES: usize = 2;
//! pub const WINDOW_MS: u64 = 600_000;
//! /// Lenient: garbage lines, blanks, zero and timestamps later than `now` are dropped; ascending; newest 16 kept.
//! pub fn parse(text: &str, now: u64) -> Vec<u64>;
//! /// True when fewer than MAX_RELAUNCHES entries are younger than WINDOW_MS (age = now - t, t <= now).
//! pub fn may_relaunch(history: &[u64], now: u64) -> bool;
//! /// `history` plus `now`, ascending, newest MAX_ENTRIES kept.
//! pub fn record(history: &[u64], now: u64) -> Vec<u64>;
//! pub fn render(history: &[u64]) -> String;          // one decimal per line, trailing newline; parse(render(h)) == h
//! /// The only I/O. Reads `path` (a missing file is empty history; ANY other read failure -> false), checks
//! /// may_relaunch (false -> false, file untouched), creates the parent dir, writes the recorded history to
//! /// `<path>.tmp`, syncs it and renames it over `path` (atomic replace), and only then returns true. Any
//! /// failure -> false (never relaunch on doubt), the old file content is kept and no `.tmp` is left behind.
//! pub fn permit_and_record(path: &std::path::Path, now: u64) -> bool;
//! ```
#[path = "../src/webview_recovery/history.rs"]
mod history;

use history::*;
use std::{
    fs,
    path::{Path, PathBuf},
};

const NOW: u64 = 1_800_000_000_000;

struct Dir(PathBuf);
impl Dir {
    fn new(tag: &str) -> Dir {
        let path = std::env::temp_dir().join(format!(
            "jasonshell-wvr-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&path).unwrap();
        Dir(path)
    }
    fn file(&self) -> PathBuf {
        self.0.join(FILE_NAME)
    }
    fn tmp(&self) -> PathBuf {
        self.0.join(format!("{FILE_NAME}.tmp"))
    }
}
impl Drop for Dir {
    // Test-only cleanup of a file this test made read-only; never a production permission change.
    #[allow(clippy::permissions_set_readonly_false)]
    fn drop(&mut self) {
        // Read-only test files must be writable again before removal.
        if let Ok(meta) = fs::metadata(self.file()) {
            if meta.is_file() {
                let mut permissions = meta.permissions();
                permissions.set_readonly(false);
                let _ = fs::set_permissions(self.file(), permissions);
            }
        }
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap()
}

// ---------------------------------------------------------------- parse / render / record

#[test]
fn file_name_is_the_documented_one() {
    assert_eq!(FILE_NAME, "webview-relaunches");
}

#[test]
fn parse_reads_ascending_entries() {
    assert_eq!(parse("100\n200\n300\n", 1_000), vec![100, 200, 300]);
}

#[test]
fn parse_sorts_and_tolerates_crlf_and_whitespace() {
    assert_eq!(parse(" 300 \r\n100\r\n\r\n200", 1_000), vec![100, 200, 300]);
}

#[test]
fn parse_ignores_garbage_blank_zero_negative_and_overflow() {
    let text = "abc\n\n0\n-5\n12x\n1.5\n99999999999999999999999\n 7 \n0x10\n";
    assert_eq!(parse(text, 1_000), vec![7]);
}

#[test]
fn parse_ignores_future_timestamps() {
    assert_eq!(parse("100\n1001\n999999\n1000\n", 1_000), vec![100, 1_000]);
}

#[test]
fn parse_keeps_the_newest_sixteen() {
    let text: String = (1..=40u64).map(|n| format!("{n}\n")).collect();
    let parsed = parse(&text, 1_000);
    assert_eq!(parsed.len(), MAX_ENTRIES);
    assert_eq!(parsed.first(), Some(&25));
    assert_eq!(parsed.last(), Some(&40));
}

#[test]
fn parse_is_total_for_empty_and_binary_looking_input() {
    assert!(parse("", NOW).is_empty());
    assert!(parse("\0\0\u{feff}\n\u{1f980}\n", NOW).is_empty());
    let huge = "9".repeat(1_000_000);
    assert!(parse(&huge, NOW).is_empty());
}

#[test]
fn render_parse_roundtrip() {
    let history = vec![5, 17, 40_000, NOW - 1];
    assert_eq!(parse(&render(&history), NOW), history);
    assert!(render(&history).ends_with('\n'));
    assert_eq!(render(&[]), "");
}

#[test]
fn record_appends_now_ascending_and_caps() {
    assert_eq!(record(&[], 50), vec![50]);
    assert_eq!(record(&[10, 20], 50), vec![10, 20, 50]);
    let full: Vec<u64> = (1..=MAX_ENTRIES as u64).collect();
    let next = record(&full, 1_000);
    assert_eq!(next.len(), MAX_ENTRIES);
    assert_eq!(next.first(), Some(&2));
    assert_eq!(next.last(), Some(&1_000));
}

// ---------------------------------------------------------------- may_relaunch

#[test]
fn empty_history_and_one_recent_relaunch_are_allowed() {
    assert!(may_relaunch(&[], NOW));
    assert!(may_relaunch(&[NOW - 1_000], NOW));
}

#[test]
fn two_relaunches_inside_ten_minutes_block_the_third() {
    assert!(!may_relaunch(&[NOW - 1_000, NOW - 2_000], NOW));
    assert!(!may_relaunch(&[NOW - 599_999, NOW - 599_998], NOW));
}

#[test]
fn ten_minute_edge_exactly_ten_minutes_is_expired_one_ms_younger_counts() {
    // Exactly ten minutes old is expired; one millisecond younger still counts.
    assert!(may_relaunch(&[NOW - WINDOW_MS, NOW - 1_000], NOW));
    assert!(!may_relaunch(&[NOW - WINDOW_MS + 1, NOW - 1_000], NOW));
    assert!(may_relaunch(&[NOW - WINDOW_MS, NOW - WINDOW_MS - 5], NOW));
}

#[test]
fn old_entries_never_block() {
    let old: Vec<u64> = (0..16).map(|i| NOW - WINDOW_MS - 1_000 - i).collect();
    assert!(may_relaunch(&old, NOW));
}

#[test]
fn future_entries_in_a_raw_slice_are_ignored_not_counted_and_do_not_underflow() {
    // `parse` already drops them; the predicate must also be total on a hand-built slice.
    assert!(may_relaunch(&[NOW + 1, NOW + 2, NOW + 3], NOW));
    assert!(may_relaunch(&[u64::MAX, u64::MAX], 0));
}

#[test]
fn clock_going_backwards_past_the_history_does_not_resurrect_a_blocked_loop() {
    // Parse drops "future" entries, so a clock set back cannot reduce the count of entries still in the past;
    // entries before the new `now` that are inside the window still block.
    let history = parse(&render(&[NOW - 500, NOW - 400]), NOW - 100);
    assert_eq!(history, vec![NOW - 500, NOW - 400]);
    assert!(!may_relaunch(&history, NOW - 100));
}

// ---------------------------------------------------------------- permit_and_record (I/O)

#[test]
fn missing_file_is_empty_history_and_gets_recorded_before_returning() {
    let dir = Dir::new("missing");
    assert!(permit_and_record(&dir.file(), NOW));
    assert_eq!(parse(&read(&dir.file()), NOW), vec![NOW]);
}

#[test]
fn missing_parent_directory_is_created() {
    let dir = Dir::new("parent");
    let nested = dir.0.join("state").join("JasonShell").join(FILE_NAME);
    assert!(permit_and_record(&nested, NOW));
    assert_eq!(parse(&read(&nested), NOW), vec![NOW]);
}

#[test]
fn third_relaunch_in_ten_minutes_is_refused_and_leaves_the_file_untouched() {
    let dir = Dir::new("third");
    assert!(permit_and_record(&dir.file(), NOW));
    assert!(permit_and_record(&dir.file(), NOW + 1_000));
    let before = read(&dir.file());
    assert!(!permit_and_record(&dir.file(), NOW + 2_000));
    assert_eq!(
        read(&dir.file()),
        before,
        "a refused relaunch must not extend the history"
    );
}

#[test]
fn relaunch_is_allowed_again_once_the_oldest_ages_out() {
    let dir = Dir::new("ageout");
    assert!(permit_and_record(&dir.file(), NOW));
    assert!(permit_and_record(&dir.file(), NOW + 1_000));
    assert!(!permit_and_record(&dir.file(), NOW + WINDOW_MS - 1));
    assert!(permit_and_record(&dir.file(), NOW + WINDOW_MS));
}

#[test]
fn garbage_file_counts_as_empty_history() {
    let dir = Dir::new("garbage");
    fs::write(dir.file(), "not numbers\n\n???\n").unwrap();
    assert!(permit_and_record(&dir.file(), NOW));
    assert_eq!(parse(&read(&dir.file()), NOW), vec![NOW]);
}

#[test]
fn non_utf8_file_does_not_panic_and_is_treated_as_garbage_lines() {
    let dir = Dir::new("binary");
    fs::write(dir.file(), [0xff, 0xfe, b'\n', 0x00, 0x80]).unwrap();
    // Bytes that are not UTF-8: either lenient lossy parse (true) or unreadable (false), but never a panic, and
    // never a relaunch without a durable record.
    let allowed = permit_and_record(&dir.file(), NOW);
    if allowed {
        assert!(parse(&read(&dir.file()), NOW).contains(&NOW));
    }
}

#[test]
fn unreadable_history_means_no_relaunch() {
    let dir = Dir::new("unreadable");
    // A directory where the file should be: exists, but cannot be read as a file.
    fs::create_dir_all(dir.file()).unwrap();
    assert!(!permit_and_record(&dir.file(), NOW));
}

#[test]
fn unwritable_history_means_no_relaunch() {
    let dir = Dir::new("readonly");
    fs::write(dir.file(), render(&[NOW - WINDOW_MS - 10])).unwrap();
    let mut permissions = fs::metadata(dir.file()).unwrap().permissions();
    permissions.set_readonly(true);
    fs::set_permissions(dir.file(), permissions).unwrap();
    let before = read(&dir.file());
    // Not blocked by the history itself, but the record cannot be made durable: fail safe.
    assert!(!permit_and_record(&dir.file(), NOW));
    assert_eq!(
        read(&dir.file()),
        before,
        "a failed replace keeps the old content"
    );
    assert!(!dir.tmp().exists(), "a failed replace leaves no temp file");
}

#[test]
fn parent_that_is_a_file_means_no_relaunch() {
    let dir = Dir::new("parentfile");
    let blocker = dir.0.join("blocker");
    fs::write(&blocker, "x").unwrap();
    assert!(!permit_and_record(&blocker.join(FILE_NAME), NOW));
}

// ---------------------------------------------------------------- atomic replace

#[test]
fn success_leaves_no_temp_file_and_a_complete_file() {
    let dir = Dir::new("atomic-ok");
    assert!(permit_and_record(&dir.file(), NOW));
    assert!(!dir.tmp().exists());
    assert!(permit_and_record(&dir.file(), NOW + 1));
    assert!(!dir.tmp().exists());
    assert_eq!(parse(&read(&dir.file()), NOW + 1), vec![NOW, NOW + 1]);
    let names: Vec<_> = fs::read_dir(&dir.0)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        names,
        vec![FILE_NAME.to_string()],
        "only the history file exists"
    );
}

#[test]
fn refused_relaunch_creates_no_temp_file() {
    let dir = Dir::new("atomic-refused");
    assert!(permit_and_record(&dir.file(), NOW));
    assert!(permit_and_record(&dir.file(), NOW + 1));
    assert!(!permit_and_record(&dir.file(), NOW + 2));
    assert!(!dir.tmp().exists());
}

#[test]
fn a_stale_temp_file_is_overwritten_and_gone_afterwards() {
    let dir = Dir::new("atomic-stale");
    fs::write(
        dir.tmp(),
        "leftover from a crash
999999999999999999
",
    )
    .unwrap();
    assert!(permit_and_record(&dir.file(), NOW));
    assert!(!dir.tmp().exists());
    assert_eq!(
        parse(&read(&dir.file()), NOW),
        vec![NOW],
        "stale temp content never leaks in"
    );
}

#[test]
fn an_unusable_temp_path_fails_safe_and_keeps_the_old_content() {
    let dir = Dir::new("atomic-tmpdir");
    fs::write(dir.file(), render(&[NOW - WINDOW_MS - 10])).unwrap();
    let before = read(&dir.file());
    // A directory squats where the temp file would go: it cannot be created, so nothing may be recorded.
    fs::create_dir_all(dir.tmp()).unwrap();
    assert!(!permit_and_record(&dir.file(), NOW));
    assert_eq!(read(&dir.file()), before);
    assert!(dir.tmp().is_dir(), "an unrelated directory is not touched");
}
