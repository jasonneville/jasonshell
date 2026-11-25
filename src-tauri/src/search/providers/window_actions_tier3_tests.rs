//! Tier 3 item 3 (R3) RED tests: the `window-actions` provider ("snap left").
//!
//! UNWIRED on purpose. Wire in `providers/mod.rs`:
//!   `pub(crate) mod window_actions;`
//!   `#[cfg(test)] mod window_actions_tier3_tests;`

use super::window_actions::search_window_actions;
use crate::search::contracts::{
    SearchProviderHealthState, SearchProviderId, SearchResult, SearchResultAction, SearchResultKind,
};
use crate::window_snap::SnapAction;

fn run(query: &str) -> Vec<SearchResult> {
    search_window_actions(query, 20, true).results
}

fn snaps(rows: &[SearchResult]) -> Vec<SnapAction> {
    rows.iter()
        .map(|row| match &row.action {
            SearchResultAction::WindowSnap { action } => *action,
            other => panic!("unexpected action {other:?}"),
        })
        .collect()
}

#[test]
fn exact_phrases_return_exactly_their_action_first() {
    let cases = [
        ("snap left", SnapAction::Left),
        ("snap right", SnapAction::Right),
        ("snap top", SnapAction::Top),
        ("snap bottom", SnapAction::Bottom),
        ("snap top left", SnapAction::TopLeft),
        ("snap top right", SnapAction::TopRight),
        ("snap bottom left", SnapAction::BottomLeft),
        ("snap bottom right", SnapAction::BottomRight),
        ("snap left third", SnapAction::LeftThird),
        ("snap center third", SnapAction::CenterThird),
        ("snap right third", SnapAction::RightThird),
        ("snap left two thirds", SnapAction::LeftTwoThirds),
        ("snap right two thirds", SnapAction::RightTwoThirds),
        ("maximize", SnapAction::Maximize),
        ("snap maximize", SnapAction::Maximize),
        ("center", SnapAction::Center),
        ("snap center", SnapAction::Center),
        ("restore", SnapAction::Restore),
        ("snap restore", SnapAction::Restore),
    ];
    for (query, expected) in cases {
        let rows = run(query);
        assert_eq!(snaps(&rows).first(), Some(&expected), "{query}");
    }
}

#[test]
fn matching_is_ascii_case_insensitive_and_whitespace_tolerant() {
    for query in ["SNAP LEFT", "Snap Left", "  snap   left  "] {
        assert_eq!(
            snaps(&run(query)).first(),
            Some(&SnapAction::Left),
            "{query:?}"
        );
    }
}

#[test]
fn partial_prefixes_list_matching_actions() {
    let rows = snaps(&run("snap l"));
    assert!(rows.contains(&SnapAction::Left));
    assert!(rows.contains(&SnapAction::LeftThird));
    assert!(!rows.contains(&SnapAction::Right));
    let all = snaps(&run("snap"));
    for action in [SnapAction::Left, SnapAction::Right, SnapAction::Maximize] {
        assert!(all.contains(&action), "{action:?}");
    }
}

#[test]
fn unrelated_and_too_short_queries_return_nothing() {
    for query in [
        "",
        " ",
        "s",
        "m",
        "firefox",
        "snapshot tool",
        "left",
        "snap leftover",
    ] {
        assert!(run(query).is_empty(), "{query:?}");
    }
}

#[test]
fn rows_have_stable_ids_titles_and_kinds() {
    let rows = run("snap left");
    let row = &rows[0];
    assert_eq!(row.id, "window-action:left");
    assert_eq!(row.record_key, "window-action:left");
    assert_eq!(row.provider_id, SearchProviderId::WindowActions);
    assert_eq!(row.kind, SearchResultKind::WindowAction);
    assert_eq!(row.title, "Snap left");
    assert_eq!(row.subtitle.as_deref(), Some("Previous window"));
    assert!(row.path.is_none());
    assert!(row.action.is_safe());
    let ids: std::collections::HashSet<_> = run("snap").into_iter().map(|r| r.id).collect();
    assert_eq!(ids.len(), run("snap").len(), "ids are unique");
}

#[test]
fn camel_case_action_ids_for_multiword_actions() {
    let rows = run("snap bottom right");
    assert_eq!(rows[0].id, "window-action:bottomRight");
    let rows = run("snap left two thirds");
    assert_eq!(rows[0].id, "window-action:leftTwoThirds");
}

#[test]
fn without_a_previous_window_there_are_no_rows_and_health_says_why() {
    let run = search_window_actions("snap left", 20, false);
    assert!(run.results.is_empty());
    assert_eq!(run.health.state, SearchProviderHealthState::Degraded);
    let message = run.health.message.unwrap_or_default().to_lowercase();
    assert!(message.contains("window"), "{message}");
}

#[test]
fn limit_is_honoured() {
    assert_eq!(search_window_actions("snap", 3, true).results.len(), 3);
    assert!(search_window_actions("snap", 0, true).results.is_empty());
}

#[test]
fn the_exact_row_outranks_prefix_rows() {
    let rows = run("snap left");
    let scores: Vec<i32> = rows.iter().map(|r| r.score).collect();
    assert!(
        scores.windows(2).all(|pair| pair[0] >= pair[1]),
        "{scores:?}"
    );
    assert_eq!(snaps(&rows)[0], SnapAction::Left);
}
