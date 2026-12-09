//! ACC-07 IPC seam: the panel payload (Rust `publish_search_panel` command input) must carry the per-scope
//! reserve flag. `SearchPanelResult` is `deny_unknown_fields`, so without a `reserve: Option<bool>` field every
//! payload holding a reserve row is rejected and the panel never updates.
//!
//! Wired inside `search_panel.rs`: `#[cfg(test)] #[path = "search_panel_reserve_tests.rs"] mod reserve_tests;`
//! Seam: `pub reserve: Option<bool>` (camelCase `reserve`) on `SearchPanelResult`; regenerate bindings.

use super::*;
use serde_json::json;

const TOP_N: usize = 50;
const TOTAL: usize = 140; // 50 + 6 scopes * 15

fn row(index: usize, reserve: Option<serde_json::Value>) -> Value {
    let mut row = json!({
        "id": format!("app:{index}"), "kind": "app", "providerId": "apps", "title": format!("Alpha {index}"),
        "subtitle": "", "terms": "", "priority": 1, "recordKey": format!("app:{index}")
    });
    if let Some(flag) = reserve {
        row["reserve"] = flag;
    }
    row
}

fn payload(rows: Vec<Value>) -> Value {
    json!({
        "query": "alpha", "sequence": 3, "phase": "complete", "presentation": "centered",
        "selectedIndex": 0, "statusMessage": "", "results": rows
    })
}

fn rows_140() -> Vec<Value> {
    (0..TOTAL)
        .map(|n| row(n, (n >= TOP_N).then(|| json!(true))))
        .collect()
}

#[test]
fn a_140_row_payload_with_reserve_flags_deserializes_and_validates() {
    let parsed: SearchPanelPayload = serde_json::from_value(payload(rows_140()))
        .expect("reserve is a known field of a panel row");
    parsed.validate().expect("140 rows are within the cap");
    assert_eq!(parsed.results.len(), TOTAL);
}

#[test]
fn the_reserve_flag_survives_validate_and_a_serialize_round_trip() {
    let parsed: SearchPanelPayload =
        serde_json::from_value(payload(rows_140())).expect("deserializes");
    parsed.validate().unwrap();
    let back = serde_json::to_value(&parsed).unwrap();
    let rows = back["results"].as_array().unwrap();
    for (index, row) in rows.iter().enumerate() {
        let flagged = row.get("reserve").and_then(Value::as_bool).unwrap_or(false);
        assert_eq!(
            flagged,
            index >= TOP_N,
            "row {index} reserve flag lost or invented"
        );
    }
}

#[test]
fn a_stored_payload_without_clipboard_rows_keeps_its_reserve_flags_untouched() {
    // The purge helper leaves a clipboard-free payload alone (None), so the stored JSON keeps `reserve`.
    let value = payload(rows_140());
    assert!(payload_without_clipboard_rows(&value).is_none());
    let state = state_with_latest(value.clone());
    assert!(take_clipboard_rows(&state).is_none());
    let kept = state.lock().unwrap().latest_payload.clone().unwrap();
    assert_eq!(kept, value);
}

fn state_with_latest(value: Value) -> Mutex<SearchPanelRuntimeState> {
    let state = Mutex::new(SearchPanelRuntimeState::default());
    state.lock().unwrap().latest_payload = Some(value);
    state
}

#[test]
fn a_non_boolean_reserve_is_rejected() {
    for bad in [json!("yes"), json!(1), json!({}), json!([true])] {
        let result =
            serde_json::from_value::<SearchPanelPayload>(payload(vec![row(0, Some(bad.clone()))]));
        assert!(result.is_err(), "reserve = {bad} must be rejected");
    }
}

#[test]
fn an_explicit_false_and_an_absent_flag_are_both_accepted() {
    serde_json::from_value::<SearchPanelPayload>(payload(vec![
        row(0, Some(json!(false))),
        row(1, None),
    ]))
    .expect("false and absent are valid");
}

#[test]
fn unknown_fields_are_still_denied() {
    let mut bad = row(0, None);
    bad["notAField"] = json!(1);
    assert!(serde_json::from_value::<SearchPanelPayload>(payload(vec![bad])).is_err());
}
