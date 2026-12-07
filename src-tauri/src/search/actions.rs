//! Per-result actions for the Ctrl+K action panel.
//!
//! The panel only LISTS actions ([`list_search_result_actions`], search panel). Running one goes through
//! [`run_search_result_action`], which only the top bar may call: it re-resolves the row by id, record key
//! and search sequence in the registry Rust filled when it built the rows, plans the action from the
//! row's own typed payload, revalidates a window's handle, process id and start time, demands a second
//! step for destructive actions, and then uses the existing entry points. The renderer never supplies a
//! path, URL, window handle or clipboard text.

use crate::ipc::IpcError;
use crate::search::contracts::{SearchResult, SearchResultAction};
use crate::window_snap::SnapAction;
use serde::{Deserialize, Serialize};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub(crate) const MAX_REGISTERED_RESULTS: usize = 200;
pub(crate) const CONFIRMATION_TTL: Duration = Duration::from_secs(10);
const MAX_REQUEST_ID_CHARS: usize = 64;
const MAX_TOKEN_CHARS: usize = 64;
const MAX_KEY_CHARS: usize = 32_767 + 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub(crate) enum ResultActionId {
    Open,
    OpenFileLocation,
    CopyPath,
    CopyName,
    RunAsAdministrator,
    PinFolder,
    OpenInTerminal,
    OpenInStack,
    Focus,
    Minimize,
    Maximize,
    Restore,
    Center,
    SnapLeft,
    SnapRight,
    SnapTop,
    SnapBottom,
    SnapTopLeft,
    SnapTopRight,
    SnapBottomLeft,
    SnapBottomRight,
    SnapLeftThird,
    SnapCenterThird,
    SnapRightThird,
    SnapLeftTwoThirds,
    SnapRightTwoThirds,
    RequestClose,
    Run,
    OpenInPanel,
    CopyLabel,
    CopyResult,
    CopyExpression,
    CopyUrl,
    Copy,
    PasteToPreviousWindow,
    Delete,
}

impl ResultActionId {
    /// The geometry action behind a snap, center, maximize or restore id.
    pub(crate) fn snap_action(self) -> Option<SnapAction> {
        Some(match self {
            Self::SnapLeft => SnapAction::Left,
            Self::SnapRight => SnapAction::Right,
            Self::SnapTop => SnapAction::Top,
            Self::SnapBottom => SnapAction::Bottom,
            Self::SnapTopLeft => SnapAction::TopLeft,
            Self::SnapTopRight => SnapAction::TopRight,
            Self::SnapBottomLeft => SnapAction::BottomLeft,
            Self::SnapBottomRight => SnapAction::BottomRight,
            Self::SnapLeftThird => SnapAction::LeftThird,
            Self::SnapCenterThird => SnapAction::CenterThird,
            Self::SnapRightThird => SnapAction::RightThird,
            Self::SnapLeftTwoThirds => SnapAction::LeftTwoThirds,
            Self::SnapRightTwoThirds => SnapAction::RightTwoThirds,
            Self::Maximize => SnapAction::Maximize,
            Self::Restore => SnapAction::Restore,
            Self::Center => SnapAction::Center,
            _ => return None,
        })
    }

    fn label(self) -> &'static str {
        match self {
            Self::Open => "Open",
            Self::OpenFileLocation => "Open file location",
            Self::CopyPath => "Copy path",
            Self::CopyName => "Copy name",
            Self::RunAsAdministrator => "Run as administrator",
            Self::PinFolder => "Pin folder",
            Self::OpenInTerminal => "Open in terminal",
            Self::OpenInStack => "Open in Stack",
            Self::Focus => "Focus",
            Self::Minimize => "Minimize",
            Self::Maximize => "Maximize",
            Self::Restore => "Restore",
            Self::Center => "Center",
            Self::SnapLeft => "Snap left",
            Self::SnapRight => "Snap right",
            Self::SnapTop => "Snap top",
            Self::SnapBottom => "Snap bottom",
            Self::SnapTopLeft => "Snap top left",
            Self::SnapTopRight => "Snap top right",
            Self::SnapBottomLeft => "Snap bottom left",
            Self::SnapBottomRight => "Snap bottom right",
            Self::SnapLeftThird => "Snap left third",
            Self::SnapCenterThird => "Snap center third",
            Self::SnapRightThird => "Snap right third",
            Self::SnapLeftTwoThirds => "Snap left two thirds",
            Self::SnapRightTwoThirds => "Snap right two thirds",
            Self::RequestClose => "Close window",
            Self::Run => "Run",
            Self::OpenInPanel => "Open in panel",
            Self::CopyLabel => "Copy label",
            Self::CopyResult => "Copy result",
            Self::CopyExpression => "Copy expression",
            Self::CopyUrl => "Copy URL",
            Self::Copy => "Copy",
            Self::PasteToPreviousWindow => "Paste to previous window",
            Self::Delete => "Delete",
        }
    }

    fn is_danger(self) -> bool {
        matches!(self, Self::RequestClose | Self::Delete)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ResultActionDescriptor {
    pub id: ResultActionId,
    pub label: String,
    pub shortcut_hint: Option<String>,
    pub danger: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ActionContext {
    pub has_previous_window: bool,
}

/// Window handle and its owner process, captured when the row is built and revalidated at activation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct WindowIdentity {
    pub hwnd: isize,
    pub process_id: u32,
    pub creation_time: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct WindowTarget {
    pub hwnd: isize,
    pub identity: WindowIdentity,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RegisteredResult {
    pub result: SearchResult,
    pub window_identity: Option<WindowIdentity>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RegisteredSearch {
    pub sequence: u64,
    pub query: String,
    pub results: Vec<RegisteredResult>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ResolveError {
    Gone,
    StaleSequence,
    RecordKeyMismatch,
}

/// The rows of the latest search, as Rust built them. Activation resolves against this, never against
/// anything the renderer says about a row.
#[derive(Debug, Default, Clone)]
pub(crate) struct ResultRegistry {
    sequence: Option<u64>,
    query: String,
    results: Vec<RegisteredResult>,
}

impl ResultRegistry {
    pub(crate) const fn new() -> Self {
        Self {
            sequence: None,
            query: String::new(),
            results: Vec::new(),
        }
    }

    /// An older sequence never replaces a newer one; the same sequence replaces (interim becomes final).
    pub(crate) fn record(&mut self, mut search: RegisteredSearch) -> bool {
        if self.sequence.is_some_and(|held| search.sequence < held) {
            return false;
        }
        search.results.truncate(MAX_REGISTERED_RESULTS);
        self.sequence = Some(search.sequence);
        self.query = search.query;
        self.results = search.results;
        true
    }

    pub(crate) fn resolve(
        &self,
        id: &str,
        record_key: &str,
        sequence: u64,
    ) -> Result<&RegisteredResult, ResolveError> {
        let held = self.sequence.ok_or(ResolveError::Gone)?;
        if held != sequence {
            return Err(ResolveError::StaleSequence);
        }
        let mut known = false;
        for row in self.results.iter().filter(|row| row.result.id == id) {
            known = true;
            if row.result.record_key == record_key {
                return Ok(row);
            }
        }
        Err(if known {
            ResolveError::RecordKeyMismatch
        } else {
            ResolveError::Gone
        })
    }

    pub(crate) fn query(&self) -> &str {
        &self.query
    }

    /// The same search without its clipboard rows: what may outlive the panel for a moment.
    fn without_clipboard(mut self) -> Self {
        self.results
            .retain(|row| !matches!(row.result.action, SearchResultAction::ClipboardEntry { .. }));
        self
    }

    pub(crate) fn clear(&mut self) {
        self.sequence = None;
        self.query.clear();
        self.results.clear();
    }
}

/// One outstanding confirmation, bound to a row and an action, single use, short lived.
///
/// What this guards: an ACCIDENT. A destructive action (ask a window to close, delete a history entry)
/// never runs from a single keypress, and a token cannot be replayed against another row, another action
/// or after it expires. It is not a security boundary against the renderer: the renderer is the one that
/// asks for the token and the one that sends it back, so code running in it could do both. The boundary
/// against a hostile renderer is that Rust re-resolves the row, re-plans the action and revalidates the
/// target before anything runs.
#[derive(Debug, Default)]
pub(crate) struct ConfirmationGate {
    outstanding: Option<Outstanding>,
}

#[derive(Debug)]
struct Outstanding {
    token: String,
    result_id: String,
    record_key: String,
    action: ResultActionId,
    issued_at: Instant,
}

/// 128 bits from the operating system's cryptographic generator, as lowercase hex. `None` when the system
/// refuses: no weaker source stands in, the confirmation simply cannot be issued.
#[cfg(windows)]
fn os_random_token() -> Option<String> {
    #[link(name = "bcrypt")]
    unsafe extern "system" {
        fn BCryptGenRandom(
            algorithm: *mut std::ffi::c_void,
            buffer: *mut u8,
            len: u32,
            flags: u32,
        ) -> i32;
    }
    const USE_SYSTEM_PREFERRED_RNG: u32 = 2;
    let mut bytes = [0_u8; 16];
    // SAFETY: the buffer is a 16-byte array and the length passed is its size; a null algorithm handle
    // with the system-preferred flag needs no caller-supplied provider.
    let status = unsafe {
        BCryptGenRandom(
            std::ptr::null_mut(),
            bytes.as_mut_ptr(),
            bytes.len() as u32,
            USE_SYSTEM_PREFERRED_RNG,
        )
    };
    (status >= 0).then(|| bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

#[cfg(not(windows))]
fn os_random_token() -> Option<String> {
    None
}

impl ConfirmationGate {
    pub(crate) const fn new() -> Self {
        Self { outstanding: None }
    }

    /// A new token replaces the previous one. Empty when the operating system's random generator failed:
    /// nothing is held then and no token can match.
    pub(crate) fn issue(
        &mut self,
        result_id: &str,
        record_key: &str,
        action: ResultActionId,
        now: Instant,
    ) -> String {
        let Some(token) = os_random_token() else {
            self.outstanding = None;
            return String::new();
        };
        self.outstanding = Some(Outstanding {
            token: token.clone(),
            result_id: result_id.to_string(),
            record_key: record_key.to_string(),
            action,
            issued_at: now,
        });
        token
    }

    /// Succeeds once, for the exact row and action, before the token expires. A matching token with the
    /// wrong binding is burned too, so a replayed token cannot be retried against another row.
    pub(crate) fn consume(
        &mut self,
        token: &str,
        result_id: &str,
        record_key: &str,
        action: ResultActionId,
        now: Instant,
    ) -> bool {
        if token.is_empty()
            || self
                .outstanding
                .as_ref()
                .is_none_or(|held| held.token != token)
        {
            return false;
        }
        let Some(held) = self.outstanding.take() else {
            return false;
        };
        now.saturating_duration_since(held.issued_at) <= CONFIRMATION_TTL
            && held.result_id == result_id
            && held.record_key == record_key
            && held.action == action
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ActionPlan {
    OpenPath(String),
    RevealInExplorer(String),
    RunElevated(String),
    CopyText(String),
    PinFolder(String),
    OpenInTerminal(String),
    OpenInStack(String),
    FocusWindow(WindowTarget),
    MinimizeWindow(WindowTarget),
    MaximizeWindow(WindowTarget),
    RestoreWindow(WindowTarget),
    SnapWindow {
        target: WindowTarget,
        action: SnapAction,
    },
    RequestCloseWindow(WindowTarget),
    RunQuickCommand(String),
    RevealQuickCommand(String),
    RunBuiltinCommand(String),
    OpenUrl(String),
    OpenSetting(String),
    RunControlPanel(Vec<String>),
    ClipboardCopy(String),
    ClipboardPaste(String),
    ClipboardDelete(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PlanRefusal {
    NotOffered,
    IdentityMissing,
    UnsafeUrl,
    EmptyPath,
}

const WINDOW_ACTIONS: [ResultActionId; 12] = [
    ResultActionId::Focus,
    ResultActionId::Minimize,
    ResultActionId::Maximize,
    ResultActionId::Restore,
    ResultActionId::SnapLeft,
    ResultActionId::SnapRight,
    ResultActionId::SnapTopLeft,
    ResultActionId::SnapTopRight,
    ResultActionId::SnapBottomLeft,
    ResultActionId::SnapBottomRight,
    ResultActionId::Center,
    ResultActionId::RequestClose,
];

fn offered_ids(result: &SearchResult, ctx: &ActionContext) -> Vec<ResultActionId> {
    use ResultActionId::*;
    match &result.action {
        // Store/MSIX rows launch through `shell:AppsFolder\<AUMID>`: no file to reveal, copy, or elevate.
        SearchResultAction::OpenApp { path }
            if crate::search::providers::apps_folder::is_apps_folder_path(path) =>
        {
            vec![Open, CopyName]
        }
        SearchResultAction::OpenApp { .. } => {
            vec![
                Open,
                RunAsAdministrator,
                OpenFileLocation,
                CopyPath,
                CopyName,
            ]
        }
        SearchResultAction::OpenFolder { .. } => {
            vec![
                Open,
                OpenInTerminal,
                OpenInStack,
                PinFolder,
                CopyPath,
                CopyName,
            ]
        }
        SearchResultAction::OpenFile { .. } => vec![Open, OpenFileLocation, CopyPath, CopyName],
        SearchResultAction::FocusWindow { .. } => WINDOW_ACTIONS.to_vec(),
        SearchResultAction::RunCommand { command_id } if command_id.starts_with("quick:") => {
            vec![Run, OpenInPanel, CopyLabel]
        }
        SearchResultAction::RunCommand { .. } => vec![Run, CopyLabel],
        SearchResultAction::CopyText { .. } => vec![CopyResult, CopyExpression],
        SearchResultAction::OpenWebUrl { .. } | SearchResultAction::OpenBookmark { .. } => {
            vec![Open, CopyUrl]
        }
        SearchResultAction::OpenSetting { .. } | SearchResultAction::RunControlPanel { .. } => {
            vec![Open, CopyName]
        }
        SearchResultAction::ClipboardEntry { .. } if ctx.has_previous_window => {
            vec![Copy, PasteToPreviousWindow, Delete]
        }
        SearchResultAction::ClipboardEntry { .. } => vec![Copy, Delete],
        SearchResultAction::WindowSnap { .. } => vec![Run],
    }
}

/// The actions offered for `result`, in display order; the first is what Enter does.
pub(crate) fn actions_for(
    result: &SearchResult,
    ctx: &ActionContext,
) -> Vec<ResultActionDescriptor> {
    offered_ids(result, ctx)
        .into_iter()
        .enumerate()
        .map(|(index, id)| ResultActionDescriptor {
            id,
            label: id.label().to_string(),
            shortcut_hint: (index == 0).then(|| "Enter".to_string()),
            danger: id.is_danger(),
        })
        .collect()
}

fn non_empty_path(path: &str) -> Result<String, PlanRefusal> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        Err(PlanRefusal::EmptyPath)
    } else {
        Ok(trimmed.to_string())
    }
}

/// The path the row opens: its action payload, else the row's own path.
fn row_path(result: &SearchResult) -> Result<String, PlanRefusal> {
    match &result.action {
        SearchResultAction::OpenApp { path }
        | SearchResultAction::OpenFile { path }
        | SearchResultAction::OpenFolder { path } => non_empty_path(path),
        _ => non_empty_path(result.path.as_deref().unwrap_or_default()),
    }
}

fn row_url(result: &SearchResult) -> Result<String, PlanRefusal> {
    match &result.action {
        SearchResultAction::OpenWebUrl { url } | SearchResultAction::OpenBookmark { url } => {
            crate::search::providers::web::validate_search_open_url(url)
                .map_err(|_| PlanRefusal::UnsafeUrl)
        }
        _ => Err(PlanRefusal::NotOffered),
    }
}

fn last_component(path: &str) -> Option<String> {
    path.trim_end_matches(['\\', '/'])
        .rsplit(['\\', '/'])
        .next()
        .filter(|name| !name.is_empty() && !name.ends_with(':'))
        .map(str::to_string)
}

fn copy_name(result: &SearchResult) -> String {
    match &result.action {
        SearchResultAction::OpenFile { path } | SearchResultAction::OpenFolder { path } => {
            last_component(path).unwrap_or_else(|| result.title.clone())
        }
        _ => result.title.clone(),
    }
}

fn window_target(item: &RegisteredResult) -> Result<WindowTarget, PlanRefusal> {
    item.window_identity
        .map(|identity| WindowTarget {
            hwnd: identity.hwnd,
            identity,
        })
        .ok_or(PlanRefusal::IdentityMissing)
}

fn quick_command_id(result: &SearchResult) -> Option<String> {
    match &result.action {
        SearchResultAction::RunCommand { command_id } => {
            command_id.strip_prefix("quick:").map(str::to_string)
        }
        _ => None,
    }
}

/// Turns one offered action on one registered row into exactly what will run. Pure.
pub(crate) fn plan_action(
    item: &RegisteredResult,
    query: &str,
    action: ResultActionId,
    ctx: &ActionContext,
) -> Result<ActionPlan, PlanRefusal> {
    use ResultActionId::*;
    if !offered_ids(&item.result, ctx).contains(&action) {
        return Err(PlanRefusal::NotOffered);
    }
    let result = &item.result;
    Ok(match action {
        Open => match &result.action {
            SearchResultAction::OpenApp { .. }
            | SearchResultAction::OpenFile { .. }
            | SearchResultAction::OpenFolder { .. } => ActionPlan::OpenPath(row_path(result)?),
            SearchResultAction::OpenWebUrl { .. } | SearchResultAction::OpenBookmark { .. } => {
                ActionPlan::OpenUrl(row_url(result)?)
            }
            SearchResultAction::OpenSetting { uri } => ActionPlan::OpenSetting(uri.clone()),
            SearchResultAction::RunControlPanel { args, .. } => {
                ActionPlan::RunControlPanel(args.clone().unwrap_or_default())
            }
            _ => return Err(PlanRefusal::NotOffered),
        },
        OpenFileLocation => ActionPlan::RevealInExplorer(row_path(result)?),
        RunAsAdministrator => ActionPlan::RunElevated(row_path(result)?),
        PinFolder => ActionPlan::PinFolder(row_path(result)?),
        OpenInTerminal => ActionPlan::OpenInTerminal(row_path(result)?),
        OpenInStack => ActionPlan::OpenInStack(row_path(result)?),
        CopyPath => ActionPlan::CopyText(row_path(result)?),
        CopyName => ActionPlan::CopyText(copy_name(result)),
        CopyLabel => ActionPlan::CopyText(result.title.clone()),
        CopyResult => match &result.action {
            SearchResultAction::CopyText { text } => ActionPlan::CopyText(text.clone()),
            _ => return Err(PlanRefusal::NotOffered),
        },
        CopyExpression => ActionPlan::CopyText(query.trim().to_string()),
        CopyUrl => ActionPlan::CopyText(row_url(result)?),
        Focus => ActionPlan::FocusWindow(window_target(item)?),
        Minimize => ActionPlan::MinimizeWindow(window_target(item)?),
        Maximize => ActionPlan::MaximizeWindow(window_target(item)?),
        Restore => ActionPlan::RestoreWindow(window_target(item)?),
        RequestClose => ActionPlan::RequestCloseWindow(window_target(item)?),
        Center | SnapLeft | SnapRight | SnapTop | SnapBottom | SnapTopLeft | SnapTopRight
        | SnapBottomLeft | SnapBottomRight | SnapLeftThird | SnapCenterThird | SnapRightThird
        | SnapLeftTwoThirds | SnapRightTwoThirds => ActionPlan::SnapWindow {
            target: window_target(item)?,
            action: action.snap_action().ok_or(PlanRefusal::NotOffered)?,
        },
        Run => match &result.action {
            SearchResultAction::WindowSnap { action } => ActionPlan::SnapWindow {
                target: window_target(item)?,
                action: *action,
            },
            SearchResultAction::RunCommand { command_id } => match quick_command_id(result) {
                Some(id) => ActionPlan::RunQuickCommand(id),
                None => ActionPlan::RunBuiltinCommand(command_id.clone()),
            },
            _ => return Err(PlanRefusal::NotOffered),
        },
        OpenInPanel => {
            ActionPlan::RevealQuickCommand(quick_command_id(result).ok_or(PlanRefusal::NotOffered)?)
        }
        Copy | PasteToPreviousWindow | Delete => {
            let SearchResultAction::ClipboardEntry { entry_id } = &result.action else {
                return Err(PlanRefusal::NotOffered);
            };
            match action {
                Copy => ActionPlan::ClipboardCopy(entry_id.clone()),
                PasteToPreviousWindow => ActionPlan::ClipboardPaste(entry_id.clone()),
                _ => ActionPlan::ClipboardDelete(entry_id.clone()),
            }
        }
    })
}

// ---- wire ---------------------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ListSearchResultActionsRequest {
    pub result_id: String,
    pub record_key: String,
    #[specta(type = specta_typescript::Number)]
    pub sequence: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct SearchActionRequest {
    /// Renderer-made, 1..=64 characters, echoed back so the panel can match the reply.
    pub request_id: String,
    pub result_id: String,
    pub record_key: String,
    #[specta(type = specta_typescript::Number)]
    pub sequence: u64,
    pub action_id: ResultActionId,
    #[serde(default)]
    pub confirmation_token: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub(crate) enum ActionRefusalCode {
    ResultGone,
    StaleSequence,
    NotOffered,
    IdentityChanged,
    WindowUnavailable,
    Elevated,
    Hung,
    OwnWindow,
    ConfirmationInvalid,
    ShuttingDown,
    Failed,
}

/// Work only the top bar's own UI can do, because it is anchored to top-bar controls.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub(crate) enum ActionFollowUp {
    /// Show the Quick Commands panel on this saved command.
    RevealQuickCommand {
        command_id: String,
        /// Open the command's inputs form: declared inputs still need a value. Absent in older payloads.
        #[serde(default)]
        focus_inputs: bool,
    },
    /// Open the Stack browser on this folder.
    OpenInStack { path: String },
    /// Run a built-in command row (`command:open-settings`, ...) the top bar owns.
    BuiltinCommand { command_id: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(
    tag = "outcome",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub(crate) enum RunSearchResultActionResponse {
    Done {
        message: Option<String>,
        close_panel: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        follow_up: Option<ActionFollowUp>,
    },
    NeedsConfirmation {
        token: String,
        prompt: String,
    },
    Refused {
        code: ActionRefusalCode,
        message: String,
    },
}

/// `search-panel:action-result`: the reply the panel matches by `requestId`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct SearchActionResultPayload {
    pub request_id: String,
    pub response: RunSearchResultActionResponse,
}

impl RunSearchResultActionResponse {
    fn refused(code: ActionRefusalCode, message: impl Into<String>) -> Self {
        Self::Refused {
            code,
            message: message.into(),
        }
    }

    fn done(message: Option<String>, close_panel: bool) -> Self {
        Self::Done {
            message,
            close_panel,
            follow_up: None,
        }
    }

    fn follow_up(follow_up: ActionFollowUp) -> Self {
        Self::Done {
            message: None,
            close_panel: false,
            follow_up: Some(follow_up),
        }
    }
}

// ---- shared state -------------------------------------------------------------------------------

static REGISTRY: Mutex<ResultRegistry> = Mutex::new(ResultRegistry::new());
static GATE: Mutex<ConfirmationGate> = Mutex::new(ConfirmationGate::new());

fn registry() -> std::sync::MutexGuard<'static, ResultRegistry> {
    REGISTRY
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn gate() -> std::sync::MutexGuard<'static, ConfirmationGate> {
    GATE.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// How long the rows of a hidden panel can still be resolved to count a default activation (the top bar sends
/// that note right as it closes the panel). Actions never resolve against them.
const ACTIVATION_GRACE: Duration = Duration::from_secs(5);

static GRACE: Mutex<Option<(Instant, ResultRegistry)>> = Mutex::new(None);

fn grace() -> std::sync::MutexGuard<'static, Option<(Instant, ResultRegistry)>> {
    GRACE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Shell exiting: nothing may be resolved against old rows afterwards.
pub(crate) fn clear_registry() {
    registry().clear();
    *grace() = None;
    *gate() = ConfirmationGate::new();
}

/// Panel hidden: actions can no longer resolve rows, but the rows (never the clipboard ones) stay for a
/// short bounded window so a just-made default activation is still counted.
pub(crate) fn retire_registry_for_hide() {
    let retired = std::mem::take(&mut *registry());
    *grace() = Some((Instant::now(), retired.without_clipboard()));
    *gate() = ConfirmationGate::new();
}

/// Records the rows of one search payload. Window rows get the identity of their window captured now;
/// window-action rows get the previous foreground window's.
pub(crate) fn register_results(sequence: u64, query: &str, rows: &[SearchResult]) {
    register_results_since(
        crate::clipboard_history::purge_epoch(),
        sequence,
        query,
        rows,
    );
}

/// `epoch` is the clipboard purge epoch the search started under: clipboard rows of a search that began
/// before a purge are dropped here, so they can never be resolved afterwards.
pub(crate) fn register_results_since(
    epoch: u64,
    sequence: u64,
    query: &str,
    rows: &[SearchResult],
) {
    // A superseded search is never shown or acted on: skip the clone and the Win32 window verification.
    if !super::search_sequence_is_latest(sequence) {
        return;
    }
    let previous = previous_window_identity();
    // One verification per live window and row text within this search.
    let mut verified: std::collections::HashMap<
        (isize, String, Option<String>),
        Option<WindowIdentity>,
    > = std::collections::HashMap::new();
    let results = rows
        .iter()
        // A clipboard row of a search that raced a purge is never registered.
        .filter(|row| match row.action {
            SearchResultAction::ClipboardEntry { .. } => {
                crate::clipboard_history::rows_current(epoch)
            }
            _ => true,
        })
        .map(|row| {
            let window_identity = match &row.action {
                // The handle came from the renderer: it only becomes an identity when the live window
                // really is what the row shows (title and program). Otherwise the row has no window actions.
                SearchResultAction::FocusWindow { window_id } => {
                    window_id.parse::<isize>().ok().and_then(|hwnd| {
                        *verified
                            .entry((hwnd, row.title.clone(), row.path.clone()))
                            .or_insert_with(|| {
                                window_identity_of(hwnd, &row.title, row.path.as_deref())
                            })
                    })
                }
                SearchResultAction::WindowSnap { .. } => previous,
                _ => None,
            };
            let mut result = row.clone();
            // The registry only resolves actions; the icon URL is display-only.
            result.icon_url = None;
            RegisteredResult {
                result,
                window_identity,
            }
        })
        .collect();
    registry().record(RegisteredSearch {
        sequence,
        query: query.to_string(),
        results,
    });
}

#[cfg(target_os = "windows")]
fn window_identity_of(hwnd: isize, title: &str, program: Option<&str>) -> Option<WindowIdentity> {
    crate::window_snap::verified_window_identity(hwnd, title, program)
}

#[cfg(not(target_os = "windows"))]
fn window_identity_of(
    _hwnd: isize,
    _title: &str,
    _program: Option<&str>,
) -> Option<WindowIdentity> {
    None
}

#[cfg(target_os = "windows")]
pub(crate) fn previous_window_identity() -> Option<WindowIdentity> {
    crate::window_snap::previous_window()
}

#[cfg(not(target_os = "windows"))]
pub(crate) fn previous_window_identity() -> Option<WindowIdentity> {
    None
}

fn current_context() -> ActionContext {
    ActionContext {
        has_previous_window: previous_window_identity().is_some(),
    }
}

fn resolve_error_response(error: ResolveError) -> RunSearchResultActionResponse {
    match error {
        ResolveError::Gone => RunSearchResultActionResponse::refused(
            ActionRefusalCode::ResultGone,
            "That result is no longer available",
        ),
        ResolveError::StaleSequence => RunSearchResultActionResponse::refused(
            ActionRefusalCode::StaleSequence,
            "The results changed; select the row again",
        ),
        ResolveError::RecordKeyMismatch => RunSearchResultActionResponse::refused(
            ActionRefusalCode::ResultGone,
            "That result changed; select the row again",
        ),
    }
}

fn resolve_row(
    result_id: &str,
    record_key: &str,
    sequence: u64,
) -> Result<(RegisteredResult, String), ResolveError> {
    let registry = registry();
    let row = registry.resolve(result_id, record_key, sequence)?.clone();
    Ok((row, registry.query().to_string()))
}

fn validate_key(value: &str, what: &str, max: usize) -> Result<(), IpcError> {
    if value.is_empty() || value.chars().count() > max {
        return Err(IpcError::invalid(format!("{what} is invalid")));
    }
    Ok(())
}

// ---- commands -----------------------------------------------------------------------------------

#[tauri::command]
#[specta::specta]
pub(crate) async fn list_search_result_actions(
    window: tauri::WebviewWindow,
    request: ListSearchResultActionsRequest,
) -> Result<Vec<ResultActionDescriptor>, IpcError> {
    crate::ipc::policy::authorize(&window, "list_search_result_actions")?;
    validate_key(&request.result_id, "Result id", MAX_KEY_CHARS)?;
    validate_key(&request.record_key, "Record key", MAX_KEY_CHARS)?;
    crate::ipc::blocking::run_blocking_ipc("list_search_result_actions", move || {
        let (row, _) = resolve_row(&request.result_id, &request.record_key, request.sequence)
            .map_err(|error| match error {
                ResolveError::Gone => IpcError::not_found("That result is no longer available"),
                ResolveError::StaleSequence => {
                    IpcError::stale("The results changed; select the row again")
                }
                ResolveError::RecordKeyMismatch => {
                    IpcError::stale("That result changed; select the row again")
                }
            })?;
        Ok(actions_for(&row.result, &current_context()))
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn run_search_result_action(
    window: tauri::WebviewWindow,
    app_handle: tauri::AppHandle,
    request: SearchActionRequest,
) -> Result<RunSearchResultActionResponse, IpcError> {
    crate::ipc::policy::authorize(&window, "run_search_result_action")?;
    validate_key(&request.request_id, "Request id", MAX_REQUEST_ID_CHARS)?;
    validate_key(&request.result_id, "Result id", MAX_KEY_CHARS)?;
    validate_key(&request.record_key, "Record key", MAX_KEY_CHARS)?;
    if request
        .confirmation_token
        .as_ref()
        .is_some_and(|token| token.chars().count() > MAX_TOKEN_CHARS)
    {
        return Err(IpcError::invalid("Confirmation token is invalid"));
    }
    let response = match crate::graceful_exit::admit_mutation(&app_handle) {
        Err(_) => RunSearchResultActionResponse::refused(
            ActionRefusalCode::ShuttingDown,
            "JasonShell is closing",
        ),
        Ok(admission) => {
            let worker_app = app_handle.clone();
            crate::ipc::blocking::run_blocking("run_search_result_action", move || {
                let _admission = admission;
                Ok(run_blocking(&worker_app, request))
            })
            .await
            .map_err(IpcError::internal)?
        }
    };
    Ok(response)
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct NoteSearchActivationRequest {
    #[specta(type = specta_typescript::Number)]
    pub sequence: u64,
    pub row_id: String,
    pub record_key: String,
}

/// The default Enter activation of a row counts as one use of it. Top bar only: the row is resolved in
/// the registry, so the renderer can name a row but never a usage key.
#[tauri::command]
#[specta::specta]
pub(crate) async fn note_search_activation(
    window: tauri::WebviewWindow,
    app_handle: tauri::AppHandle,
    request: NoteSearchActivationRequest,
) -> Result<(), IpcError> {
    crate::ipc::policy::authorize(&window, "note_search_activation")?;
    validate_key(&request.row_id, "Result id", MAX_KEY_CHARS)?;
    validate_key(&request.record_key, "Record key", MAX_KEY_CHARS)?;
    let admission = crate::graceful_exit::admit_mutation(&app_handle)?;
    crate::ipc::blocking::run_blocking("note_search_activation", move || {
        let _admission = admission;
        let Some(row) = resolve_for_note(&request) else {
            return Ok(());
        };
        if let Some(key) = crate::search::usage::usage_key(&row.result) {
            // A failed save only means one use is not counted.
            let _ = crate::search::usage::record_activation(&app_handle, &key);
        }
        Ok(())
    })
    .await
    .map_err(IpcError::from)
}

/// The live registry first, then (briefly) the rows of the panel that just hid.
fn resolve_for_note(request: &NoteSearchActivationRequest) -> Option<RegisteredResult> {
    if let Ok((row, _)) = resolve_row(&request.row_id, &request.record_key, request.sequence) {
        return Some(row);
    }
    let grace = grace();
    let (retired_at, retired) = grace.as_ref()?;
    if retired_at.elapsed() > ACTIVATION_GRACE {
        return None;
    }
    retired
        .resolve(&request.row_id, &request.record_key, request.sequence)
        .ok()
        .cloned()
}

// ---- execution ----------------------------------------------------------------------------------

struct Refusal {
    code: ActionRefusalCode,
    message: String,
}

impl Refusal {
    fn failed(message: impl Into<String>) -> Self {
        Self {
            code: ActionRefusalCode::Failed,
            message: message.into(),
        }
    }
}

enum Executed {
    Done {
        message: Option<String>,
        close_panel: bool,
    },
    FollowUp(ActionFollowUp),
}

fn run_blocking(
    app: &tauri::AppHandle,
    request: SearchActionRequest,
) -> RunSearchResultActionResponse {
    let (item, query) = match resolve_row(&request.result_id, &request.record_key, request.sequence)
    {
        Ok(found) => found,
        Err(error) => return resolve_error_response(error),
    };
    let context = current_context();
    let plan = match plan_action(&item, &query, request.action_id, &context) {
        Ok(plan) => plan,
        Err(PlanRefusal::NotOffered) => {
            return RunSearchResultActionResponse::refused(
                ActionRefusalCode::NotOffered,
                "That action is not available for this result",
            )
        }
        Err(PlanRefusal::IdentityMissing) => {
            return RunSearchResultActionResponse::refused(
                ActionRefusalCode::WindowUnavailable,
                "The window changed or closed; search again",
            )
        }
        Err(PlanRefusal::UnsafeUrl) => {
            return RunSearchResultActionResponse::refused(
                ActionRefusalCode::Failed,
                "That address is not a safe web link",
            )
        }
        Err(PlanRefusal::EmptyPath) => {
            return RunSearchResultActionResponse::refused(
                ActionRefusalCode::Failed,
                "This result has no path",
            )
        }
    };
    if request.action_id.is_danger() {
        let now = Instant::now();
        let confirmed = match request.confirmation_token.as_deref() {
            None => None,
            Some(token) => Some(gate().consume(
                token,
                &request.result_id,
                &request.record_key,
                request.action_id,
                now,
            )),
        };
        match confirmed {
            Some(true) => {}
            Some(false) => {
                return RunSearchResultActionResponse::refused(
                    ActionRefusalCode::ConfirmationInvalid,
                    "The confirmation expired; try the action again",
                )
            }
            None => {
                let token = gate().issue(
                    &request.result_id,
                    &request.record_key,
                    request.action_id,
                    now,
                );
                if token.is_empty() {
                    return RunSearchResultActionResponse::refused(
                        ActionRefusalCode::Failed,
                        "The confirmation could not be prepared; try again",
                    );
                }
                return RunSearchResultActionResponse::NeedsConfirmation {
                    token,
                    prompt: confirmation_prompt(request.action_id, &item.result.title),
                };
            }
        }
    }
    match execute(app, &item, plan) {
        Ok(executed) => {
            if let Some(key) = crate::search::usage::usage_key(&item.result) {
                // A failed save only means one use is not counted.
                let _ = crate::search::usage::record_activation(app, &key);
            }
            match executed {
                Executed::Done {
                    message,
                    close_panel,
                } => RunSearchResultActionResponse::done(message, close_panel),
                Executed::FollowUp(follow_up) => {
                    RunSearchResultActionResponse::follow_up(follow_up)
                }
            }
        }
        Err(refusal) => RunSearchResultActionResponse::refused(refusal.code, refusal.message),
    }
}

fn confirmation_prompt(action: ResultActionId, title: &str) -> String {
    match action {
        ResultActionId::RequestClose => {
            format!("Ask \"{title}\" to close? It may ask to save your work first.")
        }
        _ => "Delete this entry from clipboard history?".to_string(),
    }
}

fn execute(
    app: &tauri::AppHandle,
    item: &RegisteredResult,
    plan: ActionPlan,
) -> Result<Executed, Refusal> {
    let done = |message: Option<&str>, close_panel: bool| {
        Ok(Executed::Done {
            message: message.map(str::to_string),
            close_panel,
        })
    };
    match plan {
        ActionPlan::OpenPath(path) => {
            if matches!(item.result.action, SearchResultAction::OpenFolder { .. }) {
                // Cached folder rows may be stale: re-check on activation, never on a keystroke.
                crate::search::providers::local::local_folder_cache()
                    .validate_for_activation(std::path::Path::new(&path))
                    .map_err(Refusal::failed)?;
            }
            let opened = if matches!(item.result.action, SearchResultAction::OpenApp { .. }) {
                crate::shell_paths::launch_app_path_blocking(path)
            } else {
                crate::shell_paths::open_shell_path_blocking(path)
            };
            opened.map_err(Refusal::failed)?;
            done(None, true)
        }
        ActionPlan::RevealInExplorer(path) => {
            crate::stack_popup::reveal_path_for_search(path).map_err(Refusal::failed)?;
            done(None, true)
        }
        ActionPlan::RunElevated(path) => {
            crate::launchers::run_app_as_admin(path).map_err(Refusal::failed)?;
            done(None, true)
        }
        ActionPlan::CopyText(text) => {
            crate::search_panel::validate_copy_search_text(&text).map_err(Refusal::failed)?;
            copy_text(&text)?;
            done(Some("Copied"), false)
        }
        ActionPlan::PinFolder(path) => {
            crate::stack_popup::pin_folder_for_search(app, path).map_err(Refusal::failed)?;
            done(Some("Pinned"), false)
        }
        ActionPlan::OpenInTerminal(path) => {
            crate::stack_popup::open_terminal_here_for_search(path).map_err(Refusal::failed)?;
            done(None, true)
        }
        ActionPlan::OpenInStack(path) => {
            Ok(Executed::FollowUp(ActionFollowUp::OpenInStack { path }))
        }
        ActionPlan::RunQuickCommand(id) => {
            let outcome = crate::quick_commands::run_search_quick_command_for_actions(app, &id)
                .map_err(Refusal::failed)?;
            match follow_up_for_quick_command_outcome(outcome) {
                None => done(None, true),
                Some(follow_up) => Ok(Executed::FollowUp(follow_up)),
            }
        }
        ActionPlan::RevealQuickCommand(command_id) => {
            Ok(Executed::FollowUp(ActionFollowUp::RevealQuickCommand {
                command_id,
                focus_inputs: false,
            }))
        }
        ActionPlan::RunBuiltinCommand(command_id) => {
            Ok(Executed::FollowUp(ActionFollowUp::BuiltinCommand {
                command_id,
            }))
        }
        ActionPlan::OpenUrl(url) => {
            crate::search_panel::open_search_url_blocking(url).map_err(Refusal::failed)?;
            done(None, true)
        }
        ActionPlan::OpenSetting(uri) => {
            crate::shell_paths::open_shell_path_blocking(uri).map_err(Refusal::failed)?;
            done(None, true)
        }
        ActionPlan::RunControlPanel(args) => {
            crate::shell_paths::run_control_panel_blocking(Some(args)).map_err(Refusal::failed)?;
            done(None, true)
        }
        ActionPlan::ClipboardCopy(entry_id) => {
            let text = clipboard_text(&entry_id)?;
            write_clipboard(&text)?;
            done(Some("Copied"), false)
        }
        ActionPlan::ClipboardPaste(entry_id) => {
            let text = clipboard_text(&entry_id)?;
            paste_to_previous_window(app, &text)
        }
        ActionPlan::ClipboardDelete(entry_id) => {
            if crate::clipboard_history::shared().remove(&entry_id) {
                done(Some("Deleted"), false)
            } else {
                Err(Refusal {
                    code: ActionRefusalCode::ResultGone,
                    message: "That clipboard entry is already gone".into(),
                })
            }
        }
        window_plan => execute_window_plan(window_plan),
    }
}

/// What the Ctrl+K "Run" action asks the top bar to do after a launch attempt. A started run needs nothing. An
/// `OpenPanel` outcome reveals the command, and `focus_inputs` is true only when declared inputs need a value.
pub(crate) fn follow_up_for_quick_command_outcome(
    outcome: crate::quick_commands::SearchQuickCommandRunResult,
) -> Option<ActionFollowUp> {
    use crate::quick_commands::{OpenPanelReason, SearchQuickCommandRunResult};
    match outcome {
        SearchQuickCommandRunResult::Started { .. } => None,
        SearchQuickCommandRunResult::OpenPanel { command_id, reason } => {
            Some(ActionFollowUp::RevealQuickCommand {
                command_id,
                focus_inputs: reason == OpenPanelReason::DeclaredInputs,
            })
        }
    }
}

fn clipboard_text(entry_id: &str) -> Result<String, Refusal> {
    crate::clipboard_history::shared()
        .text(entry_id)
        .ok_or_else(|| Refusal {
            code: ActionRefusalCode::ResultGone,
            message: "That clipboard entry is gone".into(),
        })
}

fn write_clipboard(text: &str) -> Result<(), Refusal> {
    crate::speech_clipboard::write_unicode_text(text)
        .map_err(|error| Refusal::failed(format!("Could not copy ({})", error.code())))
}

fn copy_text(text: &str) -> Result<(), Refusal> {
    write_clipboard(text)
}

#[cfg(target_os = "windows")]
fn paste_to_previous_window(app: &tauri::AppHandle, text: &str) -> Result<Executed, Refusal> {
    use crate::speech_target::{inject_to_prepared_target, prepare_captured_target};
    let unavailable = |message: &str| Refusal {
        code: ActionRefusalCode::WindowUnavailable,
        message: message.to_string(),
    };
    let Some(target) = crate::window_snap::previous_paste_target() else {
        return Err(unavailable("There is no previous window to paste into"));
    };
    if crate::window_snap::previous_window().is_none() {
        return Err(unavailable("The previous window is gone"));
    }
    write_clipboard(text)?;
    let copied_only = |reason: &str| Refusal {
        code: ActionRefusalCode::IdentityChanged,
        message: format!("Copied, but not pasted: {reason}"),
    };
    prepare_captured_target(target)
        .map_err(|_| copied_only("the previous window changed or refused focus"))?;
    // Same gate dictation delivery uses, so two injections never interleave and exit waits for us.
    crate::speech_runtime::run_under_delivery_gate(app, || inject_to_prepared_target(target))
        .map_err(|_| copied_only("JasonShell is closing"))?
        .map_err(|_| copied_only("the previous window changed"))?;
    Ok(Executed::Done {
        message: Some("Pasted".into()),
        close_panel: true,
    })
}

#[cfg(not(target_os = "windows"))]
fn paste_to_previous_window(_app: &tauri::AppHandle, _text: &str) -> Result<Executed, Refusal> {
    Err(Refusal::failed("Pasting is only supported on Windows"))
}

#[cfg(target_os = "windows")]
fn execute_window_plan(plan: ActionPlan) -> Result<Executed, Refusal> {
    use crate::window_snap::{execute_snap, execute_window_op, WindowOp};
    let outcome = match plan {
        ActionPlan::FocusWindow(target) => execute_window_op(&target.identity, WindowOp::Focus),
        ActionPlan::MinimizeWindow(target) => {
            execute_window_op(&target.identity, WindowOp::Minimize)
        }
        ActionPlan::RequestCloseWindow(target) => {
            execute_window_op(&target.identity, WindowOp::RequestClose)
        }
        ActionPlan::MaximizeWindow(target) => execute_snap(&target.identity, SnapAction::Maximize),
        ActionPlan::RestoreWindow(target) => execute_snap(&target.identity, SnapAction::Restore),
        ActionPlan::SnapWindow { target, action } => execute_snap(&target.identity, action),
        _ => return Err(Refusal::failed("That action is not available")),
    };
    outcome.map_err(window_refusal)?;
    Ok(Executed::Done {
        message: None,
        close_panel: true,
    })
}

#[cfg(not(target_os = "windows"))]
fn execute_window_plan(_plan: ActionPlan) -> Result<Executed, Refusal> {
    Err(Refusal::failed(
        "Window actions are only supported on Windows",
    ))
}

#[cfg(target_os = "windows")]
fn window_refusal(error: crate::window_snap::SnapExecError) -> Refusal {
    use crate::window_snap::{IdentityError, SnapError, SnapExecError, SnapRefusal};
    match error {
        SnapExecError::Identity(IdentityError::Gone) => Refusal {
            code: ActionRefusalCode::WindowUnavailable,
            message: "That window is gone".into(),
        },
        SnapExecError::Identity(IdentityError::Changed) => Refusal {
            code: ActionRefusalCode::IdentityChanged,
            message: "That window changed; search again".into(),
        },
        SnapExecError::Refused(reason) => Refusal {
            code: match reason {
                SnapRefusal::OwnWindow => ActionRefusalCode::OwnWindow,
                SnapRefusal::Elevated => ActionRefusalCode::Elevated,
                SnapRefusal::Hung => ActionRefusalCode::Hung,
                SnapRefusal::NotVisible => ActionRefusalCode::WindowUnavailable,
            },
            message: reason.message().to_string(),
        },
        SnapExecError::Plan(SnapError::BelowMinimumSize {
            required,
            available,
        }) => Refusal::failed(format!(
            "That window cannot be smaller than {} x {}; this area is {} x {}",
            required.0, required.1, available.0, available.1
        )),
        SnapExecError::Plan(SnapError::EmptyWorkArea) => {
            Refusal::failed("The screen area is too small for that layout")
        }
        SnapExecError::Native(message) => Refusal::failed(message),
    }
}

#[cfg(test)]
#[path = "actions_tier3b_tests.rs"]
mod tier3b_tests;
