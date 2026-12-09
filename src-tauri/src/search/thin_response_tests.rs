//! Wave-2 Lane F2 (SB-11 / FE-08): thin final `search_engine` response. RED until implemented.
//!
//! NOT yet registered: add to `search/mod.rs` next to the other test modules:
//!   #[cfg(test)] mod thin_response_tests;
//!
//! Contract (leader decision):
//! - `SearchEngineResponse` gains `results_delivered: bool` (camelCase `resultsDelivered`, serde default false, omitted when false).
//! - New `pub(crate) fn thin_final_response(response: SearchEngineResponse, complete_progress_emitted: bool) -> SearchEngineResponse`
//!   in `search/mod.rs`, applied by the `search_engine` command to the core's response. When a Complete progress payload was emitted
//!   for the sequence (and the response is not superseded), `results` is emptied and `results_delivered` is true; everything else
//!   (query, sequence, provider_timings, health, generated_at, diagnostics, superseded) is preserved. Otherwise the response is
//!   returned unchanged (full rows, `results_delivered` false) - the response-only path (errors, superseded, scoped fallbacks).
//! - Row registration for Ctrl+K actions is already done by the progress callback, so thinning cannot lose registrations.
//! - The field is probed through serde JSON so a pre-existing struct compiles; the `thin_final_response` call is the compile seam.

use super::contracts::{
    SearchEngineResponse, SearchProgressPayload, SearchProgressPhase, SearchQueryRequest,
};
use super::{run_search_engine, thin_final_response};
use serde_json::Value;

fn run(query: &str, sequence: u64) -> (SearchEngineResponse, Vec<SearchProgressPayload>) {
    let _guard = super::phase3_registry_test_guard();
    super::reset_latest_search_sequence_for_test(0);
    let mut progress = Vec::new();
    let response = run_search_engine(SearchQueryRequest::new(query, sequence), |payload| {
        progress.push(payload)
    });
    (response, progress)
}

fn json(response: &SearchEngineResponse) -> Value {
    serde_json::to_value(response).expect("response serializes")
}

#[test]
fn complete_progress_emitted_empties_results_and_flags_delivery() {
    let (full, progress) = run("display settings", 42);
    assert!(!full.results.is_empty(), "fixture query must produce rows");
    let complete = progress
        .iter()
        .find(|payload| payload.phase == SearchProgressPhase::Complete)
        .expect("a Complete progress payload is emitted");
    assert_eq!(
        complete.results.len(),
        full.results.len(),
        "Complete carries every final row"
    );

    let thin = thin_final_response(full.clone(), true);
    assert!(
        thin.results.is_empty(),
        "rows live only in the Complete progress payload"
    );
    assert_eq!(json(&thin)["resultsDelivered"], Value::Bool(true));
    assert_eq!(thin.sequence, full.sequence);
    assert_eq!(thin.query, full.query);
    assert_eq!(thin.provider_timings, full.provider_timings);
    assert_eq!(thin.health, full.health);
    assert_eq!(thin.generated_at, full.generated_at);
    assert_eq!(thin.diagnostics, full.diagnostics);
    assert!(!thin.superseded);
}

#[test]
fn no_complete_progress_keeps_full_rows_and_does_not_claim_delivery() {
    let (full, _) = run("display settings", 43);
    let unchanged = thin_final_response(full.clone(), false);
    assert_eq!(
        unchanged.results, full.results,
        "response-only path keeps its rows"
    );
    let value = json(&unchanged);
    assert!(
        value
            .get("resultsDelivered")
            .map_or(true, |flag| flag == &Value::Bool(false)),
        "flag absent or false when rows travel in the response"
    );
}

#[test]
fn superseded_response_is_never_flagged_delivered_and_stays_superseded() {
    let (full, _) = run("display settings", 44);
    let superseded = SearchEngineResponse {
        superseded: true,
        results: Vec::new(),
        ..full
    };
    let thin = thin_final_response(superseded.clone(), true);
    assert!(thin.superseded);
    assert!(thin.results.is_empty());
    assert!(
        json(&thin)
            .get("resultsDelivered")
            .map_or(true, |flag| flag == &Value::Bool(false)),
        "a superseded request delivered nothing"
    );
}

#[test]
fn genuinely_empty_search_with_complete_event_is_still_delivered_not_ambiguous() {
    let (full, progress) = run("zzzzqqqq-no-such-thing-9137", 45);
    if !progress
        .iter()
        .any(|payload| payload.phase == SearchProgressPhase::Complete)
    {
        return;
    }
    let thin = thin_final_response(full, true);
    assert!(thin.results.is_empty());
    assert_eq!(
        json(&thin)["resultsDelivered"],
        Value::Bool(true),
        "empty is delivered via Complete too"
    );
}

#[test]
fn wire_format_is_camel_case_and_round_trips() {
    let (full, _) = run("display settings", 46);
    let thin = thin_final_response(full, true);
    let text = serde_json::to_string(&thin).unwrap();
    assert!(text.contains("\"resultsDelivered\":true"));
    let back: SearchEngineResponse = serde_json::from_str(&text).unwrap();
    assert!(back.results.is_empty());
    // Older payloads without the field still deserialize (default false).
    let mut value: Value = serde_json::from_str(&text).unwrap();
    value.as_object_mut().unwrap().remove("resultsDelivered");
    let _: SearchEngineResponse = serde_json::from_value(value).unwrap();
}
