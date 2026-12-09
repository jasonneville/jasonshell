//! PRD-32 / BB-09 notification center: the pure, Win32-free model layer.
//! RED until `src-tauri/src/notification_center/model.rs` exists.
//!
//! # Seam the production code must provide
//!
//! `src-tauri/src/notification_center/model.rs` is `std` + `serde` only (no `crate::`, no `windows`, no `tauri`), so
//! this test includes it by path. `notification_center.rs` declares `mod model;`, owns the poller glue and feeds raw
//! values to these items. Required API (all `pub`):
//!
//! * consts `MAX_ENTRIES: usize = 100`, `MAX_TITLE_CHARS: usize = 200`, `MAX_BODY_CHARS: usize = 500`,
//!   `MAX_APP_NAME_CHARS: usize = 100`.
//! * `sanitize_text(&str, max_chars: usize) -> String`: strips control characters, trims, then keeps at most
//!   `max_chars` Unicode scalar values (never splits a char; result is trimmed again).
//! * `enum NotificationSource { Windows, Jasonshell }` (`Debug + Clone + Copy + PartialEq + Eq + Serialize`), wire
//!   names `"windows"` / `"jasonshell"`.
//! * `struct NotificationEntry { id: String, source: NotificationSource, app_name: String, title: String,
//!   body: String, arrived_at_ms: u64 }` (`Debug + Clone + PartialEq + Serialize`, camelCase wire names) and
//!   `NotificationEntry::sanitized(id, source, app_name, title, body, arrived_at_ms) -> NotificationEntry` taking
//!   `&str` text and applying the caps above (the id is kept verbatim).
//! * Entry icons: `NotificationEntry` also has `pub icon_url: String` (wire name `iconUrl`, ALWAYS serialized; `""`
//!   means "no icon"). `sanitized(...)` keeps its six arguments and yields `icon_url == ""`; the builder
//!   `NotificationEntry::with_icon_url(self, &str) -> Self` sets it: control characters stripped, trimmed, and a value
//!   longer than `pub const MAX_ICON_URL_CHARS: usize = 128` chars never exceeds that cap (the implementation may drop
//!   it to `""` or cut it). The icon store URL is `http://icon.localhost/<32 hex>` (54 chars), far under the cap.
//! * `windows_entry_id(app_id: &str, toast_id: u32) -> String` = `win:<appId>:<toastId>`;
//!   `jasonshell_entry_id(seq: u64) -> String` = `js:<seq>`.
//! * `struct NotificationStore` (`Default + Debug`): `new()`, `push(NotificationEntry) -> bool` (true when inserted,
//!   false when the id already exists: the existing entry is kept untouched and keeps its place), `entries() ->
//!   &[NotificationEntry]` (newest first), `len()`, `is_empty()`, `get(&str) -> Option<&NotificationEntry>`,
//!   `remove(&str) -> bool`, `clear()`, `reconcile(&HashSet<String>) -> Vec<String>` (removes the WINDOWS entries whose
//!   id is not in the set and returns the removed ids; JasonShell entries are never removed by it),
//!   `mark_read(now_ms: u64)`, `unread_count() -> u32` (entries with `arrived_at_ms` strictly greater than the last
//!   `mark_read` time; everything is unread before the first mark), and
//!   `snapshot(AccessState, do_not_disturb: bool, FocusAssist) -> NotificationCenterSnapshot`.
//! * `enum AccessState { Granted, Denied, Unavailable, Unknown }` (lowercase wire names);
//!   `enum FocusAssist { Off, QuietHours, Busy, Presentation, Fullscreen, Unknown }` (camelCase wire names);
//!   `struct NotificationCenterSnapshot { access, entries, unread_count: u32, do_not_disturb: bool, focus_assist }`
//!   (`Debug + Clone + PartialEq + Serialize`, camelCase).
//! * `focus_assist_from_quns(i32) -> FocusAssist` and `should_suppress_banner(dnd: bool, follow_focus_assist: bool,
//!   quns: i32) -> bool`. `quns` is the `QUERY_USER_NOTIFICATION_STATE` value: 2 BUSY, 3 RUNNING_D3D_FULL_SCREEN,
//!   4 PRESENTATION_MODE, 5 ACCEPTS_NOTIFICATIONS, 6 QUIET_TIME.
#[path = "../src/notification_center/model.rs"]
mod model;

use model::*;
use serde_json::json;
use std::collections::HashSet;

fn entry(id: &str, source: NotificationSource, at: u64) -> NotificationEntry {
    NotificationEntry::sanitized(id, source, "App", "Title", "Body", at)
}
fn win(id: &str, at: u64) -> NotificationEntry {
    entry(id, NotificationSource::Windows, at)
}
fn js(id: &str, at: u64) -> NotificationEntry {
    entry(id, NotificationSource::Jasonshell, at)
}
fn ids(store: &NotificationStore) -> Vec<String> {
    store.entries().iter().map(|e| e.id.clone()).collect()
}
fn set(values: &[&str]) -> HashSet<String> {
    values.iter().map(|v| v.to_string()).collect()
}

// ------------------------------------------------------------------ constants and ids

#[test]
fn caps_are_the_decided_values() {
    assert_eq!(MAX_ENTRIES, 100);
    assert_eq!(MAX_TITLE_CHARS, 200);
    assert_eq!(MAX_BODY_CHARS, 500);
    assert_eq!(MAX_APP_NAME_CHARS, 100);
}

#[test]
fn entry_ids_are_opaque_prefixed_strings() {
    assert_eq!(
        windows_entry_id("Microsoft.Teams", 42),
        "win:Microsoft.Teams:42"
    );
    assert_eq!(windows_entry_id("App!Id", 0), "win:App!Id:0");
    assert_eq!(jasonshell_entry_id(7), "js:7");
    assert_ne!(windows_entry_id("a", 1), windows_entry_id("a", 2));
    assert_ne!(windows_entry_id("a", 1), windows_entry_id("b", 1));
}

// ------------------------------------------------------------------ sanitize

#[test]
fn sanitize_trims_and_keeps_plain_text() {
    assert_eq!(sanitize_text("  hello world \t ", 50), "hello world");
    assert_eq!(sanitize_text("", 10), "");
    assert_eq!(sanitize_text("   ", 10), "");
}

#[test]
fn sanitize_strips_control_characters() {
    let dirty = "a\u{0}b\u{7}c\u{1b}[31md\u{7f}e\u{85}f";
    let clean = sanitize_text(dirty, 100);
    assert!(
        clean.chars().all(|c| !c.is_control()),
        "no control char survives: {clean:?}"
    );
    assert!(
        clean.starts_with("abc"),
        "printable text is kept: {clean:?}"
    );
    assert!(clean.contains('d') && clean.contains('e') && clean.contains('f'));
    for newline in ["line1\nline2", "line1\r\nline2", "line1\u{2028}line2"] {
        let out = sanitize_text(newline, 100);
        assert!(out.chars().all(|c| !c.is_control()), "{out:?}");
        assert!(
            out.starts_with("line1") && out.ends_with("line2"),
            "{out:?}"
        );
    }
}

#[test]
fn sanitize_caps_at_the_char_limit_exactly() {
    let long = "x".repeat(MAX_TITLE_CHARS + 50);
    assert_eq!(
        sanitize_text(&long, MAX_TITLE_CHARS).chars().count(),
        MAX_TITLE_CHARS
    );
    let exact = "y".repeat(MAX_BODY_CHARS);
    assert_eq!(
        sanitize_text(&exact, MAX_BODY_CHARS),
        exact,
        "at the cap is untouched"
    );
    assert_eq!(sanitize_text("abc", 0), "");
}

#[test]
fn sanitize_never_splits_multibyte_characters() {
    // 'é' is 2 bytes, the crab is 4: a byte-based cut would panic or yield invalid text.
    let accents = "é".repeat(300);
    let out = sanitize_text(&accents, MAX_TITLE_CHARS);
    assert_eq!(out.chars().count(), MAX_TITLE_CHARS);
    let crabs = "🦀".repeat(600);
    let out = sanitize_text(&crabs, MAX_BODY_CHARS);
    assert_eq!(out.chars().count(), MAX_BODY_CHARS);
}

#[test]
fn sanitize_result_is_trimmed_after_truncation() {
    let text = format!("{}   tail", "a".repeat(10));
    assert_eq!(
        sanitize_text(&text, 12),
        "aaaaaaaaaa",
        "the cut ended inside the spaces"
    );
}

#[test]
fn sanitized_entry_applies_every_cap_and_keeps_the_id_verbatim() {
    let e = NotificationEntry::sanitized(
        "win:App:1",
        NotificationSource::Windows,
        &"n".repeat(300),
        &format!("\u{0}{}", "t".repeat(300)),
        &"b".repeat(900),
        5,
    );
    assert_eq!(e.id, "win:App:1");
    assert_eq!(e.app_name.chars().count(), MAX_APP_NAME_CHARS);
    assert_eq!(e.title.chars().count(), MAX_TITLE_CHARS);
    assert_eq!(e.body.chars().count(), MAX_BODY_CHARS);
    assert_eq!(e.arrived_at_ms, 5);
    assert!(e.title.chars().all(|c| !c.is_control()));
}

// ------------------------------------------------------------------ wire shape

#[test]
fn entry_serializes_with_camel_case_keys_and_lowercase_source() {
    let e = NotificationEntry::sanitized(
        "win:A:1",
        NotificationSource::Windows,
        "Teams",
        "Hi",
        "There",
        1234,
    );
    assert_eq!(
        serde_json::to_value(&e).unwrap(),
        json!({"id":"win:A:1","source":"windows","appName":"Teams","title":"Hi","body":"There","arrivedAtMs":1234,"iconUrl":""})
    );
    let j = js("js:1", 1);
    assert_eq!(serde_json::to_value(&j).unwrap()["source"], "jasonshell");
}

const ICON: &str = "http://icon.localhost/0123456789abcdef0123456789abcdef";

#[test]
fn entry_serializes_its_icon_url_as_camel_case_even_when_empty() {
    let with =
        NotificationEntry::sanitized("win:A:1", NotificationSource::Windows, "Teams", "Hi", "", 1)
            .with_icon_url(ICON);
    let value = serde_json::to_value(&with).unwrap();
    assert_eq!(value["iconUrl"], ICON);
    assert!(
        value.get("icon_url").is_none(),
        "snake_case key leaked: {value}"
    );
    let without = serde_json::to_value(js("js:1", 1)).unwrap();
    assert_eq!(
        without["iconUrl"], "",
        "an entry without an icon still carries the key"
    );
    let mut keys: Vec<_> = value.as_object().unwrap().keys().cloned().collect();
    keys.sort();
    assert_eq!(
        keys,
        [
            "appName",
            "arrivedAtMs",
            "body",
            "iconUrl",
            "id",
            "source",
            "title"
        ]
    );
}

#[test]
fn sanitized_entries_have_no_icon_until_one_is_set() {
    let e = NotificationEntry::sanitized(
        "js:1",
        NotificationSource::Jasonshell,
        "JasonShell",
        "t",
        "b",
        1,
    );
    assert_eq!(e.icon_url, "");
    let set = e.clone().with_icon_url(ICON);
    assert_eq!(set.icon_url, ICON);
    assert_eq!(
        (set.id.as_str(), set.title.as_str()),
        ("js:1", "t"),
        "the builder keeps every other field"
    );
}

#[test]
fn icon_url_is_cleaned_and_never_exceeds_its_cap() {
    assert_eq!(MAX_ICON_URL_CHARS, 128);
    let e =
        entry("win:A:1", NotificationSource::Windows, 1).with_icon_url(&format!(" \u{0}{ICON}\n "));
    assert_eq!(e.icon_url, ICON, "control characters stripped and trimmed");
    let exact = format!(
        "http://icon.localhost/{}",
        "a".repeat(MAX_ICON_URL_CHARS - 22)
    );
    assert_eq!(exact.chars().count(), MAX_ICON_URL_CHARS);
    assert_eq!(
        entry("win:A:1", NotificationSource::Windows, 1)
            .with_icon_url(&exact)
            .icon_url,
        exact
    );
    let over = format!("{exact}{}", "b".repeat(500));
    let capped = entry("win:A:1", NotificationSource::Windows, 1)
        .with_icon_url(&over)
        .icon_url;
    assert!(
        capped.chars().count() <= MAX_ICON_URL_CHARS,
        "{} chars",
        capped.chars().count()
    );
    let hostile = entry("win:A:1", NotificationSource::Windows, 1)
        .with_icon_url(&"🦀".repeat(MAX_ICON_URL_CHARS * 3))
        .icon_url;
    assert!(hostile.chars().count() <= MAX_ICON_URL_CHARS);
}

#[test]
fn the_snapshot_carries_each_entrys_icon_url_in_order() {
    let mut store = NotificationStore::new();
    store.push(win("win:A:1", 10).with_icon_url(ICON));
    store.push(js("js:1", 20));
    let value = serde_json::to_value(store.snapshot(AccessState::Granted, false, FocusAssist::Off))
        .unwrap();
    assert_eq!(value["entries"][0]["id"], "js:1");
    assert_eq!(value["entries"][0]["iconUrl"], "");
    assert_eq!(value["entries"][1]["iconUrl"], ICON);
}

#[test]
fn snapshot_serializes_exactly_the_renderer_contract() {
    let mut store = NotificationStore::new();
    store.push(win("win:A:1", 10));
    let snapshot = store.snapshot(AccessState::Granted, true, FocusAssist::QuietHours);
    let value = serde_json::to_value(&snapshot).unwrap();
    let mut keys: Vec<_> = value.as_object().unwrap().keys().cloned().collect();
    keys.sort();
    assert_eq!(
        keys,
        [
            "access",
            "doNotDisturb",
            "entries",
            "focusAssist",
            "unreadCount"
        ]
    );
    assert_eq!(value["access"], "granted");
    assert_eq!(value["doNotDisturb"], true);
    assert_eq!(value["focusAssist"], "quietHours");
    assert_eq!(value["unreadCount"], 1);
    assert_eq!(value["entries"].as_array().unwrap().len(), 1);
}

#[test]
fn access_and_focus_assist_wire_names() {
    for (access, name) in [
        (AccessState::Granted, "granted"),
        (AccessState::Denied, "denied"),
        (AccessState::Unavailable, "unavailable"),
        (AccessState::Unknown, "unknown"),
    ] {
        assert_eq!(serde_json::to_value(access).unwrap(), name);
    }
    for (focus, name) in [
        (FocusAssist::Off, "off"),
        (FocusAssist::QuietHours, "quietHours"),
        (FocusAssist::Busy, "busy"),
        (FocusAssist::Presentation, "presentation"),
        (FocusAssist::Fullscreen, "fullscreen"),
        (FocusAssist::Unknown, "unknown"),
    ] {
        assert_eq!(serde_json::to_value(focus).unwrap(), name);
    }
}

// ------------------------------------------------------------------ bounded store

#[test]
fn store_is_newest_first() {
    let mut store = NotificationStore::new();
    store.push(win("a", 1));
    store.push(win("b", 2));
    store.push(js("c", 3));
    assert_eq!(ids(&store), ["c", "b", "a"]);
    assert_eq!(store.len(), 3);
    assert!(!store.is_empty());
    assert_eq!(store.get("b").unwrap().arrived_at_ms, 2);
    assert!(store.get("zzz").is_none());
}

#[test]
fn store_keeps_at_most_max_entries_and_evicts_the_oldest_first() {
    let mut store = NotificationStore::new();
    for i in 0..(MAX_ENTRIES as u64 + 25) {
        assert!(store.push(win(&format!("id{i}"), i + 1)));
    }
    assert_eq!(store.len(), MAX_ENTRIES);
    let kept = ids(&store);
    assert_eq!(
        kept.first().unwrap(),
        &format!("id{}", MAX_ENTRIES + 24),
        "newest stays at the front"
    );
    assert_eq!(
        kept.last().unwrap(),
        "id25",
        "ids 0..25 (the oldest) were evicted in arrival order"
    );
    assert!(store.get("id24").is_none());
    assert!(store.get("id25").is_some());
}

#[test]
fn store_exactly_at_the_cap_evicts_nothing() {
    let mut store = NotificationStore::new();
    for i in 0..MAX_ENTRIES as u64 {
        store.push(win(&format!("id{i}"), i + 1));
    }
    assert_eq!(store.len(), MAX_ENTRIES);
    assert!(store.get("id0").is_some());
}

#[test]
fn pushing_an_existing_id_is_a_no_op_that_keeps_position_and_content() {
    let mut store = NotificationStore::new();
    assert!(store.push(win("a", 1)));
    assert!(store.push(win("b", 2)));
    let mut again = win("a", 99);
    again.title = "changed".into();
    assert!(
        !store.push(again),
        "duplicate id is reported as not inserted"
    );
    assert_eq!(
        ids(&store),
        ["b", "a"],
        "the duplicate does not jump to the front"
    );
    assert_eq!(store.get("a").unwrap().title, "Title");
    assert_eq!(store.get("a").unwrap().arrived_at_ms, 1);
    assert_eq!(store.len(), 2);
}

#[test]
fn the_same_toast_id_under_two_apps_are_two_entries() {
    let mut store = NotificationStore::new();
    assert!(store.push(win(&windows_entry_id("A", 1), 1)));
    assert!(store.push(win(&windows_entry_id("B", 1), 2)));
    assert_eq!(store.len(), 2);
}

#[test]
fn remove_and_clear() {
    let mut store = NotificationStore::new();
    store.push(win("a", 1));
    store.push(js("b", 2));
    assert!(store.remove("a"));
    assert!(!store.remove("a"), "second remove reports not found");
    assert!(!store.remove("never"));
    assert_eq!(ids(&store), ["b"]);
    store.clear();
    assert!(store.is_empty());
    assert_eq!(store.unread_count(), 0);
}

// ------------------------------------------------------------------ reconcile (toast removals)

#[test]
fn reconcile_removes_windows_entries_that_are_no_longer_listed() {
    let mut store = NotificationStore::new();
    store.push(win("w1", 1));
    store.push(win("w2", 2));
    store.push(win("w3", 3));
    let mut removed = store.reconcile(&set(&["w1", "w3"]));
    removed.sort();
    assert_eq!(removed, ["w2"]);
    assert_eq!(ids(&store), ["w3", "w1"]);
}

#[test]
fn reconcile_never_removes_jasonshell_entries() {
    let mut store = NotificationStore::new();
    store.push(js("js:1", 1));
    store.push(win("w1", 2));
    let removed = store.reconcile(&set(&[]));
    assert_eq!(removed, ["w1"]);
    assert_eq!(
        ids(&store),
        ["js:1"],
        "an empty Windows list cannot wipe JasonShell notifications"
    );
}

#[test]
fn reconcile_with_everything_present_changes_nothing_and_ignores_unknown_ids() {
    let mut store = NotificationStore::new();
    store.push(win("w1", 1));
    store.push(win("w2", 2));
    let removed = store.reconcile(&set(&["w1", "w2", "ghost"]));
    assert!(removed.is_empty());
    assert_eq!(ids(&store), ["w2", "w1"]);
    assert!(store.get("ghost").is_none(), "reconcile never adds entries");
}

#[test]
fn reconcile_on_an_empty_store_is_safe() {
    let mut store = NotificationStore::new();
    assert!(store.reconcile(&set(&["x"])).is_empty());
}

// ------------------------------------------------------------------ unread

#[test]
fn everything_is_unread_before_the_first_mark() {
    let mut store = NotificationStore::new();
    assert_eq!(store.unread_count(), 0);
    store.push(win("a", 10));
    store.push(js("b", 20));
    assert_eq!(store.unread_count(), 2);
}

#[test]
fn mark_read_counts_only_strictly_newer_entries_as_unread() {
    let mut store = NotificationStore::new();
    store.push(win("a", 10));
    store.push(win("b", 20));
    store.push(win("c", 30));
    store.mark_read(25);
    assert_eq!(store.unread_count(), 1, "only c arrived after 25");
    store.push(win("d", 26));
    assert_eq!(store.unread_count(), 2);
    store.push(win("e", 25));
    assert_eq!(
        store.unread_count(),
        2,
        "arriving at the mark time itself counts as read"
    );
    store.mark_read(1_000);
    assert_eq!(store.unread_count(), 0);
}

#[test]
fn removing_an_unread_entry_lowers_the_count() {
    let mut store = NotificationStore::new();
    store.push(win("a", 10));
    store.push(win("b", 20));
    store.remove("a");
    assert_eq!(store.unread_count(), 1);
}

#[test]
fn snapshot_carries_the_unread_count_and_newest_first_entries() {
    let mut store = NotificationStore::new();
    store.push(win("a", 10));
    store.push(win("b", 20));
    store.mark_read(15);
    let snapshot = store.snapshot(AccessState::Denied, false, FocusAssist::Off);
    assert_eq!(snapshot.unread_count, 1);
    assert_eq!(snapshot.access, AccessState::Denied);
    assert!(!snapshot.do_not_disturb);
    assert_eq!(snapshot.focus_assist, FocusAssist::Off);
    assert_eq!(
        snapshot
            .entries
            .iter()
            .map(|e| e.id.as_str())
            .collect::<Vec<_>>(),
        ["b", "a"]
    );
}

// ------------------------------------------------------------------ Focus Assist / banner suppression

#[test]
fn focus_assist_from_quns_truth_table() {
    assert_eq!(
        focus_assist_from_quns(5),
        FocusAssist::Off,
        "ACCEPTS_NOTIFICATIONS"
    );
    assert_eq!(focus_assist_from_quns(6), FocusAssist::QuietHours);
    assert_eq!(focus_assist_from_quns(2), FocusAssist::Busy);
    assert_eq!(focus_assist_from_quns(4), FocusAssist::Presentation);
    assert_eq!(focus_assist_from_quns(3), FocusAssist::Fullscreen);
    for unknown in [0, -1, 99, i32::MAX, i32::MIN] {
        assert_eq!(
            focus_assist_from_quns(unknown),
            FocusAssist::Unknown,
            "{unknown}"
        );
    }
}

#[test]
fn should_suppress_banner_truth_table() {
    let quiet_states = [2, 3, 4, 6];
    let open_states = [5, 0, -1, 99];
    for dnd in [false, true] {
        for follow in [false, true] {
            for quns in quiet_states.iter().chain(open_states.iter()) {
                let expected = dnd || (follow && quiet_states.contains(quns));
                assert_eq!(
                    should_suppress_banner(dnd, follow, *quns),
                    expected,
                    "dnd={dnd} follow={follow} quns={quns}"
                );
            }
        }
    }
}

#[test]
fn do_not_disturb_suppresses_even_when_windows_accepts_notifications() {
    assert!(should_suppress_banner(true, false, 5));
    assert!(should_suppress_banner(true, true, 5));
}

#[test]
fn ignoring_focus_assist_lets_banners_through_during_quiet_hours() {
    assert!(!should_suppress_banner(false, false, 6));
    assert!(!should_suppress_banner(false, false, 3));
}

#[test]
fn following_focus_assist_suppresses_busy_presentation_fullscreen_and_quiet_time() {
    for quns in [2, 3, 4, 6] {
        assert!(should_suppress_banner(false, true, quns), "{quns}");
    }
    assert!(!should_suppress_banner(false, true, 5));
    assert!(
        !should_suppress_banner(false, true, 1),
        "unrecognised or not-present states never suppress on their own"
    );
}

// ------------------------------------------------------------------ review round: ordering, eviction churn, clear, frame budget

/// One poller tick over the Windows ids present: returns true when the store changed (what republishes the feed).
fn poll(store: &mut NotificationStore, present: &[(String, u64)]) -> bool {
    let ids: HashSet<String> = present.iter().map(|(id, _)| id.clone()).collect();
    let mut changed = false;
    for (id, at) in present {
        if !store.knows(id) {
            changed |= store.push(win(id, *at));
        }
    }
    changed |= !store.reconcile(&ids).is_empty();
    changed
}

#[test]
fn entries_are_ordered_newest_first_by_arrival_time_not_by_push_order() {
    let mut store = NotificationStore::new();
    store.push(win("mid", 20));
    store.push(win("old", 10));
    store.push(win("new", 30));
    store.push(js("tie", 20));
    assert_eq!(ids(&store), ["new", "tie", "mid", "old"]);
}

#[test]
fn overflow_evicts_the_oldest_by_time_even_when_it_was_pushed_last() {
    let mut store = NotificationStore::new();
    for i in 0..MAX_ENTRIES as u64 {
        store.push(win(&format!("id{i}"), 1_000 + i));
    }
    assert!(
        !store.push(win("ancient", 1)),
        "older than a full list: evicted at once, nothing changed"
    );
    assert!(store.get("ancient").is_none());
    assert!(store.push(win("fresh", 5_000)));
    assert!(store.get("id0").is_none(), "the oldest listed entry went");
    assert_eq!(store.len(), MAX_ENTRIES);
}

#[test]
fn overflow_prefers_evicting_jasonshell_entries_before_windows_ones() {
    let mut store = NotificationStore::new();
    store.push(js("js:1", 500));
    for i in 0..MAX_ENTRIES as u64 {
        store.push(win(&format!("w{i}"), 1_000 + i));
    }
    assert!(store.get("js:1").is_none());
    assert!(
        store.get("w0").is_some(),
        "no Windows entry was evicted while a JasonShell one existed"
    );
}

#[test]
fn a_new_jasonshell_completion_survives_overflow_and_the_oldest_windows_toast_goes() {
    let mut store = NotificationStore::new();
    for i in 0..MAX_ENTRIES as u64 {
        store.push(win(&format!("w{i}"), 1_000 + i));
    }
    assert!(
        store.push(js("js:1", 5_000)),
        "the just-inserted completion is kept"
    );
    assert!(store.get("js:1").is_some());
    assert!(
        store.get("w0").is_none(),
        "the oldest Windows toast was evicted"
    );
    assert!(
        store.knows("w0"),
        "and remembered so the poller does not relist it"
    );
    assert!(!store.push(win("w0", 6_000)));
    assert_eq!(store.len(), MAX_ENTRIES);
}

#[test]
fn a_full_list_with_a_jasonshell_entry_evicts_it_before_even_an_older_windows_toast() {
    let mut store = NotificationStore::new();
    store.push(js("js:old", 500));
    for i in 0..(MAX_ENTRIES as u64 - 1) {
        store.push(win(&format!("w{i}"), 1_000 + i));
    }
    assert_eq!(store.len(), MAX_ENTRIES);
    assert!(
        store.push(win("ancient", 1)),
        "the ancient toast is not the eviction target while a JasonShell entry exists"
    );
    assert!(store.get("js:old").is_none());
    assert!(store.get("ancient").is_some());
    // With no other JasonShell entry the oldest overall goes: here the ancient toast itself.
    assert!(!store.push(win("ancient2", 0)));
    assert!(store.knows("ancient2") && store.get("ancient2").is_none());
}

#[test]
fn a_still_present_toast_evicted_by_overflow_is_not_relisted_by_the_next_poll() {
    let mut store = NotificationStore::new();
    let present: Vec<(String, u64)> = (0..MAX_ENTRIES as u64 + 1)
        .map(|i| (format!("w{i}"), 100 + i))
        .collect();
    assert!(poll(&mut store, &present), "first poll lists them");
    assert_eq!(store.len(), MAX_ENTRIES);
    assert!(store.get("w0").is_none());
    assert!(
        !poll(&mut store, &present),
        "same toasts, nothing changed: no republish churn"
    );
    assert!(!poll(&mut store, &present));
    assert_eq!(store.len(), MAX_ENTRIES);
}

#[test]
fn far_more_present_toasts_than_the_cap_settle_after_one_poll() {
    let mut store = NotificationStore::new();
    let present: Vec<(String, u64)> = (0..350u64).map(|i| (format!("w{i}"), 100 + i)).collect();
    assert!(poll(&mut store, &present));
    assert_eq!(store.len(), MAX_ENTRIES);
    for _ in 0..3 {
        assert!(!poll(&mut store, &present));
    }
}

#[test]
fn a_remembered_id_is_forgotten_once_windows_drops_the_toast() {
    let mut store = NotificationStore::new();
    store.push(win("w1", 1));
    assert!(store.remove("w1"));
    assert!(
        store.knows("w1") && !store.push(win("w1", 2)),
        "dismissed but still present: not relisted"
    );
    store.reconcile(&set(&[]));
    assert!(!store.knows("w1"));
    assert!(
        store.push(win("w1", 3)),
        "a new toast that reuses the id is listed"
    );
}

#[test]
fn clear_remembers_windows_ids_so_a_toast_that_survives_is_not_relisted() {
    let mut store = NotificationStore::new();
    store.push(win("w1", 1));
    store.push(js("js:1", 2));
    store.clear();
    assert!(store.is_empty());
    assert!(!store.push(win("w1", 5)));
    assert!(
        store.push(js("js:1", 6)),
        "JasonShell ids are never remembered"
    );
    assert!(store.reconcile(&set(&["w1"])).is_empty());
    assert!(store.knows("w1"));
}

#[test]
fn remove_many_remembers_windows_ids_and_leaves_unnamed_entries() {
    let mut store = NotificationStore::new();
    store.push(win("w1", 1));
    store.push(js("js:1", 2));
    store.push(win("w2", 3));
    store.remove_many(&set(&["w1", "js:1", "ghost"]));
    assert_eq!(
        ids(&store),
        ["w2"],
        "an entry that arrived after the snapshot survives"
    );
    assert!(
        store.knows("w1") && !store.push(win("w1", 9)),
        "a removed Windows id is remembered"
    );
    assert!(
        !store.knows("js:1") && !store.knows("ghost"),
        "JasonShell and unknown ids are not remembered"
    );
    assert!(store.push(js("js:1", 10)));
}

#[test]
fn long_app_ids_are_bounded_inside_entry_ids_and_stay_distinct() {
    let a = "A".repeat(5_000);
    let b = format!("{}B", "A".repeat(4_999));
    let id_a = windows_entry_id(&a, 7);
    assert!(
        id_a.chars().count() <= MAX_APP_ID_CHARS + 32,
        "{}",
        id_a.chars().count()
    );
    assert_ne!(id_a, windows_entry_id(&b, 7));
    assert_eq!(id_a, windows_entry_id(&a, 7), "stable within a run");
    assert_ne!(id_a, windows_entry_id(&a, 8));
}

#[test]
fn a_full_list_of_maximum_size_four_byte_entries_fits_the_512_kib_frame() {
    let crab = "🦀";
    let mut store = NotificationStore::new();
    for i in 0..MAX_ENTRIES as u64 {
        let id = windows_entry_id(&crab.repeat(2_000), i as u32);
        store.push(NotificationEntry::sanitized(
            &id,
            NotificationSource::Windows,
            &crab.repeat(MAX_APP_NAME_CHARS * 2),
            &crab.repeat(MAX_TITLE_CHARS * 2),
            &crab.repeat(MAX_BODY_CHARS * 2),
            i,
        ));
    }
    assert_eq!(store.len(), MAX_ENTRIES);
    let frame =
        serde_json::to_vec(&store.snapshot(AccessState::Granted, true, FocusAssist::Off)).unwrap();
    assert!(frame.len() < 512 * 1024, "{} bytes", frame.len());
}

#[test]
fn a_full_list_with_maximum_length_icon_urls_still_fits_the_512_kib_frame() {
    let crab = "🦀";
    let mut store = NotificationStore::new();
    for i in 0..MAX_ENTRIES as u64 {
        let id = windows_entry_id(&crab.repeat(2_000), i as u32);
        store.push(
            NotificationEntry::sanitized(
                &id,
                NotificationSource::Windows,
                &crab.repeat(MAX_APP_NAME_CHARS * 2),
                &crab.repeat(MAX_TITLE_CHARS * 2),
                &crab.repeat(MAX_BODY_CHARS * 2),
                i,
            )
            .with_icon_url(&crab.repeat(MAX_ICON_URL_CHARS * 2)),
        );
    }
    assert_eq!(store.len(), MAX_ENTRIES);
    let frame =
        serde_json::to_vec(&store.snapshot(AccessState::Granted, true, FocusAssist::Off)).unwrap();
    assert!(frame.len() < 512 * 1024, "{} bytes", frame.len());
    // A real max-length ASCII icon url on every entry fits too.
    let mut ascii = NotificationStore::new();
    for i in 0..MAX_ENTRIES as u64 {
        ascii.push(
            win(&windows_entry_id("App", i as u32), i).with_icon_url(&format!(
                "http://icon.localhost/{}",
                "a".repeat(MAX_ICON_URL_CHARS - 22)
            )),
        );
    }
    let frame =
        serde_json::to_vec(&ascii.snapshot(AccessState::Granted, false, FocusAssist::Off)).unwrap();
    assert!(frame.len() < 512 * 1024, "{} bytes", frame.len());
}

// ------------------------------------------------------------------ activation targets (click to open the source)
//
// RED until `model.rs` also provides (std + serde only, all `pub`):
//
// * `#[derive(Debug, Clone, PartialEq, Eq)] enum ActivationTarget { WindowsApp { app_id: String },
//   QuickCommandRun { key: String } }`. It is NOT `Serialize`: it lives beside the entry inside `NotificationStore` and
//   never reaches the feed frame.
// * `NotificationStore::push_with_target(&mut self, entry: NotificationEntry, target: ActivationTarget) -> bool`
//   (same insert / dedupe / eviction rules and return value as `push`; the target is stored only when the entry is
//   inserted and survives).
// * `NotificationStore::activation_target(&self, id: &str) -> Option<&ActivationTarget>`.
// * `enum ActivationPlan { NotFound, NoTarget, WindowsApp { app_id: String }, QuickCommandRun { key: String } }`
//   (`Debug + Clone + PartialEq + Eq`) and `NotificationStore::activation_plan(&self, id: &str) -> ActivationPlan`:
//   `NotFound` for an id that is not listed (never seen, dismissed, cleared, reconciled, evicted), `NoTarget` for a
//   listed entry pushed without a target (the glue then only removes it), else the stored target.
//   Dropping an entry (`remove`, `remove_many`, `clear`, `reconcile`, eviction) also drops its target.

fn windows_target(app: &str) -> ActivationTarget {
    ActivationTarget::WindowsApp {
        app_id: app.to_string(),
    }
}
fn run_target(key: &str) -> ActivationTarget {
    ActivationTarget::QuickCommandRun {
        key: key.to_string(),
    }
}

#[test]
fn activation_target_is_stored_with_its_entry_and_readable_by_id() {
    let mut store = NotificationStore::new();
    assert!(store.push_with_target(
        win("win:Teams:1", 10),
        windows_target("MSTeams_8wekyb3d8bbwe!MSTeams")
    ));
    assert!(store.push_with_target(js("js:1", 20), run_target("run-key-1")));
    assert_eq!(
        store.activation_target("win:Teams:1"),
        Some(&windows_target("MSTeams_8wekyb3d8bbwe!MSTeams"))
    );
    assert_eq!(
        store.activation_target("js:1"),
        Some(&run_target("run-key-1"))
    );
    assert_eq!(store.activation_target("win:Missing:9"), None);
}

#[test]
fn activation_target_never_appears_in_the_serialized_snapshot() {
    let mut store = NotificationStore::new();
    store.push_with_target(win("win:Teams:1", 10), windows_target("SECRET.AUMID!App"));
    store.push_with_target(js("js:1", 20), run_target("SECRET-RUN-KEY"));
    let frame =
        serde_json::to_string(&store.snapshot(AccessState::Granted, false, FocusAssist::Off))
            .unwrap();
    let value: serde_json::Value = serde_json::from_str(&frame).unwrap();
    for entry in value["entries"].as_array().unwrap() {
        let keys: Vec<&str> = entry
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        let mut sorted = keys.clone();
        sorted.sort_unstable();
        assert_eq!(
            sorted,
            vec![
                "appName",
                "arrivedAtMs",
                "body",
                "iconUrl",
                "id",
                "source",
                "title"
            ],
            "entries keep exactly the pre-existing wire fields"
        );
    }
    for needle in [
        "SECRET", "appId", "app_id", "aumid", "AUMID", "target", "Target", "runKey", "key",
    ] {
        assert!(
            !frame.contains(needle),
            "{needle} leaked into the feed frame: {frame}"
        );
    }
}

#[test]
fn a_duplicate_push_with_a_target_keeps_the_first_entry_and_target() {
    let mut store = NotificationStore::new();
    assert!(store.push_with_target(win("win:Teams:1", 10), windows_target("first")));
    assert!(!store.push_with_target(win("win:Teams:1", 99), windows_target("second")));
    assert_eq!(
        store.activation_target("win:Teams:1"),
        Some(&windows_target("first"))
    );
    assert_eq!(store.len(), 1);
}

#[test]
fn a_rejected_remembered_id_does_not_store_a_target() {
    let mut store = NotificationStore::new();
    store.push_with_target(win("win:Teams:1", 10), windows_target("first"));
    assert!(store.remove("win:Teams:1"));
    assert!(!store.push_with_target(win("win:Teams:1", 11), windows_target("again")));
    assert_eq!(store.activation_target("win:Teams:1"), None);
    assert_eq!(
        store.activation_plan("win:Teams:1"),
        ActivationPlan::NotFound
    );
}

#[test]
fn remove_drops_the_target() {
    let mut store = NotificationStore::new();
    store.push_with_target(win("win:Teams:1", 10), windows_target("a"));
    store.push_with_target(js("js:1", 20), run_target("k"));
    assert!(store.remove("win:Teams:1"));
    assert!(store.remove("js:1"));
    assert_eq!(store.activation_target("win:Teams:1"), None);
    assert_eq!(store.activation_target("js:1"), None);
}

#[test]
fn remove_many_drops_only_the_named_targets() {
    let mut store = NotificationStore::new();
    store.push_with_target(win("win:Teams:1", 10), windows_target("a"));
    store.push_with_target(win("win:Teams:2", 20), windows_target("b"));
    store.remove_many(&set(&["win:Teams:1"]));
    assert_eq!(store.activation_target("win:Teams:1"), None);
    assert_eq!(
        store.activation_target("win:Teams:2"),
        Some(&windows_target("b"))
    );
}

#[test]
fn clear_drops_every_target() {
    let mut store = NotificationStore::new();
    store.push_with_target(win("win:Teams:1", 10), windows_target("a"));
    store.push_with_target(js("js:1", 20), run_target("k"));
    store.clear();
    assert_eq!(store.activation_target("win:Teams:1"), None);
    assert_eq!(store.activation_target("js:1"), None);
    assert_eq!(store.activation_plan("js:1"), ActivationPlan::NotFound);
}

#[test]
fn reconcile_drops_the_targets_of_removed_windows_entries_and_keeps_the_rest() {
    let mut store = NotificationStore::new();
    store.push_with_target(win("win:Teams:1", 10), windows_target("a"));
    store.push_with_target(win("win:Teams:2", 20), windows_target("b"));
    store.push_with_target(js("js:1", 30), run_target("k"));
    let removed = store.reconcile(&set(&["win:Teams:2"]));
    assert_eq!(removed, vec!["win:Teams:1".to_string()]);
    assert_eq!(store.activation_target("win:Teams:1"), None);
    assert_eq!(
        store.activation_target("win:Teams:2"),
        Some(&windows_target("b"))
    );
    assert_eq!(
        store.activation_target("js:1"),
        Some(&run_target("k")),
        "JasonShell targets survive reconcile"
    );
}

#[test]
fn eviction_drops_the_evicted_entrys_target_and_keeps_the_survivors() {
    let mut store = NotificationStore::new();
    for i in 0..MAX_ENTRIES as u64 {
        store.push_with_target(
            win(&format!("win:A:{i}"), 100 + i),
            windows_target(&format!("app{i}")),
        );
    }
    assert_eq!(store.len(), MAX_ENTRIES);
    assert!(store.push_with_target(win("win:A:new", 10_000), windows_target("fresh")));
    assert_eq!(store.len(), MAX_ENTRIES);
    assert_eq!(
        store.activation_target("win:A:0"),
        None,
        "the oldest entry was evicted with its target"
    );
    assert_eq!(store.activation_plan("win:A:0"), ActivationPlan::NotFound);
    assert_eq!(
        store.activation_target("win:A:1"),
        Some(&windows_target("app1"))
    );
    assert_eq!(
        store.activation_target("win:A:new"),
        Some(&windows_target("fresh"))
    );
}

#[test]
fn eviction_prefers_jasonshell_entries_and_drops_their_run_key() {
    let mut store = NotificationStore::new();
    store.push_with_target(js("js:1", 5), run_target("old-run"));
    for i in 0..(MAX_ENTRIES as u64 - 1) {
        store.push_with_target(win(&format!("win:A:{i}"), 100 + i), windows_target("app"));
    }
    assert!(store.push_with_target(win("win:A:new", 10_000), windows_target("fresh")));
    assert_eq!(store.activation_target("js:1"), None);
    assert_eq!(store.activation_plan("js:1"), ActivationPlan::NotFound);
}

#[test]
fn activation_plan_classifies_missing_targetless_windows_and_run_entries() {
    let mut store = NotificationStore::new();
    store.push(win("win:Plain:1", 10));
    store.push_with_target(win("win:Teams:1", 20), windows_target("MSTeams!App"));
    store.push_with_target(js("js:7", 30), run_target("run-7"));
    assert_eq!(store.activation_plan("nope"), ActivationPlan::NotFound);
    assert_eq!(store.activation_plan(""), ActivationPlan::NotFound);
    assert_eq!(
        store.activation_plan("win:Plain:1"),
        ActivationPlan::NoTarget
    );
    assert_eq!(
        store.activation_plan("win:Teams:1"),
        ActivationPlan::WindowsApp {
            app_id: "MSTeams!App".to_string()
        }
    );
    assert_eq!(
        store.activation_plan("js:7"),
        ActivationPlan::QuickCommandRun {
            key: "run-7".to_string()
        }
    );
}

// ------------------------------------------------------------------ in-flight ids and parked opens
//
// RED until `model.rs` also provides (std only, all `pub`):
//
// * `#[derive(Debug, Default)] struct InFlightIds` with `try_begin(&mut self, id: &str) -> bool` (false when that id
//   is already in flight) and `finish(&mut self, id: &str)` (ignores an id that is not in flight). Ids are independent.
// * `#[derive(Debug)] struct PendingOpens<T>` with `new(cap: usize)`, `park(&mut self, key: &str, value: T)` (the same
//   key replaces its value and becomes the newest; going over `cap` evicts the oldest key), `claim(&mut self, key:
//   &str) -> Option<T>` (one-shot), `len()` and `is_empty()`.

#[test]
fn in_flight_ids_refuse_a_second_begin_until_finished() {
    let mut in_flight = InFlightIds::default();
    assert!(in_flight.try_begin("js:1"));
    assert!(!in_flight.try_begin("js:1"));
    in_flight.finish("js:1");
    assert!(in_flight.try_begin("js:1"));
}

#[test]
fn in_flight_ids_are_independent_and_finish_of_an_unknown_id_is_harmless() {
    let mut in_flight = InFlightIds::default();
    assert!(in_flight.try_begin("a"));
    assert!(in_flight.try_begin("b"));
    in_flight.finish("never-started");
    assert!(!in_flight.try_begin("a"));
    in_flight.finish("a");
    assert!(!in_flight.try_begin("b"), "finishing a does not release b");
    assert!(in_flight.try_begin("a"));
}

#[test]
fn pending_opens_claim_is_one_shot() {
    let mut pending = PendingOpens::new(4);
    assert!(pending.is_empty());
    pending.park("js:1", "run-1".to_string());
    assert_eq!(pending.len(), 1);
    assert_eq!(pending.claim("js:1"), Some("run-1".to_string()));
    assert_eq!(pending.claim("js:1"), None);
    assert!(pending.is_empty());
}

#[test]
fn pending_opens_claim_of_an_unknown_key_is_none_and_keeps_others() {
    let mut pending = PendingOpens::new(4);
    pending.park("a", 1);
    assert_eq!(pending.claim("zzz"), None);
    assert_eq!(pending.len(), 1);
    assert_eq!(pending.claim("a"), Some(1));
}

#[test]
fn pending_opens_over_cap_evicts_the_oldest_key() {
    let mut pending = PendingOpens::new(2);
    pending.park("a", 1);
    pending.park("b", 2);
    pending.park("c", 3);
    assert_eq!(pending.len(), 2);
    assert_eq!(pending.claim("a"), None, "the oldest was evicted");
    assert_eq!(pending.claim("b"), Some(2));
    assert_eq!(pending.claim("c"), Some(3));
}

#[test]
fn pending_opens_parking_the_same_key_replaces_the_value_and_makes_it_newest() {
    let mut pending = PendingOpens::new(2);
    pending.park("a", 1);
    pending.park("b", 2);
    pending.park("a", 10);
    assert_eq!(
        pending.len(),
        2,
        "a replacement does not grow the list or evict"
    );
    pending.park("c", 3);
    assert_eq!(
        pending.claim("b"),
        None,
        "b is now the oldest and went first"
    );
    assert_eq!(
        pending.claim("a"),
        Some(10),
        "the replaced key was not evicted early"
    );
    assert_eq!(pending.claim("c"), Some(3));
}

#[test]
fn pending_opens_with_cap_one_keeps_only_the_latest() {
    let mut pending = PendingOpens::new(1);
    pending.park("a", 1);
    pending.park("b", 2);
    assert_eq!(pending.len(), 1);
    assert_eq!(pending.claim("a"), None);
    assert_eq!(pending.claim("b"), Some(2));
}
