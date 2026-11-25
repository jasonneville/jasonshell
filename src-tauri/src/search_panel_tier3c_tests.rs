//! Tier 3 item 3 hardening tests, round 3: purging clipboard previews from the stored panel payload, and keeping them out of Debug.
//!
//! Wired inside `search_panel.rs` (private helpers are used):
//!   `#[cfg(test)] #[path = "search_panel_tier3c_tests.rs"] mod tier3c_tests;`

use super::*;
use serde_json::json;

fn clipboard_row() -> Value {
    json!({ "id": "clipboard:c-1", "kind": "clipboard", "providerId": "clipboard", "title": "hunter2 secret preview" })
}

fn file_row() -> Value {
    json!({ "id": "everything:a", "kind": "file", "providerId": "everything", "title": "report.docx" })
}

fn payload(rows: Vec<Value>) -> Value {
    json!({
        "query": "clip x", "sequence": 9, "phase": "local", "presentation": "centered",
        "selectedIndex": 1, "statusMessage": "3 results", "results": rows
    })
}

fn state_with(value: Option<Value>) -> Mutex<SearchPanelRuntimeState> {
    let state = Mutex::new(SearchPanelRuntimeState::default());
    state.lock().unwrap().latest_payload = value;
    state
}

#[test]
fn a_payload_without_clipboard_rows_is_left_alone() {
    assert!(payload_without_clipboard_rows(&payload(vec![file_row()])).is_none());
    assert!(payload_without_clipboard_rows(&payload(vec![])).is_none());
    assert!(payload_without_clipboard_rows(&json!({ "query": "x" })).is_none());
    assert!(payload_without_clipboard_rows(&json!({ "results": "nope" })).is_none());
}

#[test]
fn any_clipboard_row_empties_the_whole_result_list_and_selection() {
    let emptied = payload_without_clipboard_rows(&payload(vec![file_row(), clipboard_row()]))
        .expect("holds a clipboard row");
    assert_eq!(emptied["results"], json!([]));
    assert_eq!(emptied["selectedIndex"], -1);
    assert_eq!(emptied["statusMessage"], "Clipboard history was cleared");
}

#[test]
fn the_emptied_payload_still_counts_as_the_final_state_of_the_same_search() {
    let emptied = payload_without_clipboard_rows(&payload(vec![clipboard_row()])).unwrap();
    assert_eq!(emptied["phase"], "complete");
    assert_eq!(emptied["query"], "clip x");
    assert_eq!(emptied["sequence"], 9);
    assert_eq!(emptied["presentation"], "centered");
}

#[test]
fn a_row_is_a_clipboard_row_by_kind_or_by_provider() {
    let by_kind = json!({ "id": "a", "kind": "clipboard" });
    let by_provider = json!({ "id": "b", "kind": "file", "providerId": "clipboard" });
    assert!(payload_without_clipboard_rows(&payload(vec![by_kind])).is_some());
    assert!(payload_without_clipboard_rows(&payload(vec![by_provider])).is_some());
}

#[test]
fn the_stored_payload_loses_its_previews_and_a_second_purge_finds_nothing() {
    let state = state_with(Some(payload(vec![file_row(), clipboard_row()])));
    let emptied = take_clipboard_rows(&state).expect("something was purged");
    assert_eq!(emptied["results"], json!([]));
    let stored = state.lock().unwrap().latest_payload.clone().expect("kept");
    assert!(
        !stored.to_string().contains("hunter2"),
        "the preview must be gone from what a reopened panel would fetch"
    );
    assert!(take_clipboard_rows(&state).is_none());
}

#[test]
fn a_stored_payload_without_previews_and_an_empty_store_are_untouched() {
    let kept = payload(vec![file_row()]);
    let state = state_with(Some(kept.clone()));
    assert!(take_clipboard_rows(&state).is_none());
    assert_eq!(state.lock().unwrap().latest_payload, Some(kept));
    let empty = state_with(None);
    assert!(take_clipboard_rows(&empty).is_none());
}

#[test]
fn a_poisoned_state_lock_still_purges() {
    let state = std::sync::Arc::new(state_with(Some(payload(vec![clipboard_row()]))));
    let poisoner = std::sync::Arc::clone(&state);
    let _ = std::thread::spawn(move || {
        let _guard = poisoner.lock().unwrap();
        panic!("poison the lock");
    })
    .join();
    assert!(take_clipboard_rows(&state).is_some());
}

fn search_result(kind: &str, provider: Option<&str>, title: &str) -> SearchPanelResult {
    serde_json::from_value(json!({
        "id": "r", "providerId": provider, "kind": kind, "title": title, "subtitle": "sub",
        "terms": "", "priority": 0.0, "score": null, "iconUrl": null, "path": null, "url": null,
        "actionId": null, "actionArgs": null, "copyText": null, "autoCompleteText": null,
        "titleHighlightData": null, "subtitleHighlightData": null, "recordKey": "rk"
    }))
    .expect("a panel result")
}

#[test]
fn debug_output_of_a_clipboard_row_never_shows_the_copied_text() {
    for row in [
        search_result("clipboard", Some("clipboard"), "hunter2 secret preview"),
        search_result("file", Some("clipboard"), "hunter2 secret preview"),
    ] {
        let shown = format!("{row:?}");
        assert!(!shown.contains("hunter2"), "{shown}");
        assert!(shown.contains("redacted"), "{shown}");
    }
}

#[test]
fn debug_output_of_an_ordinary_row_stays_useful() {
    let shown = format!(
        "{:?}",
        search_result("file", Some("everything"), "report.docx")
    );
    assert!(shown.contains("report.docx"), "{shown}");
}

// ---- drop_dead_clipboard_rows: a search that raced a purge cannot publish previews -----------------------

fn live_only(live: &'static [&'static str]) -> impl Fn(&str) -> bool {
    move |id| live.contains(&id)
}

#[test]
fn dead_clipboard_rows_are_removed_and_the_selection_cleared() {
    let mut value = payload(vec![file_row(), clipboard_row()]);
    drop_dead_clipboard_rows(&mut value, live_only(&[]));
    let rows = value["results"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["id"], "everything:a");
    assert_eq!(value["selectedIndex"], -1);
    assert!(!value.to_string().contains("hunter2"));
}

#[test]
fn live_clipboard_rows_and_the_selection_are_untouched() {
    let mut value = payload(vec![file_row(), clipboard_row()]);
    drop_dead_clipboard_rows(&mut value, live_only(&["clipboard:c-1"]));
    assert_eq!(value["results"].as_array().unwrap().len(), 2);
    assert_eq!(value["selectedIndex"], 1);
}

#[test]
fn only_the_dead_rows_go_when_live_and_dead_ones_mix() {
    let live = json!({ "id": "clipboard:live", "kind": "clipboard", "providerId": "clipboard", "title": "keep" });
    let dead = json!({ "id": "clipboard:dead", "kind": "clipboard", "providerId": "clipboard", "title": "hunter2" });
    let mut value = payload(vec![dead, live, file_row()]);
    drop_dead_clipboard_rows(&mut value, live_only(&["clipboard:live"]));
    let ids: Vec<&str> = value["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["clipboard:live", "everything:a"]);
    assert_eq!(value["selectedIndex"], -1);
}

#[test]
fn non_clipboard_rows_are_never_asked_about_and_never_removed() {
    let mut value = payload(vec![file_row()]);
    drop_dead_clipboard_rows(&mut value, |_| {
        panic!("liveness is only asked for clipboard rows")
    });
    assert_eq!(value["results"].as_array().unwrap().len(), 1);
    assert_eq!(value["selectedIndex"], 1, "nothing removed, selection kept");
}

#[test]
fn a_clipboard_row_without_an_id_is_dead_and_matching_is_by_kind_or_provider() {
    let no_id = json!({ "kind": "clipboard", "title": "hunter2" });
    let by_provider =
        json!({ "id": "x", "kind": "file", "providerId": "clipboard", "title": "hunter2" });
    let mut value = payload(vec![no_id, by_provider]);
    drop_dead_clipboard_rows(&mut value, live_only(&["clipboard:x"]));
    assert_eq!(
        value["results"].as_array().unwrap().len(),
        0,
        "an id that is not a live row id is dead"
    );
}

#[test]
fn a_payload_without_a_result_list_is_left_alone() {
    let mut value = json!({ "query": "x", "selectedIndex": 3 });
    drop_dead_clipboard_rows(&mut value, live_only(&[]));
    assert_eq!(value, json!({ "query": "x", "selectedIndex": 3 }));
    let mut not_a_list = json!({ "results": "nope", "selectedIndex": 3 });
    drop_dead_clipboard_rows(&mut not_a_list, live_only(&[]));
    assert_eq!(not_a_list["selectedIndex"], 3);
}
