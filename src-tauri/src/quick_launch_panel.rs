use crate::ipc::IpcError;
use crate::launchers::canonicalize_pinned_taskbar_shortcut_path;
use crate::shell_windows::{
    BOTTOM_BAR_LABEL, QUICK_LAUNCH_PANEL_HEIGHT_LOGICAL, QUICK_LAUNCH_PANEL_LABEL,
    QUICK_LAUNCH_PANEL_WIDTH_LOGICAL,
};
use crate::surface_hide::{request_hide, Outcome, Reason};
use crate::sync_ext::LockExt;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, WebviewWindow, Window};

pub const QUICK_LAUNCH_PANEL_CLOSED_EVENT: &str = "quick-launch-panel:closed";
pub const QUICK_LAUNCH_PANEL_OPEN_EVENT: &str = "quick-launch-panel:open";

#[derive(serde::Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct QuickLaunchPanelShowArgs {
    pub anchor_left: f64,
    pub anchor_width: f64,
    pub nonce: String,
    pub rows: Vec<QuickLaunchPanelRow>,
}

#[derive(serde::Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct QuickLaunchPanelSelectArgs {
    pub nonce: String,
    pub shortcut_path: String,
}

#[derive(serde::Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct QuickLaunchPanelRunAsAdminArgs {
    pub nonce: String,
    pub shortcut_path: String,
}

#[derive(serde::Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct QuickLaunchPanelOpenPayload {
    pub nonce: String,
    pub rows: Vec<QuickLaunchPanelRow>,
}

#[derive(serde::Serialize, serde::Deserialize, Clone, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct QuickLaunchPanelRow {
    pub shortcut_path: String,
    pub name: String,
    pub icon_url: String,
    pub target_path: Option<String>,
}

/// Session bookkeeping for the quick launch panel. Pure state, no window calls:
/// every transition is one short critical section, so the rules below are
/// testable without a window.
///
/// * `generation` is a tombstone counter. A show claims a generation when it is
///   dispatched; every hide (and every completed selection) advances it, so a
///   show whose slow work (row canonicalisation) finishes after a hide can see it
///   was superseded and must not appear.
/// * `pending_nonce` is the nonce of a show that was dispatched but not applied
///   yet. A hide that cancels it reports that nonce, so the renderer (which holds
///   the nonce from the moment it asked to open) can clear its open state.
#[derive(Default)]
struct QuickLaunchPanelRuntimeState {
    nonce: Option<String>,
    pending_nonce: Option<String>,
    allowed_shortcuts: BTreeSet<PathBuf>,
    generation: u64,
    /// An action of the live session is in flight: a focus loss then means the launched program took
    /// the foreground, so the panel hides at once.
    activating: bool,
}

impl QuickLaunchPanelRuntimeState {
    /// The live session `nonce` started an action.
    fn mark_activating(&mut self, nonce: &str) {
        self.activating = self.nonce.as_deref() == Some(nonce);
    }

    /// Called at command dispatch, before any slow work.
    fn claim_show(&mut self, nonce: &str) -> u64 {
        self.generation += 1;
        self.pending_nonce = Some(nonce.to_owned());
        self.generation
    }

    /// Called on the UI thread right before the panel is shown. Returns false when
    /// a hide (or a newer show) superseded this one.
    fn apply_show(
        &mut self,
        generation: u64,
        nonce: &str,
        allowed_shortcuts: BTreeSet<PathBuf>,
    ) -> bool {
        if self.generation != generation {
            return false;
        }
        self.pending_nonce = None;
        self.activating = false;
        self.nonce = Some(nonce.to_owned());
        self.allowed_shortcuts = allowed_shortcuts;
        true
    }

    /// A show that failed or timed out before it became visible gives its claim
    /// back and advances the generation, so nothing still queued under that claim
    /// can appear later.
    fn abandon_show(&mut self, generation: u64) {
        if self.generation == generation {
            self.generation += 1;
            self.pending_nonce = None;
        }
    }

    /// Hide: always advances the generation. Returns the nonce the renderer can
    /// match (the live session, else the pending one).
    fn take_hide(&mut self) -> Option<String> {
        self.generation += 1;
        let nonce = self.nonce.take().or_else(|| self.pending_nonce.take());
        self.pending_nonce = None;
        self.activating = false;
        self.allowed_shortcuts.clear();
        nonce
    }

    /// Completion of an action started inside a session (a launch). Hides only if
    /// that very session is still the live one.
    fn finish_if_nonce(&mut self, nonce: &str) -> bool {
        if self.nonce.as_deref() != Some(nonce) {
            return false;
        }
        self.take_hide();
        true
    }
}

fn state() -> &'static Mutex<QuickLaunchPanelRuntimeState> {
    static STATE: OnceLock<Mutex<QuickLaunchPanelRuntimeState>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(QuickLaunchPanelRuntimeState::default()))
}

fn validate_quick_launch_panel_shortcut(
    args_nonce: &str,
    shortcut_path: &str,
) -> Result<PathBuf, String> {
    let (nonce, allowed_shortcuts) = {
        let state = state().lock_or_recover();
        (state.nonce.clone(), state.allowed_shortcuts.clone())
    };
    if nonce.as_deref() != Some(args_nonce) {
        return Err("Stale quick launch panel nonce".to_string());
    }
    let canonical_shortcut_path = canonicalize_pinned_taskbar_shortcut_path(shortcut_path)?;
    if !allowed_shortcuts.contains(&canonical_shortcut_path) {
        return Err("Quick launch shortcut not allowed".to_string());
    }
    Ok(canonical_shortcut_path)
}

fn emit_closed_to_bottom_bar(app_handle: &AppHandle, nonce: &Option<String>) -> Result<(), String> {
    app_handle
        .emit_to(
            BOTTOM_BAR_LABEL,
            QUICK_LAUNCH_PANEL_CLOSED_EVENT,
            serde_json::json!({ "nonce": nonce }),
        )
        .map_err(|error| format!("Failed to publish quick launch panel closed event: {error}"))
}

fn emit_closed_to_panel(app_handle: &AppHandle, nonce: &Option<String>) -> Result<(), String> {
    let payload = serde_json::json!({ "nonce": nonce });
    app_handle
        .emit_to(
            QUICK_LAUNCH_PANEL_LABEL,
            QUICK_LAUNCH_PANEL_CLOSED_EVENT,
            payload,
        )
        .map_err(|error| format!("Failed to publish quick launch panel closed event: {error}"))
}

/// Canonicalizing every row touches the filesystem, so it runs on a pool thread.
/// Geometry, show, focus, session state and the open event then happen together
/// in ONE UI-thread turn, so a hide cannot interleave with a half-applied show.
/// The generation claimed at dispatch is what makes a late show harmless.
#[tauri::command]
#[specta::specta]
pub async fn show_quick_launch_panel(
    window: WebviewWindow,
    app_handle: AppHandle,
    args: QuickLaunchPanelShowArgs,
) -> Result<(), IpcError> {
    // The arrival ticket is claimed before anything can fail, so no outcome leaves it behind.
    let intent = crate::lazy_windows::begin_intent(&app_handle, QUICK_LAUNCH_PANEL_LABEL);
    if window.label() != BOTTOM_BAR_LABEL {
        return Err(IpcError::unauthorized(
            "Unauthorized caller for command show_quick_launch_panel",
        ));
    }
    // A hide that arrived after this show (IPC order) means it must not claim or open anything.
    let Some(intent) = intent else {
        return Ok(());
    };
    // Claimed at dispatch (first poll), before any await.
    let generation = state().lock_or_recover().claim_show(&args.nonce);
    let canonical_rows = args
        .rows
        .iter()
        .map(|row| row.shortcut_path.clone())
        .collect::<Vec<_>>();
    // The window build runs alongside the canonicalization, so a cold open pays the longer of the two.
    // A failed prepare is not reported here: the open below meets the same refusal and reports it.
    let (_, allowed_shortcuts) = futures_util::future::join(
        crate::lazy_windows::prepare(&app_handle, QUICK_LAUNCH_PANEL_LABEL),
        crate::ipc::blocking::run_blocking("show_quick_launch_panel", move || {
            canonical_rows
                .iter()
                .map(|path| canonicalize_pinned_taskbar_shortcut_path(path))
                .collect::<Result<BTreeSet<_>, _>>()
        }),
    )
    .await;
    let allowed_shortcuts = match allowed_shortcuts {
        Ok(allowed) => allowed,
        Err(error) => {
            state().lock_or_recover().abandon_show(generation);
            return Err(IpcError::from(error));
        }
    };
    // The panel is created on first use; this open is held until its renderer is ready and a
    // hide (which advances the generation) cancels it.
    let shown = crate::lazy_windows::open_for(&app_handle, intent, move |panel| {
        show_quick_launch_panel_on_main(panel, &args, &allowed_shortcuts, generation)
            .map_err(IpcError::from)
    })
    .await;
    if !matches!(shown, Ok(Some(()))) {
        // A failed, cancelled or timed-out open must not leave a claim that could still apply.
        state().lock_or_recover().abandon_show(generation);
    }
    shown.map(|_| ())
}

/// UI thread only, on the live window. Holds no state lock across a window call.
fn show_quick_launch_panel_on_main(
    panel: &WebviewWindow,
    args: &QuickLaunchPanelShowArgs,
    allowed_shortcuts: &BTreeSet<PathBuf>,
    generation: u64,
) -> Result<(), String> {
    let app_handle = panel.app_handle();
    if !state()
        .lock()
        .unwrap()
        .apply_show(generation, &args.nonce, allowed_shortcuts.clone())
    {
        // A hide (or a newer show) won the race: stay hidden.
        return Ok(());
    }
    let fail = |message: String| {
        // The open failed: nothing may linger, so no exit motion.
        let _ = request_hide(
            app_handle,
            QUICK_LAUNCH_PANEL_LABEL,
            Reason::SynchronousContract,
            |_| {},
            |_| {},
        );
        let mut state = state().lock_or_recover();
        if state.generation == generation {
            state.take_hide();
        }
        Err(message)
    };
    let Some(bottom_bar) = app_handle.get_webview_window(BOTTOM_BAR_LABEL) else {
        return fail("Bottom bar window is unavailable".to_string());
    };
    let bottom_position = match bottom_bar.outer_position() {
        Ok(position) => position,
        Err(error) => return fail(format!("Failed to read bottom-bar position: {error}")),
    };
    let scale_factor = match bottom_bar.scale_factor() {
        Ok(scale) => scale,
        Err(error) => return fail(format!("Failed to read bottom-bar scale factor: {error}")),
    };
    let width = (QUICK_LAUNCH_PANEL_WIDTH_LOGICAL * scale_factor).round() as u32;
    let height = (QUICK_LAUNCH_PANEL_HEIGHT_LOGICAL * scale_factor).round() as u32;
    let monitor = bottom_bar.current_monitor().ok().flatten();
    let screen_width = monitor
        .as_ref()
        .map(|monitor| monitor.size().width)
        .unwrap_or(width);
    let work_area_origin_x = monitor
        .as_ref()
        .map(|monitor| monitor.position().x)
        .unwrap_or(0);
    let work_area_origin_y = monitor
        .as_ref()
        .map(|monitor| monitor.position().y)
        .unwrap_or(0);
    let anchor_left = (args.anchor_left * scale_factor).round() as i32;
    let anchor_width = (args.anchor_width * scale_factor).round() as i32;
    let max_x = screen_width.saturating_sub(width) as i32;
    let x = (work_area_origin_x + anchor_left)
        .clamp(work_area_origin_x, work_area_origin_x + max_x.max(0))
        .min(
            (work_area_origin_x + anchor_left + anchor_width - width as i32)
                .max(work_area_origin_x),
        );
    let y = (bottom_position.y - height as i32).max(work_area_origin_y);
    if let Err(error) = panel.set_size(PhysicalSize::new(width, height)) {
        return fail(format!("Failed to size quick launch panel: {error}"));
    }
    if let Err(error) = panel.set_position(PhysicalPosition::new(x, y)) {
        return fail(format!("Failed to position quick launch panel: {error}"));
    }
    let was_visible = panel.is_visible().unwrap_or(false);
    if let Err(error) = panel.show() {
        return fail(format!("Failed to show quick launch panel: {error}"));
    }
    crate::surface_hide::announce_shown(app_handle, QUICK_LAUNCH_PANEL_LABEL, was_visible);
    if let Err(error) = panel.set_focus() {
        return fail(format!("Failed to focus quick launch panel: {error}"));
    }
    if let Err(error) = app_handle.emit_to(
        QUICK_LAUNCH_PANEL_LABEL,
        QUICK_LAUNCH_PANEL_OPEN_EVENT,
        QuickLaunchPanelOpenPayload {
            nonce: args.nonce.clone(),
            rows: args.rows.clone(),
        },
    ) {
        return fail(format!(
            "Failed to publish quick launch panel open event: {error}"
        ));
    }
    Ok(())
}

/// A session is live or being prepared: the hidden window still owns work.
pub(crate) fn session_active() -> bool {
    let state = state().lock_or_recover();
    state.nonce.is_some() || state.pending_nonce.is_some()
}

/// UI thread. Always advances the generation first, so a show that is still
/// canonicalising cannot appear after this hide, and reports the live or pending
/// nonce so the renderer can clear its open state either way.
#[tauri::command]
#[specta::specta]
pub fn hide_quick_launch_panel(window: Window, app_handle: AppHandle) -> Result<(), IpcError> {
    if window.label() != BOTTOM_BAR_LABEL && window.label() != QUICK_LAUNCH_PANEL_LABEL {
        return Err(IpcError::unauthorized(
            "Unauthorized caller for command hide_quick_launch_panel",
        ));
    }
    let reason = if window.label() == QUICK_LAUNCH_PANEL_LABEL {
        Reason::CloseButton
    } else {
        Reason::ToggleOff
    };
    (hide_and_publish(&app_handle, reason, |state| Some(state.take_hide()))).map_err(IpcError::from)
}

/// Shared UI-thread hide: `decide` mutates the session state and returns
/// `Some(nonce)` when the panel must actually close. The session ends at once; the
/// native hide (after the exit motion of a dismissal) is followed by the closed event.
fn hide_and_publish(
    app_handle: &AppHandle,
    reason: Reason,
    decide: impl FnOnce(&mut QuickLaunchPanelRuntimeState) -> Option<Option<String>>,
) -> Result<(), String> {
    let Some(nonce) = decide(&mut state().lock_or_recover()) else {
        return Ok(());
    };
    let panel_nonce = nonce.clone();
    // A panel that was never created is already hidden; this also cancels an open in flight. The bottom
    // bar hears the nonce at the request, even when the hide later fails, so it never keeps a phantom
    // open panel; the panel's own copy waits for the native hide.
    match request_hide(
        app_handle,
        QUICK_LAUNCH_PANEL_LABEL,
        reason,
        move |app| {
            let _ = emit_closed_to_bottom_bar(app, &nonce);
        },
        move |app| {
            let _ = emit_closed_to_panel(app, &panel_nonce);
        },
    ) {
        Outcome::Failed(error) => Err(format!("Failed to hide quick launch panel: {error}")),
        Outcome::Absent | Outcome::Done | Outcome::Closing => Ok(()),
    }
}

#[tauri::command]
#[specta::specta]
pub fn hide_quick_launch_panel_on_focus_loss(
    window: Window,
    app_handle: AppHandle,
) -> Result<(), IpcError> {
    if window.label() != QUICK_LAUNCH_PANEL_LABEL {
        return Err(IpcError::unauthorized(
            "Unauthorized caller for command hide_quick_launch_panel_on_focus_loss",
        ));
    }
    // A session whose action is in flight (a slow UAC prompt) hides at once: the program being started
    // needs the foreground. Any other focus loss plays the exit.
    let reason = if state().lock_or_recover().activating {
        Reason::Activation
    } else {
        Reason::FocusLoss
    };
    // Only a live session loses focus; a stale focus-loss event from an earlier
    // session must not cancel a show that is still being prepared.
    (hide_and_publish(&app_handle, reason, |state| {
        state.nonce.is_some().then(|| state.take_hide())
    }))
    .map_err(IpcError::from)
}

/// Hides the panel after an action, on the UI thread, only if `nonce` is still
/// the live session. A late completion (slow UAC prompt) never closes a newer one.
async fn hide_after_action(app_handle: &AppHandle, nonce: String) -> Result<(), IpcError> {
    let main_app = app_handle.clone();
    crate::ipc::main_thread::run_on_main(app_handle, "quick_launch_panel_complete", move || {
        // An action ran: the launched program needs the foreground now, so no exit motion.
        hide_and_publish(&main_app, Reason::Activation, |state| {
            state.finish_if_nonce(&nonce).then(|| Some(nonce.clone()))
        })
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn select_quick_launch_panel(
    window: WebviewWindow,
    app_handle: AppHandle,
    args: QuickLaunchPanelSelectArgs,
) -> Result<(), IpcError> {
    if window.label() != QUICK_LAUNCH_PANEL_LABEL {
        return Err(IpcError::unauthorized(
            "Unauthorized caller for command select_quick_launch_panel",
        ));
    }
    let nonce = args.nonce.clone();
    state().lock_or_recover().mark_activating(&nonce);
    crate::ipc::blocking::run_blocking("select_quick_launch_panel", move || {
        let shortcut_path =
            validate_quick_launch_panel_shortcut(args.nonce.as_str(), args.shortcut_path.as_str())?;
        crate::launchers::launch_pinned_taskbar_app_internal(
            shortcut_path.to_string_lossy().into_owned(),
        )
    })
    .await?;
    hide_after_action(&app_handle, nonce).await
}

#[tauri::command]
#[specta::specta]
pub async fn run_quick_launch_panel_as_admin(
    window: WebviewWindow,
    app_handle: AppHandle,
    args: QuickLaunchPanelRunAsAdminArgs,
) -> Result<(), IpcError> {
    if window.label() != QUICK_LAUNCH_PANEL_LABEL {
        return Err(IpcError::unauthorized(
            "Unauthorized caller for command run_quick_launch_panel_as_admin",
        ));
    }
    let nonce = args.nonce.clone();
    state().lock_or_recover().mark_activating(&nonce);
    crate::ipc::blocking::run_blocking("run_quick_launch_panel_as_admin", move || {
        let shortcut_path =
            validate_quick_launch_panel_shortcut(args.nonce.as_str(), args.shortcut_path.as_str())?;
        let result = crate::launchers::run_pinned_taskbar_app_as_admin(
            shortcut_path.to_string_lossy().into_owned(),
        );
        result
    })
    .await?;
    hide_after_action(&app_handle, nonce).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn allowed(paths: &[&str]) -> BTreeSet<PathBuf> {
        paths.iter().map(PathBuf::from).collect()
    }

    #[test]
    fn hide_before_show_cancels_the_pending_show_and_reports_its_nonce() {
        let mut state = QuickLaunchPanelRuntimeState::default();
        let generation = state.claim_show("A");
        // The renderer hides while the show is still canonicalising.
        assert_eq!(state.take_hide().as_deref(), Some("A"));
        assert!(
            !state.apply_show(generation, "A", allowed(&["a.lnk"])),
            "a superseded show must not appear"
        );
        assert!(state.nonce.is_none() && state.allowed_shortcuts.is_empty());
    }

    #[test]
    fn hide_with_nothing_open_still_advances_the_generation() {
        let mut state = QuickLaunchPanelRuntimeState::default();
        assert_eq!(state.take_hide(), None);
        let before = state.generation;
        let generation = state.claim_show("A");
        assert!(generation > before);
        let _ = state.take_hide();
        assert!(!state.apply_show(generation, "A", allowed(&[])));
    }

    #[test]
    fn show_then_show_only_the_latest_applies() {
        let mut state = QuickLaunchPanelRuntimeState::default();
        let first = state.claim_show("A");
        let second = state.claim_show("B");
        assert!(!state.apply_show(first, "A", allowed(&["a.lnk"])));
        assert!(state.apply_show(second, "B", allowed(&["b.lnk"])));
        assert_eq!(state.nonce.as_deref(), Some("B"));
        assert!(state.allowed_shortcuts.contains(&PathBuf::from("b.lnk")));
        assert!(!state.allowed_shortcuts.contains(&PathBuf::from("a.lnk")));
    }

    #[test]
    fn late_completion_of_an_old_session_does_not_hide_the_new_one() {
        let mut state = QuickLaunchPanelRuntimeState::default();
        let first = state.claim_show("A");
        assert!(state.apply_show(first, "A", allowed(&["a.lnk"])));
        // Admin launch for session A is still waiting on UAC; A is hidden and B opens.
        assert_eq!(state.take_hide().as_deref(), Some("A"));
        let second = state.claim_show("B");
        assert!(state.apply_show(second, "B", allowed(&["b.lnk"])));
        assert!(!state.finish_if_nonce("A"), "stale completion is a no-op");
        assert_eq!(state.nonce.as_deref(), Some("B"));
        assert!(state.finish_if_nonce("B"));
        assert!(state.nonce.is_none());
    }

    #[test]
    fn completion_closes_its_own_session_and_blocks_a_late_show() {
        let mut state = QuickLaunchPanelRuntimeState::default();
        let generation = state.claim_show("A");
        assert!(state.apply_show(generation, "A", allowed(&["a.lnk"])));
        let late = state.claim_show("B");
        assert!(state.finish_if_nonce("A"));
        assert!(!state.apply_show(late, "B", allowed(&[])));
    }

    #[test]
    fn abandoned_show_releases_only_its_own_claim() {
        let mut state = QuickLaunchPanelRuntimeState::default();
        let first = state.claim_show("A");
        let second = state.claim_show("B");
        state.abandon_show(first);
        assert_eq!(state.pending_nonce.as_deref(), Some("B"));
        state.abandon_show(second);
        assert!(state.pending_nonce.is_none());
        // An abandoned (timed-out) show can no longer apply.
        assert!(!state.apply_show(second, "B", allowed(&[])));
    }
}

/// `show_quick_launch_panel` must not build the window strictly after the shortcut
/// canonicalization. The command is parsed (not matched as text): a `prepare` of the panel and the
/// canonicalization's `run_blocking` must both sit inside one join-like construct (or the prepare is spawned).
#[cfg(test)]
mod prepare_concurrency_tests {
    use syn::visit::Visit;

    #[derive(Default)]
    struct Shape {
        joined: bool,
        spawned_prepare: bool,
        prepare_calls: usize,
    }

    fn mentions(tokens: &str, needle: &str) -> bool {
        tokens.replace(' ', "").contains(needle)
    }

    impl<'ast> Visit<'ast> for Shape {
        fn visit_expr_macro(&mut self, expression: &'ast syn::ExprMacro) {
            let name = expression
                .mac
                .path
                .segments
                .last()
                .map(|s| s.ident.to_string())
                .unwrap_or_default();
            let tokens = expression.mac.tokens.to_string();
            if (name == "join" || name == "try_join")
                && mentions(&tokens, "prepare(")
                && mentions(&tokens, "run_blocking(")
            {
                self.joined = true;
            }
            syn::visit::visit_expr_macro(self, expression);
        }

        fn visit_expr_call(&mut self, call: &'ast syn::ExprCall) {
            let callee = match &*call.func {
                syn::Expr::Path(path) => path
                    .path
                    .segments
                    .last()
                    .map(|s| s.ident.to_string())
                    .unwrap_or_default(),
                _ => String::new(),
            };
            if callee == "prepare" {
                self.prepare_calls += 1;
            }
            if callee == "join" || callee == "try_join" {
                let mut inner = Shape::default();
                for argument in &call.args {
                    inner.visit_expr(argument);
                }
                if inner.prepare_calls > 0 {
                    self.joined = true;
                }
            }
            if callee == "spawn" {
                let mut inner = Shape::default();
                for argument in &call.args {
                    inner.visit_expr(argument);
                }
                if inner.prepare_calls > 0 {
                    self.spawned_prepare = true;
                }
            }
            syn::visit::visit_expr_call(self, call);
        }
    }

    #[test]
    fn show_quick_launch_panel_prepares_the_window_concurrently_with_the_canonicalization() {
        let file = syn::parse_file(include_str!("quick_launch_panel.rs")).expect("parse");
        let command = file
            .items
            .iter()
            .find_map(|item| match item {
                syn::Item::Fn(function) if function.sig.ident == "show_quick_launch_panel" => {
                    Some(function)
                }
                _ => None,
            })
            .expect("show_quick_launch_panel");
        let mut shape = Shape::default();
        shape.visit_block(&command.block);
        assert!(
            shape.prepare_calls > 0 || shape.joined,
            "the command prepares the quick launch window itself, before the open"
        );
        assert!(
            shape.joined || shape.spawned_prepare,
            "prepare runs concurrently with the canonicalization (join!/join(...) or a spawned prepare), not after it"
        );
    }

    // The command itself is bound to the Wry runtime and canonicalizes real taskbar pins, so the claim
    // semantics around the join are pinned on the state machine it drives.

    #[test]
    fn a_canonicalization_error_gives_the_claim_back_so_nothing_queued_can_appear() {
        let mut state = super::QuickLaunchPanelRuntimeState::default();
        let generation = state.claim_show("A");
        state.abandon_show(generation);
        assert!(state.pending_nonce.is_none() && state.nonce.is_none());
        assert!(!state.apply_show(generation, "A", Default::default()));
        assert!(state.nonce.is_none() && state.allowed_shortcuts.is_empty());
    }

    #[test]
    fn a_hide_during_the_prepare_and_canonicalization_leaves_no_show_and_abandon_does_not_clobber_it(
    ) {
        let mut state = super::QuickLaunchPanelRuntimeState::default();
        let generation = state.claim_show("A");
        assert_eq!(state.take_hide().as_deref(), Some("A"));
        let after_hide = state.generation;
        // The open path abandons its (already superseded) claim: the newer generation stays.
        state.abandon_show(generation);
        assert_eq!(state.generation, after_hide);
        assert!(!state.apply_show(generation, "A", Default::default()));
        assert!(state.nonce.is_none());
        // A later show is unaffected.
        let next = state.claim_show("B");
        assert!(state.apply_show(next, "B", Default::default()));
    }
}
