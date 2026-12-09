//! Typed relay for renderer-originated window-to-window events.
//!
//! Renderers hold no `core:event:allow-emit*` permission, so they cannot address
//! another window directly. Each cross-window notification goes through the one
//! `relay_shell_event` command instead:
//!
//! * the **source** is the calling `WebviewWindow` label, never a payload field;
//! * the **targets** are fixed here, per event;
//! * the **payload** is a typed value with `deny_unknown_fields` and size bounds;
//! * a source that is not allowed for the event, or a payload that fails validation,
//!   is rejected (`unauthorized` / `invalid`) and nothing is emitted.
//!
//! The command is synchronous so one window's relays keep their invocation order
//! (search keystrokes, the context-menu open -> select protocol).

use super::{emit, IpcError};
use crate::contracts::surfaces::{
    BOTTOM_BAR, CONTEXT_MENU_OVERLAY, NETWORK_CARD, SEARCH_PANEL, TASK_GALLERY, TASK_PREVIEW,
    TERMINAL_PANEL, TOP_BAR, TRAY_PANEL,
};
use serde::{Deserialize, Serialize};
use std::sync::Mutex;
use tauri::{AppHandle, State, WebviewWindow};

/// Row identities embed the row's URL or full path behind a provider prefix
/// (`web:open-url:<url>`, `bookmark:<url>`, `everything:<path>`).
const MAX_ID_CHARS: usize = MAX_PATH_CHARS + 256;
const MAX_KEY_CHARS: usize = 32;
const MAX_QUERY_CHARS: usize = 4096;
const MAX_PATH_CHARS: usize = 32_767;
const MAX_NONCE_CHARS: usize = 128;
const MAX_COORDINATE: f64 = 1_000_000.0;
const MAX_RESULT_INDEX: u32 = 10_000;
const TOKEN_CHARS: usize = 36;

/// Context-menu actions the overlay may report back to its origin window.
const MENU_ACTIONS: &[&str] = &[
    "open",
    "openInVscode",
    "copyPath",
    "reveal",
    "revealTarget",
    "properties",
    "unpin",
    "pin",
    "launch",
    "runas",
    "focus",
    "minimize",
    "close",
    "closeAll",
    "process",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "kebab-case")]
pub enum ContextMenuKind {
    Pin,
    TaskWindow,
    TaskGroup,
    Launcher,
}

#[derive(Clone, Debug, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ContextMenuOpen {
    /// Must equal the calling window (`top-bar` or `bottom-bar`).
    pub source: String,
    pub kind: ContextMenuKind,
    pub token: String,
    pub x: f64,
    pub y: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_minimized: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub process_id: Option<u32>,
}

#[derive(Clone, Debug, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ContextMenuSelect {
    pub source: String,
    pub kind: ContextMenuKind,
    pub token: String,
    pub action: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum HoverSource {
    Gallery,
    Preview,
}

#[derive(Clone, Debug, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HoverEnter {
    pub source: HoverSource,
    /// Required for the gallery, absent for the preview.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nonce: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum HideMode {
    Schedule,
    Immediate,
}

#[derive(Clone, Debug, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HideRequest {
    pub mode: HideMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preserve_gallery: Option<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum SearchRowIntent {
    Reveal,
}

#[derive(Clone, Debug, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SearchRowIdentity {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub row_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub record_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result_index: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intent: Option<SearchRowIntent>,
}

#[derive(Clone, Debug, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SearchQueryPayload {
    pub query: String,
    /// Input counter: a safe integer, so it travels as a JS number.
    #[specta(type = specta_typescript::Number)]
    pub input_sequence: u64,
    /// A narrowed scope picked in the panel (`clipboard`); the top bar forwards it into the search request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<crate::search::contracts::SearchScopeHint>,
}

#[derive(Clone, Debug, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TerminalActivity {
    pub session_id: String,
    pub active: bool,
    pub completed: bool,
}

/// What the tray panel's pointer is doing, reported to the top bar so a hover preview can
/// stay open while the pointer is over the panel and become pinned once the panel is used.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "kebab-case")]
pub enum TrayHoverState {
    Enter,
    Leave,
    Pin,
}

#[derive(Clone, Debug, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TrayHover {
    pub state: TrayHoverState,
}

/// What the network card's pointer is doing, reported to the top bar so the card stays open while the pointer is
/// over it (there is no pin mode: a click does nothing).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "lowercase")]
pub enum NetworkCardHoverState {
    Enter,
    Leave,
}

#[derive(Clone, Debug, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NetworkCardHoverPayload {
    pub state: NetworkCardHoverState,
}

/// Every event a renderer may ask Rust to deliver to another window.
#[derive(Clone, Debug, Deserialize, specta::Type)]
#[serde(tag = "event", content = "payload", deny_unknown_fields)]
pub enum ShellRelayEvent {
    #[serde(rename = "context-menu-overlay:open")]
    ContextMenuOpen(ContextMenuOpen),
    #[serde(rename = "context-menu-overlay:select")]
    ContextMenuSelect(ContextMenuSelect),
    #[serde(rename = "task-preview:hover-enter")]
    TaskPreviewHoverEnter(HoverEnter),
    #[serde(rename = "task-preview:hide-request")]
    TaskPreviewHideRequest(HideRequest),
    /// A Ctrl+K action chosen in the panel; the top bar runs it (the panel only lists actions).
    #[serde(rename = "search-panel:action")]
    SearchPanelAction(crate::search::actions::SearchActionRequest),
    /// The top bar's answer to a `search-panel:action`, delivered to the panel that asked.
    #[serde(rename = "search-panel:action-result")]
    SearchPanelActionResult(crate::search::actions::SearchActionResultPayload),
    #[serde(rename = "search-panel:activate")]
    SearchPanelActivate(SearchRowIdentity),
    #[serde(rename = "search-panel:select")]
    SearchPanelSelect(SearchRowIdentity),
    #[serde(rename = "search-panel:key")]
    SearchPanelKey(String),
    #[serde(rename = "search-panel:interaction")]
    SearchPanelInteraction,
    #[serde(rename = "search-panel:pin-folder")]
    SearchPanelPinFolder(String),
    #[serde(rename = "search-panel:query")]
    SearchPanelQuery(SearchQueryPayload),
    #[serde(rename = "terminal-panel:activity")]
    TerminalPanelActivity(TerminalActivity),
    #[serde(rename = "tray-panel:hover")]
    TrayPanelHover(TrayHover),
    #[serde(rename = "network-card:hover")]
    NetworkCardHover(NetworkCardHoverPayload),
}

#[derive(Clone, Debug)]
struct ActiveMenu {
    token: String,
    source: &'static str,
}

/// The overlay session the relay last accepted: a `select` must name the token of the
/// menu that is currently open and is delivered to the window that opened it.
#[derive(Default)]
pub struct RelayState {
    active_menu: Mutex<Option<ActiveMenu>>,
}

/// One validated delivery: event name, fixed target labels, JSON payload.
#[derive(Debug, PartialEq)]
pub struct Delivery {
    pub event: &'static str,
    pub targets: &'static [&'static str],
    pub payload: serde_json::Value,
}

fn require_source(caller: &str, allowed: &[&str], event: &str) -> Result<(), IpcError> {
    if allowed.contains(&caller) {
        Ok(())
    } else {
        Err(IpcError::unauthorized(format!(
            "Window {caller} may not relay {event}"
        )))
    }
}

fn bounded(value: &str, max: usize, what: &str) -> Result<(), IpcError> {
    if value.chars().count() > max {
        Err(IpcError::invalid(format!("{what} is too long")))
    } else {
        Ok(())
    }
}

fn row_identity(row: &SearchRowIdentity, allow_intent: bool) -> Result<(), IpcError> {
    if row.id.is_empty() {
        return Err(IpcError::invalid("Search row id is required"));
    }
    bounded(&row.id, MAX_ID_CHARS, "Search row id")?;
    for key in [&row.row_key, &row.record_key].into_iter().flatten() {
        bounded(key, MAX_ID_CHARS, "Search row key")?;
    }
    if row
        .result_index
        .is_some_and(|index| index > MAX_RESULT_INDEX)
    {
        return Err(IpcError::invalid("Search result index is out of range"));
    }
    if !allow_intent && row.intent.is_some() {
        return Err(IpcError::invalid("Search selection carries no intent"));
    }
    Ok(())
}

fn menu_source(label: &str) -> Option<&'static str> {
    match label {
        TOP_BAR => Some(TOP_BAR),
        BOTTOM_BAR => Some(BOTTOM_BAR),
        _ => None,
    }
}

fn to_json<T: Serialize>(value: &T) -> Result<serde_json::Value, IpcError> {
    serde_json::to_value(value).map_err(|_| IpcError::invalid("Payload is not serializable"))
}

/// Validates `event` for `caller` and resolves its fixed targets. Pure apart from the
/// menu-session state, so every rule is unit-testable without a window.
pub fn route(
    caller: &str,
    event: ShellRelayEvent,
    state: &RelayState,
) -> Result<Delivery, IpcError> {
    use crate::contracts::events as names;
    match event {
        ShellRelayEvent::ContextMenuOpen(open) => {
            require_source(
                caller,
                &[TOP_BAR, BOTTOM_BAR],
                names::CONTEXT_MENU_OVERLAY_OPEN,
            )?;
            let source =
                menu_source(caller).ok_or_else(|| IpcError::unauthorized("Unknown menu source"))?;
            if open.source != caller {
                return Err(IpcError::unauthorized(
                    "Menu source must be the calling window",
                ));
            }
            let kind_ok = match open.kind {
                ContextMenuKind::Pin => caller == TOP_BAR,
                ContextMenuKind::TaskWindow
                | ContextMenuKind::TaskGroup
                | ContextMenuKind::Launcher => caller == BOTTOM_BAR,
            };
            if !kind_ok {
                return Err(IpcError::unauthorized(
                    "Menu kind is not allowed for this window",
                ));
            }
            if open.token.len() != TOKEN_CHARS
                || !open
                    .token
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit() || byte == b'-')
            {
                return Err(IpcError::invalid("Menu token is malformed"));
            }
            if !open.x.is_finite()
                || !open.y.is_finite()
                || open.x.abs() > MAX_COORDINATE
                || open.y.abs() > MAX_COORDINATE
            {
                return Err(IpcError::invalid("Menu position is out of range"));
            }
            let mut active = state
                .active_menu
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            *active = Some(ActiveMenu {
                token: open.token.clone(),
                source,
            });
            Ok(Delivery {
                event: names::CONTEXT_MENU_OVERLAY_OPEN,
                targets: &[CONTEXT_MENU_OVERLAY],
                payload: to_json(&open)?,
            })
        }
        ShellRelayEvent::ContextMenuSelect(select) => {
            require_source(
                caller,
                &[CONTEXT_MENU_OVERLAY],
                names::CONTEXT_MENU_OVERLAY_SELECT,
            )?;
            if !MENU_ACTIONS.contains(&select.action.as_str()) {
                return Err(IpcError::invalid("Menu action is not recognized"));
            }
            let mut active = state
                .active_menu
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let origin = match active.as_ref() {
                Some(menu) if menu.token == select.token && menu.source == select.source => {
                    menu.source
                }
                _ => return Err(IpcError::stale("Menu selection is for a closed menu")),
            };
            *active = None;
            let targets: &'static [&'static str] = if origin == TOP_BAR {
                &[TOP_BAR]
            } else {
                &[BOTTOM_BAR]
            };
            Ok(Delivery {
                event: names::CONTEXT_MENU_OVERLAY_SELECT,
                targets,
                payload: to_json(&select)?,
            })
        }
        ShellRelayEvent::TaskPreviewHoverEnter(hover) => {
            require_source(
                caller,
                &[TASK_GALLERY, TASK_PREVIEW],
                names::TASK_PREVIEW_HOVER_ENTER,
            )?;
            match (hover.source, caller) {
                (HoverSource::Gallery, TASK_GALLERY) => {
                    let nonce = hover
                        .nonce
                        .as_deref()
                        .ok_or_else(|| IpcError::invalid("Gallery hover needs a nonce"))?;
                    if nonce.is_empty() {
                        return Err(IpcError::invalid("Gallery hover needs a nonce"));
                    }
                    bounded(nonce, MAX_NONCE_CHARS, "Hover nonce")?;
                }
                (HoverSource::Preview, TASK_PREVIEW) => {
                    if hover.nonce.is_some() {
                        return Err(IpcError::invalid("Preview hover carries no nonce"));
                    }
                }
                _ => {
                    return Err(IpcError::unauthorized(
                        "Hover source must match the calling window",
                    ))
                }
            }
            Ok(Delivery {
                event: names::TASK_PREVIEW_HOVER_ENTER,
                targets: &[BOTTOM_BAR],
                payload: to_json(&hover)?,
            })
        }
        ShellRelayEvent::TaskPreviewHideRequest(request) => {
            require_source(caller, &[TASK_PREVIEW], names::TASK_PREVIEW_HIDE_REQUEST)?;
            Ok(Delivery {
                event: names::TASK_PREVIEW_HIDE_REQUEST,
                targets: &[BOTTOM_BAR, TASK_GALLERY],
                payload: to_json(&request)?,
            })
        }
        ShellRelayEvent::SearchPanelAction(request) => {
            require_source(caller, &[SEARCH_PANEL], names::SEARCH_PANEL_ACTION)?;
            if request.request_id.is_empty() || request.request_id.chars().count() > 64 {
                return Err(IpcError::invalid("Action request id is invalid"));
            }
            bounded(&request.result_id, MAX_ID_CHARS, "Search row id")?;
            bounded(&request.record_key, MAX_ID_CHARS, "Search row key")?;
            if let Some(token) = &request.confirmation_token {
                bounded(token, 64, "Confirmation token")?;
            }
            Ok(Delivery {
                event: names::SEARCH_PANEL_ACTION,
                targets: &[TOP_BAR],
                payload: to_json(&request)?,
            })
        }
        ShellRelayEvent::SearchPanelActionResult(result) => {
            require_source(caller, &[TOP_BAR], names::SEARCH_PANEL_ACTION_RESULT)?;
            if result.request_id.is_empty() || result.request_id.chars().count() > 64 {
                return Err(IpcError::invalid("Action request id is invalid"));
            }
            Ok(Delivery {
                event: names::SEARCH_PANEL_ACTION_RESULT,
                targets: &[SEARCH_PANEL],
                payload: to_json(&result)?,
            })
        }
        ShellRelayEvent::SearchPanelActivate(row) => {
            require_source(caller, &[SEARCH_PANEL], names::SEARCH_PANEL_ACTIVATE)?;
            row_identity(&row, true)?;
            Ok(Delivery {
                event: names::SEARCH_PANEL_ACTIVATE,
                targets: &[TOP_BAR],
                payload: to_json(&row)?,
            })
        }
        ShellRelayEvent::SearchPanelSelect(row) => {
            require_source(caller, &[SEARCH_PANEL], names::SEARCH_PANEL_SELECT)?;
            row_identity(&row, false)?;
            Ok(Delivery {
                event: names::SEARCH_PANEL_SELECT,
                targets: &[TOP_BAR],
                payload: to_json(&row)?,
            })
        }
        ShellRelayEvent::SearchPanelKey(key) => {
            require_source(caller, &[SEARCH_PANEL], names::SEARCH_PANEL_KEY)?;
            if key.is_empty() {
                return Err(IpcError::invalid("Key is required"));
            }
            bounded(&key, MAX_KEY_CHARS, "Key")?;
            Ok(Delivery {
                event: names::SEARCH_PANEL_KEY,
                targets: &[TOP_BAR],
                payload: to_json(&key)?,
            })
        }
        ShellRelayEvent::SearchPanelInteraction => {
            require_source(caller, &[SEARCH_PANEL], names::SEARCH_PANEL_INTERACTION)?;
            Ok(Delivery {
                event: names::SEARCH_PANEL_INTERACTION,
                targets: &[TOP_BAR],
                payload: serde_json::Value::Null,
            })
        }
        ShellRelayEvent::SearchPanelPinFolder(path) => {
            require_source(caller, &[SEARCH_PANEL], names::SEARCH_PANEL_PIN_FOLDER)?;
            if path.is_empty() || path.contains('\0') {
                return Err(IpcError::invalid("Folder path is invalid"));
            }
            bounded(&path, MAX_PATH_CHARS, "Folder path")?;
            Ok(Delivery {
                event: names::SEARCH_PANEL_PIN_FOLDER,
                targets: &[TOP_BAR],
                payload: to_json(&path)?,
            })
        }
        ShellRelayEvent::SearchPanelQuery(query) => {
            require_source(caller, &[SEARCH_PANEL], names::SEARCH_PANEL_QUERY)?;
            bounded(&query.query, MAX_QUERY_CHARS, "Search query")?;
            Ok(Delivery {
                event: names::SEARCH_PANEL_QUERY,
                targets: &[TOP_BAR],
                payload: to_json(&query)?,
            })
        }
        ShellRelayEvent::TerminalPanelActivity(activity) => {
            require_source(caller, &[TERMINAL_PANEL], names::TERMINAL_PANEL_ACTIVITY)?;
            crate::stack_popup::terminal::validate_stack_terminal_session_id(&activity.session_id)
                .map_err(IpcError::invalid)?;
            Ok(Delivery {
                event: names::TERMINAL_PANEL_ACTIVITY,
                targets: &[TOP_BAR],
                payload: to_json(&activity)?,
            })
        }
        ShellRelayEvent::TrayPanelHover(hover) => {
            require_source(caller, &[TRAY_PANEL], names::TRAY_PANEL_HOVER)?;
            Ok(Delivery {
                event: names::TRAY_PANEL_HOVER,
                targets: &[TOP_BAR],
                payload: to_json(&hover)?,
            })
        }
        ShellRelayEvent::NetworkCardHover(hover) => {
            require_source(caller, &[NETWORK_CARD], names::NETWORK_CARD_HOVER)?;
            Ok(Delivery {
                event: names::NETWORK_CARD_HOVER,
                targets: &[TOP_BAR],
                payload: to_json(&hover)?,
            })
        }
    }
}

#[tauri::command]
#[specta::specta]
pub fn relay_shell_event(
    window: WebviewWindow,
    app_handle: AppHandle,
    state: State<'_, RelayState>,
    event: ShellRelayEvent,
) -> Result<(), IpcError> {
    super::policy::authorize(&window, "relay_shell_event")?;
    let delivery = route(window.label(), event, &state)?;
    for target in delivery.targets {
        emit::to_label(
            &app_handle,
            target,
            delivery.event,
            delivery.payload.clone(),
        )
        .map_err(|error| {
            IpcError::unavailable(format!("Failed to deliver {}: {error}", delivery.event))
        })?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contracts::events as names;

    fn token() -> String {
        "123e4567-e89b-12d3-a456-426614174000".to_string()
    }

    fn open_from(source: &str, kind: ContextMenuKind) -> ShellRelayEvent {
        ShellRelayEvent::ContextMenuOpen(ContextMenuOpen {
            source: source.into(),
            kind,
            token: token(),
            x: 10.0,
            y: 20.0,
            is_minimized: None,
            process_id: None,
        })
    }

    fn select_for(source: &str, action: &str) -> ShellRelayEvent {
        ShellRelayEvent::ContextMenuSelect(ContextMenuSelect {
            source: source.into(),
            kind: ContextMenuKind::Pin,
            token: token(),
            action: action.into(),
        })
    }

    #[test]
    fn menu_open_then_select_round_trips_to_the_origin_only() {
        let state = RelayState::default();
        let open = route(TOP_BAR, open_from(TOP_BAR, ContextMenuKind::Pin), &state).expect("open");
        assert_eq!(open.targets, &[CONTEXT_MENU_OVERLAY]);
        assert_eq!(open.event, names::CONTEXT_MENU_OVERLAY_OPEN);
        let select =
            route(CONTEXT_MENU_OVERLAY, select_for(TOP_BAR, "unpin"), &state).expect("select");
        assert_eq!(select.targets, &[TOP_BAR]);
        // One selection per open: a replay is stale.
        let replay =
            route(CONTEXT_MENU_OVERLAY, select_for(TOP_BAR, "unpin"), &state).expect_err("replay");
        assert_eq!(replay.code, super::super::IpcErrorCode::Stale);
    }

    #[test]
    fn spoofed_sources_and_kinds_are_rejected() {
        let state = RelayState::default();
        let spoof = route(BOTTOM_BAR, open_from(TOP_BAR, ContextMenuKind::Pin), &state)
            .expect_err("source mismatch");
        assert_eq!(spoof.code, super::super::IpcErrorCode::Unauthorized);
        assert!(route(
            TOP_BAR,
            open_from(TOP_BAR, ContextMenuKind::TaskWindow),
            &state
        )
        .is_err());
        assert!(route(
            "search-panel",
            open_from("search-panel", ContextMenuKind::Pin),
            &state
        )
        .is_err());
        // Only the overlay may report a selection, and only for the open menu.
        assert!(route(TOP_BAR, select_for(TOP_BAR, "unpin"), &state).is_err());
        route(TOP_BAR, open_from(TOP_BAR, ContextMenuKind::Pin), &state).expect("open");
        let wrong_source = route(
            CONTEXT_MENU_OVERLAY,
            select_for(BOTTOM_BAR, "unpin"),
            &state,
        )
        .expect_err("target must be the recorded origin");
        assert_eq!(wrong_source.code, super::super::IpcErrorCode::Stale);
        assert!(route(
            CONTEXT_MENU_OVERLAY,
            select_for(TOP_BAR, "format-disk"),
            &state
        )
        .is_err());
    }

    #[test]
    fn menu_open_payload_bounds() {
        let state = RelayState::default();
        let mut bad_token = ContextMenuOpen {
            source: TOP_BAR.into(),
            kind: ContextMenuKind::Pin,
            token: "short".into(),
            x: 0.0,
            y: 0.0,
            is_minimized: None,
            process_id: None,
        };
        assert!(route(
            TOP_BAR,
            ShellRelayEvent::ContextMenuOpen(bad_token.clone()),
            &state
        )
        .is_err());
        bad_token.token = token();
        bad_token.x = f64::NAN;
        assert!(route(
            TOP_BAR,
            ShellRelayEvent::ContextMenuOpen(bad_token.clone()),
            &state
        )
        .is_err());
        bad_token.x = 2.0e9;
        assert!(route(TOP_BAR, ShellRelayEvent::ContextMenuOpen(bad_token), &state).is_err());
    }

    #[test]
    fn taskbar_and_preview_events_have_fixed_targets() {
        let state = RelayState::default();
        let hide = route(
            TASK_PREVIEW,
            ShellRelayEvent::TaskPreviewHideRequest(HideRequest {
                mode: HideMode::Schedule,
                preserve_gallery: Some(true),
            }),
            &state,
        )
        .expect("hide request");
        assert_eq!(hide.targets, &[BOTTOM_BAR, TASK_GALLERY]);
        assert!(route(
            TASK_GALLERY,
            ShellRelayEvent::TaskPreviewHideRequest(HideRequest {
                mode: HideMode::Immediate,
                preserve_gallery: None
            }),
            &state
        )
        .is_err());
        let gallery = ShellRelayEvent::TaskPreviewHoverEnter(HoverEnter {
            source: HoverSource::Gallery,
            nonce: Some("n1".into()),
        });
        assert!(route(TASK_GALLERY, gallery.clone(), &state).is_ok());
        assert!(route(TASK_PREVIEW, gallery, &state).is_err());
        let no_nonce = ShellRelayEvent::TaskPreviewHoverEnter(HoverEnter {
            source: HoverSource::Gallery,
            nonce: None,
        });
        assert!(route(TASK_GALLERY, no_nonce, &state).is_err());
        let preview = ShellRelayEvent::TaskPreviewHoverEnter(HoverEnter {
            source: HoverSource::Preview,
            nonce: None,
        });
        assert!(route(TASK_PREVIEW, preview, &state).is_ok());
        let long_nonce = ShellRelayEvent::TaskPreviewHoverEnter(HoverEnter {
            source: HoverSource::Gallery,
            nonce: Some("x".repeat(MAX_NONCE_CHARS + 1)),
        });
        assert!(route(TASK_GALLERY, long_nonce, &state).is_err());
    }

    #[test]
    fn tray_hover_parses_and_routes_from_the_tray_panel_to_the_top_bar() {
        let state = RelayState::default();
        let event: ShellRelayEvent = serde_json::from_value(
            serde_json::json!({ "event": "tray-panel:hover", "payload": { "state": "pin" } }),
        )
        .expect("parses");
        let delivery = route(TRAY_PANEL, event.clone(), &state).expect("routes");
        assert_eq!(delivery.event, names::TRAY_PANEL_HOVER);
        assert_eq!(delivery.targets, &[TOP_BAR]);
        assert_eq!(delivery.payload, serde_json::json!({ "state": "pin" }));
        for sender in [
            TOP_BAR,
            BOTTOM_BAR,
            SEARCH_PANEL,
            TASK_PREVIEW,
            TERMINAL_PANEL,
        ] {
            assert!(route(sender, event.clone(), &state).is_err(), "{sender}");
        }
    }

    #[test]
    fn tray_hover_rejects_unknown_states_and_fields() {
        for payload in [
            serde_json::json!({ "state": "bogus" }),
            serde_json::json!({}),
            serde_json::json!({ "state": "enter", "extra": 1 }),
        ] {
            let parsed = serde_json::from_value::<ShellRelayEvent>(
                serde_json::json!({ "event": "tray-panel:hover", "payload": payload }),
            );
            assert!(parsed.is_err());
        }
    }

    #[test]
    fn search_events_only_from_the_search_panel_to_the_top_bar() {
        let state = RelayState::default();
        let row = SearchRowIdentity {
            id: "app:1".into(),
            row_key: None,
            record_key: Some("rk".into()),
            result_index: Some(3),
            intent: Some(SearchRowIntent::Reveal),
        };
        let activate = route(
            SEARCH_PANEL,
            ShellRelayEvent::SearchPanelActivate(row.clone()),
            &state,
        )
        .expect("activate");
        assert_eq!(activate.targets, &[TOP_BAR]);
        // A web row's identity carries the longest URL the product opens.
        let long_url = SearchRowIdentity {
            id: format!("web:open-url:{}", "u".repeat(2_048)),
            row_key: Some(format!("bookmark:{}", "u".repeat(2_048))),
            ..row.clone()
        };
        assert!(route(
            SEARCH_PANEL,
            ShellRelayEvent::SearchPanelActivate(long_url),
            &state
        )
        .is_ok());
        // `select` takes no intent.
        assert!(route(
            SEARCH_PANEL,
            ShellRelayEvent::SearchPanelSelect(row.clone()),
            &state
        )
        .is_err());
        assert!(route(TOP_BAR, ShellRelayEvent::SearchPanelActivate(row), &state).is_err());
        assert!(route(
            SEARCH_PANEL,
            ShellRelayEvent::SearchPanelKey("x".repeat(MAX_KEY_CHARS + 1)),
            &state
        )
        .is_err());
        assert!(route(
            SEARCH_PANEL,
            ShellRelayEvent::SearchPanelKey("ArrowDown".into()),
            &state
        )
        .is_ok());
        let long_query = SearchQueryPayload {
            query: "q".repeat(MAX_QUERY_CHARS + 1),
            input_sequence: 1,
            scope: None,
        };
        assert!(route(
            SEARCH_PANEL,
            ShellRelayEvent::SearchPanelQuery(long_query),
            &state
        )
        .is_err());
        assert!(route(
            SEARCH_PANEL,
            ShellRelayEvent::SearchPanelPinFolder("C:/a\0b".into()),
            &state
        )
        .is_err());
        assert!(route(
            SEARCH_PANEL,
            ShellRelayEvent::SearchPanelInteraction,
            &state
        )
        .is_ok());
        assert!(route("top-bar", ShellRelayEvent::SearchPanelInteraction, &state).is_err());
    }

    #[test]
    fn terminal_activity_validates_the_session_id_and_source() {
        let state = RelayState::default();
        let bad = TerminalActivity {
            session_id: "../../etc".into(),
            active: true,
            completed: false,
        };
        assert!(route(
            TERMINAL_PANEL,
            ShellRelayEvent::TerminalPanelActivity(bad),
            &state
        )
        .is_err());
    }

    #[test]
    fn unknown_events_and_fields_do_not_deserialize() {
        assert!(serde_json::from_value::<ShellRelayEvent>(
            serde_json::json!({"event": "task:started"})
        )
        .is_err());
        assert!(
            serde_json::from_value::<ShellRelayEvent>(serde_json::json!({
                "event": "search-panel:query",
                "payload": {"query": "a", "inputSequence": 1, "extra": true}
            }))
            .is_err()
        );
        // The refresh request is a command now (`request_taskbar_windows_refresh`), not a relayed event.
        assert!(serde_json::from_value::<ShellRelayEvent>(
            serde_json::json!({"event": "taskbar:refresh-windows"})
        )
        .is_err());
    }

    /// The context-menu overlay is lazy: a delivery that finds no overlay (it was torn down, or the show
    /// that builds it was overtaken by a hide) is a harmless no-op, never a relay failure.
    #[test]
    fn delivery_to_an_absent_context_menu_overlay_is_not_an_error() {
        use tauri::test::{mock_builder, mock_context, noop_assets};
        let app = mock_builder()
            .build(mock_context(noop_assets()))
            .expect("mock app");
        let state = RelayState::default();
        let delivery =
            route(TOP_BAR, open_from(TOP_BAR, ContextMenuKind::Pin), &state).expect("open");
        for target in delivery.targets {
            emit::to_label(
                app.handle(),
                target,
                delivery.event,
                delivery.payload.clone(),
            )
            .expect("an absent overlay swallows the event");
        }
    }
}
