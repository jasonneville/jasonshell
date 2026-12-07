//! H2: switching the preview between tiles must not blink. When the native preview window is already
//! visible the plan never hides it, registers the NEW DWM thumbnail, updates it, and only then drops
//! the OLD one; the window is repositioned without activation.
//!
//! RED until the std-only module `src/task_preview/switch_plan.rs` exists (`prepare_preview_on_main`
//! executes the returned steps in order instead of the hard-coded hide/register sequence):
//!
//! ```ignore
//! #[derive(Debug, Clone, Copy, PartialEq, Eq)]
//! pub enum SwitchStep {
//!     HideWindow,
//!     RegisterNewThumbnail,
//!     UpdateNewThumbnail,
//!     DropOldThumbnail,
//!     EmitPayload,
//!     Reposition { activate: bool },
//!     ShowWindow,
//!     AwaitRendererAck,
//! }
//! /// `window_visible`: the preview window is currently shown. `has_old_thumbnail`: a live DWM
//! /// thumbnail is registered for the previous tile.
//! pub fn plan_preview_switch(window_visible: bool, has_old_thumbnail: bool) -> Vec<SwitchStep>;
//! ```
#[path = "../src/task_preview/switch_plan.rs"]
mod switch_plan;

use switch_plan::{plan_preview_switch, SwitchStep};

fn pos(plan: &[SwitchStep], step: SwitchStep) -> Option<usize> {
    plan.iter().position(|s| *s == step)
}

#[test]
fn visible_switch_never_hides_or_re_shows_the_window() {
    for has_old in [true, false] {
        let plan = plan_preview_switch(true, has_old);
        assert!(!plan.contains(&SwitchStep::HideWindow), "{plan:?}");
        assert!(!plan.contains(&SwitchStep::ShowWindow), "{plan:?}");
        assert!(!plan.contains(&SwitchStep::AwaitRendererAck), "{plan:?}");
    }
}

#[test]
fn visible_switch_registers_new_then_updates_then_drops_old() {
    let plan = plan_preview_switch(true, true);
    let register = pos(&plan, SwitchStep::RegisterNewThumbnail).expect("register");
    let update = pos(&plan, SwitchStep::UpdateNewThumbnail).expect("update");
    let drop_old = pos(&plan, SwitchStep::DropOldThumbnail).expect("drop old");
    assert!(register < update && update < drop_old, "{plan:?}");
}

#[test]
fn visible_switch_repositions_without_activation() {
    let plan = plan_preview_switch(true, true);
    assert!(
        plan.contains(&SwitchStep::Reposition { activate: false }),
        "{plan:?}"
    );
    assert!(
        !plan.contains(&SwitchStep::Reposition { activate: true }),
        "{plan:?}"
    );
}

#[test]
fn visible_switch_without_an_old_thumbnail_skips_the_drop() {
    let plan = plan_preview_switch(true, false);
    assert!(!plan.contains(&SwitchStep::DropOldThumbnail), "{plan:?}");
    assert!(plan.contains(&SwitchStep::RegisterNewThumbnail));
}

#[test]
fn first_show_from_hidden_shows_after_the_thumbnail_is_ready_and_waits_for_the_renderer() {
    let plan = plan_preview_switch(false, false);
    let update = pos(&plan, SwitchStep::UpdateNewThumbnail).expect("update");
    let show = pos(&plan, SwitchStep::ShowWindow).expect("show");
    assert!(update < show, "{plan:?}");
    assert!(plan.contains(&SwitchStep::AwaitRendererAck), "{plan:?}");
    assert!(
        !plan.contains(&SwitchStep::Reposition { activate: true }),
        "never activates: {plan:?}"
    );
}

#[test]
fn every_plan_registers_before_updating_and_never_duplicates_steps() {
    for visible in [true, false] {
        for has_old in [true, false] {
            let plan = plan_preview_switch(visible, has_old);
            let register = pos(&plan, SwitchStep::RegisterNewThumbnail).expect("register");
            let update = pos(&plan, SwitchStep::UpdateNewThumbnail).expect("update");
            assert!(register < update, "{plan:?}");
            for (i, step) in plan.iter().enumerate() {
                assert!(!plan[..i].contains(step), "duplicate {step:?} in {plan:?}");
            }
        }
    }
}
