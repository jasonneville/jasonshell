use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Stack popup window state: latest request, focus-loss holds and suppression, native drag and local-drop receipts.
///
/// Managed as `Mutex<StackPopupWindowState>`, independent of `StackTransferState` (clipboard and move undo) and
/// `StackTerminalState` (terminal sessions). Lock order when two are needed: window, then transfer. The terminal lock
/// is never held together with either. No path takes transfer before window.
#[derive(Default)]
pub struct StackPopupWindowState {
    pub(crate) latest_request: Option<ShowStackPopupRequest>,
    pub(crate) focus_loss_hold_count: usize,
    pub(crate) focus_loss_suppression_expires_at_ms: Option<u64>,
    pub(crate) topmost_restore_suppression_expires_at_ms: Option<u64>,
    pub(crate) restore_focus_after_hold: bool,
    pub(crate) native_drag_active: bool,
    #[cfg(windows)]
    pub(super) native_drop: Option<super::local_drop::Receipt>,
    #[cfg(windows)]
    pub(super) local_drop_generation: u64,
    #[cfg(windows)]
    pub(super) local_drop_hiding: bool,
}

/// Clipboard snapshot and move/delete undo receipts. Paste needs both (a Cut paste reserves an undo permit and later
/// records the receipt), so they share one lock. Managed as `Mutex<StackTransferState>`; see the lock order on
/// [`StackPopupWindowState`].
#[derive(Default)]
pub struct StackTransferState {
    pub(crate) clipboard: Option<StackClipboard>,
    pub(super) clipboard_revision: u64,
    #[cfg(windows)]
    pub(super) native_cut: Option<NativeCutPublication>,
    #[cfg(windows)]
    pub(super) move_undo: super::local_drop::UndoState,
}

#[derive(Clone, Debug, Deserialize, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct PinnedStackFolder {
    pub id: String,
    pub name: String,
    pub path: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ShowStackPopupRequest {
    pub path: String,
    pub anchor_left: f64,
    pub anchor_width: f64,
    #[serde(default)]
    pub request_id: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StackPopupLogicalSize {
    pub width: f64,
    pub height: f64,
}

#[derive(Clone, Debug, Deserialize, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StackItem {
    pub path: String,
    pub name: String,
    pub kind: String,
    pub type_label: String,
    pub icon_url: Option<String>,
    #[specta(type = Option<specta_typescript::Number>)]
    pub size_bytes: Option<u64>,
    #[specta(type = Option<specta_typescript::Number>)]
    pub modified_at: Option<u64>,
    pub is_hidden: bool,
    pub is_readonly: bool,
    pub is_system: bool,
    pub is_symlink: bool,
    pub is_reparse_point: bool,
}

#[derive(Clone, Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StackFolderWarning {
    pub path: Option<String>,
    pub message: String,
}

#[derive(Clone, Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StackFolderPage {
    pub path: String,
    pub sort_column: String,
    pub sort_direction: String,
    pub items: Vec<StackItem>,
    #[specta(type = specta_typescript::Number)]
    pub offset: usize,
    #[specta(type = specta_typescript::Number)]
    pub limit: usize,
    #[specta(type = specta_typescript::Number)]
    pub total: usize,
    pub has_more: bool,
    pub warnings: Vec<StackFolderWarning>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diagnostics: Option<StackFolderPageDiagnostics>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum StackGitFileStatusKind {
    Modified,
    Added,
    Deleted,
    Untracked,
    Conflict,
}

#[derive(Clone, Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StackGitFileStatus {
    pub path: String,
    pub relative_path: String,
    pub status: StackGitFileStatusKind,
    pub staged: bool,
    pub unstaged: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[specta(type = Option<specta_typescript::Number>)]
    pub staged_additions: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[specta(type = Option<specta_typescript::Number>)]
    pub staged_deletions: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[specta(type = Option<specta_typescript::Number>)]
    pub unstaged_additions: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[specta(type = Option<specta_typescript::Number>)]
    pub unstaged_deletions: Option<usize>,
}

#[derive(Clone, Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StackGitStatus {
    pub repository_root: String,
    pub branch: String,
    pub remote_repository_url: Option<String>,
    #[specta(type = Option<specta_typescript::Number>)]
    pub ahead: Option<usize>,
    #[specta(type = Option<specta_typescript::Number>)]
    pub behind: Option<usize>,
    #[specta(type = specta_typescript::Number)]
    pub modified: usize,
    #[specta(type = specta_typescript::Number)]
    pub added: usize,
    #[specta(type = specta_typescript::Number)]
    pub deleted: usize,
    #[specta(type = specta_typescript::Number)]
    pub untracked: usize,
    #[specta(type = specta_typescript::Number)]
    pub conflicts: usize,
    pub entries: Vec<StackGitFileStatus>,
}

#[derive(Clone, Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StackGitContext {
    pub repository_root: String,
    pub git_dir: String,
    pub canonical_path: String,
}

#[derive(Clone, Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StackGitMetadata {
    pub repository_root: String,
    pub git_dir: String,
    pub remote_repository_url: Option<String>,
    #[specta(type = Option<specta_typescript::Number>)]
    pub ahead: Option<usize>,
    #[specta(type = Option<specta_typescript::Number>)]
    pub behind: Option<usize>,
}

#[derive(Clone, Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StackGitStageRequest {
    pub folder_path: String,
    pub paths: Vec<String>,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StackBasicTextFile {
    pub path: String,
    pub content: String,
    #[specta(type = specta_typescript::Number)]
    pub byte_length: u64,
    pub identity: String,
}

#[derive(Clone, Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StackGitIgnorePathRequest {
    pub folder_path: String,
    pub path: String,
}

#[derive(Clone, Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StackGitCommitRequest {
    pub folder_path: String,
    pub message: String,
    pub paths: Vec<String>,
}

#[derive(Clone, Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StackGitOperationResult {
    pub repository_root: String,
    pub summary: String,
    pub output: String,
}

#[derive(Clone, Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StackGitLogRequest {
    pub folder_path: String,
    #[specta(type = Option<specta_typescript::Number>)]
    pub limit: Option<usize>,
}

#[derive(Clone, Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StackGitLogEntry {
    pub commit_hash: String,
    pub short_hash: String,
    pub author_name: String,
    pub author_email: String,
    pub authored_at: String,
    pub subject: String,
}

#[derive(Clone, Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StackGitLog {
    pub repository_root: String,
    pub entries: Vec<StackGitLogEntry>,
}

#[derive(Clone, Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StackGitCommitFilesRequest {
    pub folder_path: String,
    pub commit_hash: String,
}

#[derive(Clone, Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StackGitCommitFile {
    pub path: String,
    pub relative_path: String,
    pub status: String,
    #[specta(type = specta_typescript::Number)]
    pub additions: usize,
    #[specta(type = specta_typescript::Number)]
    pub deletions: usize,
}

#[derive(Clone, Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StackGitCommitFiles {
    pub repository_root: String,
    pub commit_hash: String,
    pub files: Vec<StackGitCommitFile>,
}

#[derive(Clone, Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StackGitCommitFileDiffRequest {
    pub folder_path: String,
    pub commit_hash: String,
    pub path: String,
}

#[derive(Clone, Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StackGitCommitFileDiff {
    pub repository_root: String,
    pub commit_hash: String,
    pub path: String,
    pub content: String,
}

#[derive(Clone, Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StackGitStashFilesRequest {
    pub folder_path: String,
    pub stash_ref: String,
}

#[derive(Clone, Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StackGitStashFile {
    pub path: String,
    pub relative_path: String,
    pub status: String,
    #[specta(type = specta_typescript::Number)]
    pub additions: usize,
    #[specta(type = specta_typescript::Number)]
    pub deletions: usize,
}

#[derive(Clone, Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StackGitStashFiles {
    pub repository_root: String,
    pub stash_ref: String,
    pub files: Vec<StackGitStashFile>,
}

#[derive(Clone, Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StackGitStashFileDiffRequest {
    pub folder_path: String,
    pub stash_ref: String,
    pub path: String,
}

#[derive(Clone, Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StackGitStashFileDiff {
    pub repository_root: String,
    pub stash_ref: String,
    pub path: String,
    pub content: String,
}

#[derive(Clone, Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StackGitTreeRequest {
    pub folder_path: String,
    #[serde(default)]
    pub treeish: Option<String>,
    #[serde(default)]
    pub path: Option<String>,
}

#[derive(Clone, Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StackGitTreeEntry {
    pub mode: String,
    pub kind: String,
    pub object_hash: String,
    #[specta(type = Option<specta_typescript::Number>)]
    pub size_bytes: Option<u64>,
    pub path: String,
}

#[derive(Clone, Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StackGitTree {
    pub repository_root: String,
    pub treeish: String,
    pub entries: Vec<StackGitTreeEntry>,
}

#[derive(Clone, Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StackGitBranch {
    pub name: String,
    pub ref_name: String,
    pub current: bool,
    pub remote: bool,
    pub checked_out_elsewhere: bool,
    pub checked_out_elsewhere_path: Option<String>,
}

#[derive(Clone, Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StackGitBranches {
    pub repository_root: String,
    pub current_branch: Option<String>,
    pub branches: Vec<StackGitBranch>,
}

#[derive(Clone, Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StackGitBranchRequest {
    pub folder_path: String,
    pub branch_name: String,
    #[serde(default)]
    pub checkout: Option<bool>,
    #[serde(default)]
    pub source_branch: Option<String>,
    #[serde(default)]
    pub force: Option<bool>,
    #[serde(default)]
    pub remove_worktree: Option<bool>,
    #[serde(default)]
    pub worktree_path: Option<String>,
}

#[derive(Clone, Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StackGitDiffRequest {
    pub folder_path: String,
    pub path: String,
    pub staged: bool,
}

#[derive(Clone, Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StackGitRevertRequest {
    pub folder_path: String,
    pub paths: Vec<String>,
}

#[derive(Clone, Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StackGitDiff {
    pub repository_root: String,
    pub path: String,
    pub staged: bool,
    pub content: String,
}

#[derive(Clone, Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StackGitStashRequest {
    pub folder_path: String,
    #[serde(default)]
    pub message: Option<String>,
    pub include_untracked: bool,
}

#[derive(Clone, Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StackGitStashEntry {
    pub stash_ref: String,
    #[serde(rename = "ref")]
    pub ref_: String,
    #[specta(type = specta_typescript::Number)]
    pub index: usize,
    pub branch: Option<String>,
    pub message: String,
}

#[derive(Clone, Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StackGitStashes {
    pub repository_root: String,
    pub entries: Vec<StackGitStashEntry>,
}

#[derive(Clone, Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StackGitStashRefRequest {
    pub folder_path: String,
    pub stash_ref: String,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StackFolderPageDiagnostics {
    #[specta(type = specta_typescript::Number)]
    pub folder_open_duration_ms: u128,
    #[specta(type = specta_typescript::Number)]
    pub page_duration_ms: u128,
    #[specta(type = specta_typescript::Number)]
    pub page_item_count: usize,
    #[specta(type = specta_typescript::Number)]
    pub icon_resolution_count: usize,
    #[specta(type = specta_typescript::Number)]
    pub icon_resolution_duration_ms: u128,
    #[specta(type = specta_typescript::Number)]
    pub icon_cache_hits: usize,
    #[specta(type = specta_typescript::Number)]
    pub icon_cache_misses: usize,
    #[specta(type = specta_typescript::Number)]
    pub icon_fallback_count: usize,
    #[specta(type = specta_typescript::Number)]
    pub payload_item_count: usize,
}

#[derive(Clone, Debug, Deserialize, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StackItemIconResolution {
    pub path: String,
    pub icon_url: Option<String>,
    pub cache_hit: bool,
    #[specta(type = specta_typescript::Number)]
    pub resolution_duration_ms: u128,
}

#[derive(Clone, Debug, Deserialize, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StackItemIconResolutionBatch {
    pub items: Vec<StackItemIconResolution>,
    #[specta(type = specta_typescript::Number)]
    pub requested_count: usize,
    #[specta(type = specta_typescript::Number)]
    pub resolved_count: usize,
    #[specta(type = specta_typescript::Number)]
    pub cache_hits: usize,
    #[specta(type = specta_typescript::Number)]
    pub cache_misses: usize,
    pub truncated: bool,
    #[specta(type = specta_typescript::Number)]
    pub max_batch_size: usize,
    #[specta(type = specta_typescript::Number)]
    pub total_duration_ms: u128,
}

#[derive(Clone, Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StackPasteResult {
    pub pasted: Vec<StackItem>,
    pub failures: Vec<StackPasteFailure>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub undo_move_id: Option<Option<String>>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StackFileOperationProgress {
    pub operation_id: String,
    pub operation: &'static str,
    pub phase: &'static str,
    pub determinate: bool,
    pub started_at: u64,
    pub updated_at: u64,
    pub elapsed_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total_files: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub completed_files: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub completed_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl StackFileOperationProgress {
    pub fn new(
        operation_id: String,
        operation: &'static str,
        phase: &'static str,
        started_at: u64,
    ) -> Self {
        let updated_at = super::file_ops::now_ms();
        Self {
            operation_id,
            operation,
            phase,
            determinate: false,
            started_at,
            updated_at,
            elapsed_ms: updated_at.saturating_sub(started_at),
            current_path: None,
            total_files: None,
            completed_files: None,
            total_bytes: None,
            completed_bytes: None,
            error: None,
        }
    }
    pub fn phase(&mut self, phase: &'static str) {
        self.phase = phase;
        self.updated_at = super::file_ops::now_ms();
        self.elapsed_ms = self.updated_at.saturating_sub(self.started_at);
    }
}

#[derive(Clone, Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StackOpenWithCandidate {
    pub id: String,
    pub label: String,
    pub source: String,
}

#[derive(Clone, Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StackNativeDragOutcome {
    pub request_id: String,
    #[specta(type = specta_typescript::Number)]
    pub item_count: usize,
    pub status: &'static str,
    pub effect: &'static str,
    #[specta(type = specta_typescript::Number)]
    pub duration_ms: u64,
    pub mechanism: String,
    pub stage: Option<&'static str>,
    pub message: Option<String>,
}

#[derive(Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StackLocalDropResult {
    #[specta(type = specta_typescript::Number)]
    pub moved: usize,
    pub failures: Vec<StackPasteFailure>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub undo_move_id: Option<Option<String>>,
}

#[derive(Debug, Serialize, specta::Type)]
pub struct StackUndoMoveResult {
    #[specta(type = specta_typescript::Number)]
    pub moved: usize,
    pub failures: Vec<StackPasteFailure>,
}

#[derive(Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StackDeleteResult {
    #[specta(type = specta_typescript::Number)]
    pub deleted: usize,
    pub failures: Vec<StackPasteFailure>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub undo_move_id: Option<Option<String>>,
}

#[derive(Clone, Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StackPasteFailure {
    pub path: String,
    pub message: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ClipboardMode {
    Copy,
    Cut,
}

#[cfg(windows)]
#[derive(Clone, Copy)]
pub(super) struct NativeCutPublication {
    pub(super) owner: isize,
    pub(super) sequence: u32,
}

#[derive(Clone, Debug)]
pub(crate) struct StackClipboard {
    pub(crate) mode: ClipboardMode,
    pub(crate) paths: Vec<PathBuf>,
}
