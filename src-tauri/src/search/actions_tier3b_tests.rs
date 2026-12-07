//! Tier 3 item 3 hardening tests for the process-wide action registry: the 5 s default-activation grace after the panel
//! hides, the clipboard exclusion, and that actions can never resolve a hidden panel's rows.
//!
//! Wired inside `search/actions.rs` (private statics and helpers are used):
//!   `#[cfg(test)] #[path = "actions_tier3b_tests.rs"] mod tier3b_tests;`

use super::*;
use crate::search::contracts::{SearchProviderId, SearchResult, SearchResultKind};
use std::sync::MutexGuard;
use std::time::{Duration, Instant};

/// The registry, grace slot and confirmation gate are process globals, shared with the clipboard tests through ONE lock
/// (clipboard_history_tier3b_tests::SERIAL, which also guards the clipboard history and the own-write ledger): these tests run one at a time and
/// use sequences far above anything a search test produces, so a stray concurrent search cannot replace them.
use crate::clipboard_history_tier3b_tests::SERIAL;
const BASE: u64 = u64::MAX / 2;

fn serial() -> MutexGuard<'static, ()> {
    let guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    clear_registry();
    guard
}

fn row(
    id: &str,
    provider: SearchProviderId,
    kind: SearchResultKind,
    action: SearchResultAction,
) -> SearchResult {
    SearchResult {
        id: id.to_string(),
        provider_id: provider,
        kind,
        title: id.to_string(),
        subtitle: None,
        path: None,
        action,
        terms: Vec::new(),
        aliases: Vec::new(),
        score: 1,
        provider_signal: 0,
        match_reason: "prefix".to_string(),
        record_key: id.to_string(),
        title_highlight_data: Vec::new(),
        subtitle_highlight_data: Vec::new(),
        icon_url: None,
        reserve: false,
    }
}

fn file_row() -> SearchResult {
    row(
        "everything:report",
        SearchProviderId::Everything,
        SearchResultKind::File,
        SearchResultAction::OpenFile {
            path: "C:\\data\\report.docx".to_string(),
        },
    )
}

fn quick_row() -> SearchResult {
    row(
        "quick:build",
        SearchProviderId::Commands,
        SearchResultKind::Command,
        SearchResultAction::RunCommand {
            command_id: "quick:build".to_string(),
        },
    )
}

fn clipboard_row() -> SearchResult {
    row(
        "clipboard:c-1",
        SearchProviderId::Clipboard,
        SearchResultKind::Clipboard,
        SearchResultAction::ClipboardEntry {
            entry_id: "c-1".to_string(),
        },
    )
}

fn note(sequence: u64, result: &SearchResult) -> NoteSearchActivationRequest {
    NoteSearchActivationRequest {
        sequence,
        row_id: result.id.clone(),
        record_key: result.record_key.clone(),
    }
}

fn age_grace(by: Duration) {
    let mut slot = grace();
    let (retired_at, registry) = slot.take().expect("a retired registry");
    *slot = Some((
        retired_at
            .checked_sub(by)
            .unwrap_or_else(|| Instant::now() - Duration::from_secs(1)),
        registry,
    ));
}

#[test]
fn a_live_row_resolves_for_actions_and_for_the_note() {
    let _guard = serial();
    let file = file_row();
    register_results(BASE, "report", &[file.clone(), quick_row()]);
    assert!(resolve_row(&file.id, &file.record_key, BASE).is_ok());
    assert!(resolve_for_note(&note(BASE, &file)).is_some());
}

#[test]
fn after_the_panel_hides_actions_cannot_resolve_any_row_but_the_activation_note_still_can() {
    let _guard = serial();
    let file = file_row();
    let quick = quick_row();
    register_results(BASE + 1, "build", &[file.clone(), quick.clone()]);
    retire_registry_for_hide();
    for shown in [&file, &quick] {
        assert!(
            matches!(
                resolve_row(&shown.id, &shown.record_key, BASE + 1),
                Err(ResolveError::Gone)
            ),
            "{} must not resolve for an action once the panel is hidden",
            shown.id
        );
    }
    assert!(resolve_for_note(&note(BASE + 1, &file)).is_some());
    assert!(
        resolve_for_note(&note(BASE + 1, &quick)).is_some(),
        "a Quick Command row still counts its use right after hide"
    );
}

#[test]
fn a_run_command_cannot_be_resolved_after_hide() {
    let _guard = serial();
    let quick = quick_row();
    register_results(BASE + 2, "build", &[quick.clone()]);
    retire_registry_for_hide();
    assert!(resolve_row(&quick.id, &quick.record_key, BASE + 2).is_err());
    // The grace only serves the usage note: a second hide with nothing live does not resurrect anything for actions.
    retire_registry_for_hide();
    assert!(resolve_row(&quick.id, &quick.record_key, BASE + 2).is_err());
}

#[test]
fn clipboard_rows_never_survive_into_the_grace() {
    let _guard = serial();
    let clip = clipboard_row();
    let file = file_row();
    register_results(BASE + 3, "clip x", &[clip.clone(), file.clone()]);
    assert!(
        resolve_for_note(&note(BASE + 3, &clip)).is_some(),
        "while the panel is live the registry holds it"
    );
    retire_registry_for_hide();
    assert!(
        resolve_for_note(&note(BASE + 3, &clip)).is_none(),
        "clipboard entries must not outlive the visible panel"
    );
    assert!(resolve_for_note(&note(BASE + 3, &file)).is_some());
}

#[test]
fn the_grace_expires_after_five_seconds() {
    let _guard = serial();
    let file = file_row();
    register_results(BASE + 4, "report", &[file.clone()]);
    retire_registry_for_hide();
    assert_eq!(ACTIVATION_GRACE, Duration::from_secs(5));
    age_grace(Duration::from_secs(4));
    assert!(resolve_for_note(&note(BASE + 4, &file)).is_some());
    age_grace(Duration::from_secs(2));
    assert!(
        resolve_for_note(&note(BASE + 4, &file)).is_none(),
        "6 s after hide the note resolves nothing"
    );
}

#[test]
fn the_note_is_bound_to_the_sequence_and_the_record_key() {
    let _guard = serial();
    let file = file_row();
    register_results(BASE + 5, "report", &[file.clone()]);
    retire_registry_for_hide();
    let mut wrong_sequence = note(BASE + 5, &file);
    wrong_sequence.sequence = BASE + 6;
    assert!(resolve_for_note(&wrong_sequence).is_none());
    let mut wrong_key = note(BASE + 5, &file);
    wrong_key.record_key = "everything:other".to_string();
    assert!(resolve_for_note(&wrong_key).is_none());
    let mut unknown = note(BASE + 5, &file);
    unknown.row_id = "everything:unknown".to_string();
    assert!(resolve_for_note(&unknown).is_none());
}

#[test]
fn exit_clears_the_grace_as_well_as_the_live_registry() {
    let _guard = serial();
    let file = file_row();
    register_results(BASE + 7, "report", &[file.clone()]);
    retire_registry_for_hide();
    clear_registry();
    assert!(resolve_for_note(&note(BASE + 7, &file)).is_none());
    register_results(BASE + 8, "report", &[file.clone()]);
    clear_registry();
    assert!(resolve_row(&file.id, &file.record_key, BASE + 8).is_err());
    assert!(resolve_for_note(&note(BASE + 8, &file)).is_none());
}

#[test]
fn hiding_discards_a_pending_confirmation() {
    let _guard = serial();
    let token = gate().issue(
        "window:1",
        "window:1",
        ResultActionId::RequestClose,
        Instant::now(),
    );
    retire_registry_for_hide();
    assert!(
        !gate().consume(
            &token,
            "window:1",
            "window:1",
            ResultActionId::RequestClose,
            Instant::now()
        ),
        "a token issued before the panel hid is dead"
    );
}

#[test]
fn registered_rows_carry_no_icon_data() {
    let _guard = serial();
    let mut file = file_row();
    file.icon_url = Some("data:image/png;base64,AAAA".to_string());
    register_results(BASE + 9, "report", &[file.clone()]);
    let (stored, _) = resolve_row(&file.id, &file.record_key, BASE + 9).unwrap();
    assert!(stored.result.icon_url.is_none());
}

#[test]
fn confirmation_tokens_are_128_bit_lowercase_hex_and_unique() {
    let mut gate = ConfirmationGate::new();
    let now = Instant::now();
    let mut seen = std::collections::HashSet::new();
    for _ in 0..500 {
        let token = gate.issue("w", "w", ResultActionId::RequestClose, now);
        assert_eq!(token.len(), 32, "{token}");
        assert!(
            token
                .chars()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()),
            "{token}"
        );
        assert!(seen.insert(token), "a token repeated");
    }
}

#[test]
fn a_replaced_token_never_matches_again_even_when_a_later_one_equals_nothing() {
    let mut gate = ConfirmationGate::new();
    let now = Instant::now();
    let first = gate.issue("w", "w", ResultActionId::RequestClose, now);
    let second = gate.issue("w", "w", ResultActionId::RequestClose, now);
    assert_ne!(first, second);
    assert!(!gate.consume(&first, "w", "w", ResultActionId::RequestClose, now));
    assert!(gate.consume(&second, "w", "w", ResultActionId::RequestClose, now));
    assert!(
        !gate.consume("", "w", "w", ResultActionId::RequestClose, now),
        "an empty token (the generator failed) can never confirm"
    );
}

// ---- purge epoch (N2) and unverifiable windows (N1) ---------------------------------------------------------------

fn window_row(window_id: &str) -> SearchResult {
    row(
        &format!("window:{window_id}"),
        SearchProviderId::OpenWindows,
        SearchResultKind::Window,
        SearchResultAction::FocusWindow {
            window_id: window_id.to_string(),
        },
    )
}

#[test]
fn clipboard_rows_of_a_search_that_started_before_a_purge_are_never_registered() {
    let _guard = serial();
    let clip = clipboard_row();
    let file = file_row();
    let stale = crate::clipboard_history::purge_epoch().wrapping_sub(1);
    assert!(!crate::clipboard_history::rows_current(stale));
    register_results_since(stale, BASE + 10, "clip x", &[clip.clone(), file.clone()]);
    assert!(
        resolve_row(&clip.id, &clip.record_key, BASE + 10).is_err(),
        "a pre-purge clipboard row must not resolve"
    );
    assert!(
        resolve_row(&file.id, &file.record_key, BASE + 10).is_ok(),
        "other rows of the same search are unaffected"
    );
}

#[test]
fn clipboard_rows_of_a_current_search_are_registered() {
    let _guard = serial();
    let clip = clipboard_row();
    let epoch = crate::clipboard_history::purge_epoch();
    assert!(crate::clipboard_history::rows_current(epoch));
    register_results_since(epoch, BASE + 11, "clip x", &[clip.clone()]);
    assert!(resolve_row(&clip.id, &clip.record_key, BASE + 11).is_ok());
}

#[test]
fn a_future_epoch_is_not_current_either() {
    let future = crate::clipboard_history::purge_epoch().wrapping_add(1);
    assert!(!crate::clipboard_history::rows_current(future));
}

#[test]
fn a_window_row_whose_handle_names_no_live_window_keeps_no_window_actions() {
    let _guard = serial();
    let bogus = window_row("2147483646");
    register_results(BASE + 12, "notes", &[bogus.clone()]);
    let (stored, query) = resolve_row(&bogus.id, &bogus.record_key, BASE + 12).unwrap();
    assert!(
        stored.window_identity.is_none(),
        "an unverifiable handle must not become an identity"
    );
    let context = ActionContext {
        has_previous_window: false,
    };
    for action in [
        ResultActionId::Focus,
        ResultActionId::Minimize,
        ResultActionId::SnapLeft,
        ResultActionId::RequestClose,
    ] {
        assert_eq!(
            plan_action(&stored, &query, action, &context),
            Err(PlanRefusal::IdentityMissing),
            "{action:?}"
        );
    }
}

#[test]
fn an_unparseable_window_handle_is_not_a_window() {
    let _guard = serial();
    for id in ["not-a-number", "", "-", "1e9"] {
        let row = window_row(id);
        register_results(BASE + 13, "notes", &[row.clone()]);
        let (stored, _) = resolve_row(&row.id, &row.record_key, BASE + 13).unwrap();
        assert!(stored.window_identity.is_none(), "{id:?}");
    }
}

#[cfg(target_os = "windows")]
mod window_refusals {
    use super::*;
    use crate::window_snap::{IdentityError, SnapError, SnapExecError, SnapRefusal};

    #[test]
    fn a_window_that_changed_is_refused_with_the_changed_code_and_message() {
        let refusal = window_refusal(SnapExecError::Identity(IdentityError::Changed));
        assert_eq!(refusal.code, ActionRefusalCode::IdentityChanged);
        assert!(refusal.message.contains("changed"), "{}", refusal.message);
        assert!(
            refusal.message.contains("search again"),
            "{}",
            refusal.message
        );
    }

    #[test]
    fn a_closed_window_is_refused_as_unavailable_not_as_changed() {
        let refusal = window_refusal(SnapExecError::Identity(IdentityError::Gone));
        assert_eq!(refusal.code, ActionRefusalCode::WindowUnavailable);
        assert!(refusal.message.contains("gone"), "{}", refusal.message);
    }

    #[test]
    fn every_snap_refusal_keeps_its_own_code_and_truthful_message() {
        for (reason, code) in [
            (SnapRefusal::OwnWindow, ActionRefusalCode::OwnWindow),
            (SnapRefusal::Elevated, ActionRefusalCode::Elevated),
            (SnapRefusal::Hung, ActionRefusalCode::Hung),
            (
                SnapRefusal::NotVisible,
                ActionRefusalCode::WindowUnavailable,
            ),
        ] {
            let refusal = window_refusal(SnapExecError::Refused(reason));
            assert_eq!(refusal.code, code);
            assert_eq!(refusal.message, reason.message());
        }
    }

    #[test]
    fn sizing_failures_say_the_numbers_and_never_claim_the_window_changed() {
        let small = window_refusal(SnapExecError::Plan(SnapError::BelowMinimumSize {
            required: (400, 300),
            available: (333, 600),
        }));
        assert_eq!(small.code, ActionRefusalCode::Failed);
        assert!(small.message.contains("400 x 300") && small.message.contains("333 x 600"));
        let empty = window_refusal(SnapExecError::Plan(SnapError::EmptyWorkArea));
        assert_eq!(empty.code, ActionRefusalCode::Failed);
        assert!(!empty.message.contains("changed"));
    }

    #[test]
    fn a_native_failure_passes_its_message_through() {
        let refusal = window_refusal(SnapExecError::Native("SetWindowPos failed".into()));
        assert_eq!(refusal.code, ActionRefusalCode::Failed);
        assert_eq!(refusal.message, "SetWindowPos failed");
    }
}
