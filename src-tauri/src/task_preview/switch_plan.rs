//! Std-only step plan for showing the preview for a tile (H2).
//!
//! When the preview window is already visible it is never hidden or re-shown: the new DWM thumbnail
//! is registered and updated first, then the old one is dropped, and the window is repositioned
//! without activation. `prepare_preview_on_main` executes the plan in order.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SwitchStep {
    HideWindow,
    RegisterNewThumbnail,
    UpdateNewThumbnail,
    DropOldThumbnail,
    EmitPayload,
    Reposition { activate: bool },
    ShowWindow,
    AwaitRendererAck,
}

pub fn plan_preview_switch(window_visible: bool, has_old_thumbnail: bool) -> Vec<SwitchStep> {
    let mut plan = Vec::with_capacity(7);
    if !window_visible {
        plan.push(SwitchStep::HideWindow);
    }
    plan.push(SwitchStep::RegisterNewThumbnail);
    plan.push(SwitchStep::UpdateNewThumbnail);
    if has_old_thumbnail {
        plan.push(SwitchStep::DropOldThumbnail);
    }
    plan.push(SwitchStep::EmitPayload);
    plan.push(SwitchStep::Reposition { activate: false });
    if !window_visible {
        plan.push(SwitchStep::ShowWindow);
        plan.push(SwitchStep::AwaitRendererAck);
    }
    plan
}
