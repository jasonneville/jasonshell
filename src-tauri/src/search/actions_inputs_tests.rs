//! Quick Commands declared inputs: the Ctrl+K "Run" follow-up for a Quick Command that needs its declared
//! inputs. Pure; no app.
//!
//! Wired in `search/mod.rs` as `#[cfg(test)] mod actions_inputs_tests;`.

use super::actions::{follow_up_for_quick_command_outcome, ActionFollowUp};
use crate::quick_commands::{OpenPanelReason, SearchQuickCommandRunResult};
use serde_json::json;

#[test]
fn a_started_run_has_no_follow_up() {
    let started = SearchQuickCommandRunResult::Started {
        run_id: "r".into(),
        process_id: 1,
    };
    assert_eq!(follow_up_for_quick_command_outcome(started), None);
}

#[test]
fn declared_inputs_reveal_the_command_and_ask_to_focus_the_form() {
    let outcome = SearchQuickCommandRunResult::OpenPanel {
        command_id: "build".into(),
        reason: OpenPanelReason::DeclaredInputs,
    };
    assert_eq!(
        follow_up_for_quick_command_outcome(outcome),
        Some(ActionFollowUp::RevealQuickCommand {
            command_id: "build".into(),
            focus_inputs: true
        })
    );
}

#[test]
fn a_runtime_prompt_reveals_without_focusing_the_form() {
    let outcome = SearchQuickCommandRunResult::OpenPanel {
        command_id: "build".into(),
        reason: OpenPanelReason::RuntimeInput,
    };
    assert_eq!(
        follow_up_for_quick_command_outcome(outcome),
        Some(ActionFollowUp::RevealQuickCommand {
            command_id: "build".into(),
            focus_inputs: false
        })
    );
}

#[test]
fn reveal_follow_up_wire_shape_is_additive() {
    let focused = serde_json::to_value(ActionFollowUp::RevealQuickCommand {
        command_id: "build".into(),
        focus_inputs: true,
    })
    .unwrap();
    assert_eq!(
        focused,
        json!({"kind": "revealQuickCommand", "commandId": "build", "focusInputs": true})
    );
    // An older payload without the field still parses, defaulting to false.
    let legacy: ActionFollowUp =
        serde_json::from_value(json!({"kind": "revealQuickCommand", "commandId": "build"}))
            .unwrap();
    assert_eq!(
        legacy,
        ActionFollowUp::RevealQuickCommand {
            command_id: "build".into(),
            focus_inputs: false
        }
    );
}
