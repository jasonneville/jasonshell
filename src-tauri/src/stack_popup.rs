mod auth;
mod clipboard;
mod file_ops;
pub(crate) mod folder_watch;
mod git_refresh;
mod git_status;
mod git_trust;
mod icons;
mod items;
#[cfg(windows)]
mod local_drop;
mod models;
mod native_drag;
mod open_with;
mod paging;
mod paths;
#[cfg(test)]
mod perf_baseline;
mod pins;
mod popup_window;
mod process_runner;
mod recovery_journal;
mod reparse;
pub(crate) mod terminal;
pub(crate) mod terminal_stream;
#[cfg(any(test, debug_assertions))]
pub(crate) mod text_document;

// WIN-34 / WIN-35 reparse tests (real temp-directory fixtures).
#[cfg(all(test, windows))]
#[path = "stack_popup/reparse_behaviour_tests.rs"]
mod reparse_behaviour_tests;
#[cfg(all(test, windows))]
#[path = "stack_popup/reparse_move_safety_tests.rs"]
mod reparse_move_safety_tests;
#[cfg(all(test, windows))]
#[path = "stack_popup/reparse_test_support.rs"]
mod reparse_test_support;
#[cfg(all(test, windows))]
#[path = "stack_popup/reparse_unit_tests.rs"]
mod reparse_unit_tests;

use crate::ipc::IpcError;
use crate::shell_paths;
use crate::sync_ext::LockExt;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;
use std::{
    fs,
    io::{Read, Seek, SeekFrom, Write},
};
use tauri::{AppHandle, Manager, State, WebviewWindow};

#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StackPathSuggestion {
    pub name: String,
    pub path: String,
}

#[cfg(test)]
pub(crate) use auth::authorize_stack_command_caller;
pub(crate) use auth::{authorize_stack_command, CallerAuthError, StackCommandAuth};
pub use models::{
    PinnedStackFolder, ShowStackPopupRequest, StackBasicTextFile, StackDeleteResult,
    StackFolderPage, StackGitBranchRequest, StackGitBranches, StackGitCommitFileDiff,
    StackGitCommitFileDiffRequest, StackGitCommitFiles, StackGitCommitFilesRequest,
    StackGitCommitRequest, StackGitContext, StackGitDiff, StackGitDiffRequest,
    StackGitIgnorePathRequest, StackGitLog, StackGitLogRequest, StackGitMetadata,
    StackGitOperationResult, StackGitRevertRequest, StackGitStageRequest, StackGitStashFileDiff,
    StackGitStashFileDiffRequest, StackGitStashFiles, StackGitStashFilesRequest,
    StackGitStashRefRequest, StackGitStashRequest, StackGitStashes, StackGitStatus, StackGitTree,
    StackGitTreeRequest, StackItem, StackItemIconResolutionBatch, StackLocalDropResult,
    StackNativeDragOutcome, StackOpenWithCandidate, StackPasteResult, StackPopupLogicalSize,
    StackPopupWindowState, StackTransferState, StackUndoMoveResult,
};

const STACK_BASIC_TEXT_FILE_MAX_BYTES: u64 = 1024 * 1024;
pub(crate) use terminal::StackTerminalState;
pub use terminal::{
    StackTerminalRenameRequest, StackTerminalResizeRequest, StackTerminalSessionSnapshot,
    StackTerminalStartRequest, StackTerminalStopRequest, StackTerminalWriteRequest,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ArchiveKind {
    Zip,
    Rar,
}

impl ArchiveKind {
    pub(crate) fn from_path(path: &Path) -> Option<Self> {
        if !path.is_file() {
            return None;
        }
        match path
            .extension()
            .and_then(|value| value.to_str())
            .map(str::to_ascii_lowercase)
            .as_deref()
        {
            Some("zip") => Some(Self::Zip),
            Some("rar") => Some(Self::Rar),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq, specta::Type)]
#[serde(rename_all = "camelCase")]
pub(crate) enum ArchiveDestinationMode {
    Here,
    Folder,
}

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq, specta::Type)]
#[serde(rename_all = "camelCase")]
pub(crate) enum ArchiveExtractor {
    Builtin,
    SevenZip,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ArchiveExtractionPlan {
    pub executable: PathBuf,
    pub args: Vec<String>,
    pub destination_path: PathBuf,
    pub expected_created_folder: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StackItemPropertiesPlan {
    pub path: PathBuf,
    pub verb: &'static str,
    pub invoke_id_list: bool,
    pub dialog_title_fragment: String,
}

pub(crate) fn build_stack_item_properties_plan(
    path: &Path,
) -> Result<StackItemPropertiesPlan, String> {
    if !path.exists() {
        return Err("Path unavailable".to_string());
    }
    Ok(StackItemPropertiesPlan {
        path: path.to_path_buf(),
        verb: "properties",
        invoke_id_list: true,
        dialog_title_fragment: stack_item_properties_title_fragment(path),
    })
}

fn stack_item_properties_title_fragment(path: &Path) -> String {
    path.file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.trim().is_empty())
        .map(|name| format!("{name} Properties"))
        .unwrap_or_else(|| "Properties".to_string())
}

pub(crate) fn seven_zip_discovery_candidates() -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(program_files) = std::env::var_os("ProgramFiles") {
        candidates.push(PathBuf::from(program_files).join("7-Zip").join("7z.exe"));
    }
    if let Some(program_files_x86) = std::env::var_os("ProgramFiles(x86)") {
        candidates.push(
            PathBuf::from(program_files_x86)
                .join("7-Zip")
                .join("7z.exe"),
        );
    }
    candidates
}

fn find_seven_zip() -> Option<PathBuf> {
    seven_zip_discovery_candidates()
        .into_iter()
        .find(|candidate| {
            candidate.file_name().and_then(|name| name.to_str()) == Some("7z.exe")
                && candidate.exists()
        })
}

pub(crate) fn build_archive_extraction_plan(
    archive: &Path,
    destination_mode: ArchiveDestinationMode,
    extractor: ArchiveExtractor,
    seven_zip: Option<PathBuf>,
) -> Result<ArchiveExtractionPlan, String> {
    let kind =
        ArchiveKind::from_path(archive).ok_or_else(|| "Unsupported archive type".to_string())?;
    let parent = archive
        .parent()
        .ok_or_else(|| "Archive parent folder unavailable".to_string())?;
    let stem = archive
        .file_stem()
        .and_then(|value| value.to_str())
        .ok_or_else(|| "Archive name unavailable".to_string())?;
    let destination_path = match destination_mode {
        ArchiveDestinationMode::Here => parent.to_path_buf(),
        ArchiveDestinationMode::Folder => parent.join(stem),
    };
    if matches!(destination_mode, ArchiveDestinationMode::Folder) && destination_path.exists() {
        return Err("Extraction destination already exists".to_string());
    }

    if kind == ArchiveKind::Rar && extractor == ArchiveExtractor::Builtin {
        return Err("7-Zip is required to extract RAR archives".to_string());
    }

    if kind == ArchiveKind::Zip && extractor == ArchiveExtractor::Builtin {
        return Ok(ArchiveExtractionPlan {
            executable: PathBuf::from("powershell.exe"),
            args: vec![
                "-NoProfile".to_string(),
                "-Command".to_string(),
                "Expand-Archive -LiteralPath $args[0] -DestinationPath $args[1]".to_string(),
                archive.to_string_lossy().to_string(),
                destination_path.to_string_lossy().to_string(),
            ],
            destination_path,
            expected_created_folder: matches!(destination_mode, ArchiveDestinationMode::Folder)
                .then(|| parent.join(stem)),
        });
    }

    let seven_zip =
        seven_zip.ok_or_else(|| "7-Zip is required to use 7-Zip extraction".to_string())?;
    Ok(ArchiveExtractionPlan {
        executable: seven_zip,
        args: vec![
            "x".to_string(),
            archive.to_string_lossy().to_string(),
            format!("-o{}", destination_path.to_string_lossy()),
            "-y".to_string(),
        ],
        destination_path,
        expected_created_folder: matches!(destination_mode, ArchiveDestinationMode::Folder)
            .then(|| parent.join(stem)),
    })
}

#[cfg(test)]
pub(crate) use clipboard::{clipboard_mode_from_drop_effect, paste_clipboard_items};
#[cfg(test)]
pub(crate) use file_ops::{
    available_destination_path, copy_dir, copy_path, move_path_with_rename,
    next_new_text_document_path, windows_explorer_reveal_launch_plan,
    windows_explorer_reveal_select_arg, windows_explorer_reveal_show_mode,
    WindowsExplorerRevealShowMode,
};
#[cfg(test)]
pub(crate) use icons::{
    resolve_stack_item_icons_batch, resolve_stack_item_icons_for_paths,
    resolve_stack_item_icons_for_paths_async,
};
#[cfg(test)]
pub(crate) use items::{stack_file_attributes_from_bits, stack_item_from_path};
#[cfg(test)]
pub(crate) use models::{ClipboardMode, StackClipboard};
#[cfg(test)]
pub(crate) use native_drag::native_drag_mechanism;
#[cfg(test)]
pub(crate) use paging::{
    read_stack_folder_page, read_stack_folder_page_with_session, stack_folder_warning,
};
#[cfg(test)]
pub(crate) use paths::{
    normalize_existing_path, normalize_stack_path_candidate, paths_match_for_unpin,
    resolve_stack_alias_with_profile, stack_display_path_string, validate_child_name,
};
#[cfg(test)]
pub(crate) use pins::{backup_corrupt_pin_store, reorder_pins_by_paths};
#[cfg(test)]
pub(crate) use popup_window::normalize_show_stack_popup_request;

/// Pins are a read-modify-write file: one FIFO lane keeps pin/unpin/reorder in
/// invocation order and makes each cycle atomic against the others.
static PINS_LANE: std::sync::LazyLock<crate::ipc::lane::KeyedLane> =
    std::sync::LazyLock::new(crate::ipc::lane::KeyedLane::new);
const PINS_LANE_KEY: &str = "pins";

pub(crate) fn suppress_stack_popup_focus_loss(app_handle: &AppHandle) -> bool {
    popup_window::suppress_stack_popup_focus_loss(app_handle)
}

/// The `stack-pins` feed source: the pin list as the top-bar rail renders it. Read inside the pins lane,
/// so it follows every earlier pin, unpin and reorder in invocation order. Called from a dispatcher
/// worker thread (never an async or main thread), so it waits for the lane.
pub(crate) fn pinned_folders_snapshot(
    app_handle: &AppHandle,
) -> Result<Vec<PinnedStackFolder>, String> {
    let app_handle = app_handle.clone();
    tauri::async_runtime::block_on(
        PINS_LANE.run(PINS_LANE_KEY, "stack_pins_snapshot", move || {
            pins::load_pins_with_defaults(&app_handle)
        }),
    )
}

/// The top bar renders the pin rail from the `stack-pins` feed: every committed pin change notifies it.
/// Non-blocking, so it is safe inside the pins lane.
fn publish_pins_updated(app_handle: &AppHandle) {
    crate::state_feed::notify(app_handle, crate::state_feed::StateTopic::StackPins);
}

#[tauri::command]
#[specta::specta]
pub async fn pin_stack_folder(
    window: tauri::WebviewWindow,
    app_handle: AppHandle,
    path: String,
) -> Result<Vec<PinnedStackFolder>, IpcError> {
    crate::ipc::policy::authorize(&window, "pin_stack_folder")?;
    let admission = crate::graceful_exit::admit_mutation(&app_handle)?;
    (PINS_LANE
        .run(PINS_LANE_KEY, "pin_stack_folder", move || {
            let _admission = admission;
            pin_stack_folder_blocking(app_handle, path)
        })
        .await)
        .map_err(IpcError::from)
}

/// Pins a folder for search actions: the same write, serialized with the other pin commands. Called
/// from a blocking worker, so it waits for the lane.
pub(crate) fn pin_folder_for_search(app_handle: &AppHandle, path: String) -> Result<(), String> {
    let app = app_handle.clone();
    let admission = crate::graceful_exit::admit_mutation(app_handle)?;
    tauri::async_runtime::block_on(PINS_LANE.run(PINS_LANE_KEY, "pin_stack_folder", move || {
        let _admission = admission;
        pin_stack_folder_blocking(app, path).map(|_| ())
    }))
}

/// "Open in terminal" for a search result folder.
pub(crate) fn open_terminal_here_for_search(path: String) -> Result<(), String> {
    file_ops::open_terminal_here_path(path)
}

/// "Open file location" for a search result.
pub(crate) fn reveal_path_for_search(path: String) -> Result<(), String> {
    file_ops::reveal_stack_item_path(path)
}

fn pin_stack_folder_blocking(
    app_handle: AppHandle,
    path: String,
) -> Result<Vec<PinnedStackFolder>, String> {
    let pins = pins::pin_folder(&app_handle, &path)?;
    publish_pins_updated(&app_handle);
    Ok(pins)
}

#[tauri::command]
#[specta::specta]
pub async fn unpin_stack_folder(
    window: tauri::WebviewWindow,
    app_handle: AppHandle,
    path: String,
) -> Result<Vec<PinnedStackFolder>, IpcError> {
    crate::ipc::policy::authorize(&window, "unpin_stack_folder")?;
    let admission = crate::graceful_exit::admit_mutation(&app_handle)?;
    (PINS_LANE
        .run(PINS_LANE_KEY, "unpin_stack_folder", move || {
            let _admission = admission;
            unpin_stack_folder_blocking(app_handle, path)
        })
        .await)
        .map_err(IpcError::from)
}

fn unpin_stack_folder_blocking(
    app_handle: AppHandle,
    path: String,
) -> Result<Vec<PinnedStackFolder>, String> {
    let pins = pins::unpin_folder(&app_handle, &path)?;
    publish_pins_updated(&app_handle);
    Ok(pins)
}

#[tauri::command]
#[specta::specta]
pub async fn reorder_pinned_stack_folders(
    window: tauri::WebviewWindow,
    app_handle: AppHandle,
    ordered_paths: Vec<String>,
) -> Result<Vec<PinnedStackFolder>, IpcError> {
    crate::ipc::policy::authorize(&window, "reorder_pinned_stack_folders")?;
    let admission = crate::graceful_exit::admit_mutation(&app_handle)?;
    (PINS_LANE
        .run(PINS_LANE_KEY, "reorder_pinned_stack_folders", move || {
            let _admission = admission;
            reorder_pinned_stack_folders_blocking(app_handle, ordered_paths)
        })
        .await)
        .map_err(IpcError::from)
}

fn reorder_pinned_stack_folders_blocking(
    app_handle: AppHandle,
    ordered_paths: Vec<String>,
) -> Result<Vec<PinnedStackFolder>, String> {
    let pins = pins::reorder_pinned_folders(&app_handle, &ordered_paths)?;
    publish_pins_updated(&app_handle);
    Ok(pins)
}

#[tauri::command]
#[specta::specta]
pub async fn show_stack_popup(
    window: WebviewWindow,
    app_handle: AppHandle,
    request: ShowStackPopupRequest,
) -> Result<(), IpcError> {
    // The arrival ticket is claimed first, so no outcome leaves it behind, and the intent is
    // registered before the folder is normalized: a hide that arrives after this show (IPC order),
    // even during that slow step, means nothing opens.
    let intent =
        crate::lazy_windows::begin_intent(&app_handle, crate::shell_windows::STACK_POPUP_LABEL);
    crate::ipc::policy::authorize(&window, "show_stack_popup")?;
    let Some(intent) = intent else {
        return Ok(());
    };
    (popup_window::show_stack_popup_window(app_handle, request, intent).await)
        .map_err(IpcError::from)
}

#[tauri::command]
#[specta::specta]
pub fn hide_stack_popup(app_handle: AppHandle) -> Result<(), IpcError> {
    (popup_window::hide_stack_popup_window(app_handle)).map_err(IpcError::from)
}

#[tauri::command]
#[specta::specta]
pub async fn toggle_stack_popup(
    window: WebviewWindow,
    app_handle: AppHandle,
    state: State<'_, Mutex<StackPopupWindowState>>,
    close_only: Option<bool>,
) -> Result<Option<bool>, IpcError> {
    // The arrival ticket is claimed first and every branch consumes it (only the reopen uses it).
    let intent =
        crate::lazy_windows::begin_intent(&app_handle, crate::shell_windows::STACK_POPUP_LABEL);
    crate::ipc::policy::authorize(&window, "toggle_stack_popup")?;
    // A popup that was never created is not visible. It is created by the reopen below.
    let visible = app_handle
        .get_webview_window(crate::shell_windows::STACK_POPUP_LABEL)
        .filter(|popup| popup.is_visible().unwrap_or(false));
    if let Some(popup) = visible {
        crate::ipc::emit::to_label(
            &popup,
            popup.label(),
            crate::contracts::events::STACK_POPUP_CLOSE_REQUESTED,
            (),
        )
        .map_err(|error| format!("Failed to request Stack popup close: {error}"))?;
        // Visibility does not change until the renderer's dirty-editor guard
        // accepts the request. The closed event updates the top-bar state.
        Ok(Some(true))
    } else if close_only.unwrap_or(false) {
        // Outside dismissal must never reopen a popup hidden since the caller's
        // last visibility event. Visible requests still use the dirty-editor guard.
        Ok(Some(false))
    } else if popup_window::latest_stack_popup_request(state).is_some() {
        let Some(intent) = intent else {
            return Ok(Some(false));
        };
        popup_window::reopen_stack_popup_window(app_handle, intent).await?;
        Ok(Some(true))
    } else {
        Ok(None)
    }
}

pub(crate) fn restore_stack_popup_topmost(app_handle: &AppHandle) {
    #[cfg(target_os = "windows")]
    {
        if popup_window::suppress_stack_popup_topmost_restore(app_handle) {
            return;
        }
        if let Ok(hwnd) = stack_popup_owner_hwnd(app_handle) {
            let _ = set_stack_popup_topmost(hwnd, true);
        }
    }
}

#[tauri::command]
#[specta::specta]
pub fn get_stack_popup_request(
    window: WebviewWindow,
    state: State<'_, Mutex<StackPopupWindowState>>,
) -> Result<Option<ShowStackPopupRequest>, IpcError> {
    crate::ipc::policy::authorize(&window, "get_stack_popup_request")?;
    Ok(popup_window::latest_stack_popup_request(state))
}

#[tauri::command]
#[specta::specta]
pub fn begin_stack_popup_focus_loss_hold(
    state: State<'_, Mutex<StackPopupWindowState>>,
) -> Result<(), IpcError> {
    popup_window::begin_stack_popup_focus_hold(&state);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn end_stack_popup_focus_loss_hold(
    app_handle: AppHandle,
    state: State<'_, Mutex<StackPopupWindowState>>,
) -> Result<(), IpcError> {
    popup_window::end_stack_popup_focus_hold(&app_handle, &state);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn resize_stack_popup(
    window: WebviewWindow,
    app_handle: AppHandle,
    width: f64,
    height: f64,
    persist: bool,
) -> Result<StackPopupLogicalSize, IpcError> {
    crate::ipc::policy::authorize(&window, "resize_stack_popup")?;
    let _admission = crate::graceful_exit::admit_mutation(&app_handle)?;
    (popup_window::resize_stack_popup_window(app_handle, width, height, persist))
        .map_err(IpcError::from)
}

#[tauri::command]
#[specta::specta]
pub async fn read_stack_folder(
    window: tauri::WebviewWindow,
    path: String,
    offset: crate::ipc::wire::SafeUsize,
    limit: Option<crate::ipc::wire::SafeUsize>,
    session_id: Option<String>,
) -> Result<StackFolderPage, IpcError> {
    crate::ipc::policy::authorize(&window, "read_stack_folder")?;
    let (offset, limit) = (offset.0, limit.map(|limit| limit.0));
    (crate::ipc::blocking::run_blocking("read_stack_folder", move || {
        read_stack_folder_blocking(path, offset, limit, session_id)
    })
    .await)
        .map_err(IpcError::from)
}

fn read_stack_folder_blocking(
    path: String,
    offset: usize,
    limit: Option<usize>,
    session_id: Option<String>,
) -> Result<StackFolderPage, String> {
    let candidate = PathBuf::from(&path);
    let folder = if candidate.is_dir() {
        paths::normalize_existing_dir(&path)?
    } else {
        candidate.to_string_lossy().to_string()
    };
    paging::read_stack_folder_page_with_session(
        &folder,
        session_id.as_deref(),
        offset,
        limit.unwrap_or(paging::DEFAULT_PAGE_LIMIT),
    )
}

/// Text editor baseline conflicts: the file changed under the editor, so the caller must
/// reload before saving. They travel as the `stale` code; the renderer branches on it.
pub(crate) const TEXT_CHANGED_ON_DISK: &str = "Text file changed on disk; reload before saving";
pub(crate) const TEXT_CHANGED_DURING_SAVE: &str =
    "Text file changed during save; reload before saving";
pub(crate) const TEXT_TARGET_CHANGED: &str = "Text file target changed while opening";

fn text_file_error(message: String) -> IpcError {
    if [
        TEXT_CHANGED_ON_DISK,
        TEXT_CHANGED_DURING_SAVE,
        TEXT_TARGET_CHANGED,
    ]
    .contains(&message.as_str())
    {
        IpcError::stale(message)
    } else {
        IpcError::from(message)
    }
}

#[tauri::command]
#[specta::specta]
pub async fn read_stack_basic_text_file(
    window: WebviewWindow,
    path: String,
) -> Result<StackBasicTextFile, IpcError> {
    crate::ipc::policy::authorize(&window, "read_stack_basic_text_file")?;

    let admission = crate::graceful_exit::admit_mutation(window.app_handle())?;
    (tauri::async_runtime::spawn_blocking(move || {
        let _admission = admission;
        read_stack_basic_text_file_blocking(&path)
    })
    .await
    .map_err(|_| "Text file read task failed".to_string())?)
    .map_err(text_file_error)
}

fn read_stack_basic_text_file_blocking(path: &str) -> Result<StackBasicTextFile, String> {
    read_stack_basic_text_file_with_open_hook(path, || {})
}

fn read_stack_basic_text_file_with_open_hook(
    path: &str,
    after_open: impl FnOnce(),
) -> Result<StackBasicTextFile, String> {
    let candidate = paths::resolve_stack_path_candidate(path);
    let mut file = open_stack_basic_text_file(&candidate)?;
    after_open();
    let metadata = file
        .metadata()
        .map_err(|_| "Text file metadata is unavailable".to_string())?;
    if !metadata.file_type().is_file() || is_reparse_point(&metadata) {
        return Err("Text file target is not a regular file".to_string());
    }
    if metadata.len() > STACK_BASIC_TEXT_FILE_MAX_BYTES {
        return Err("Text file exceeds the 1 MiB limit".to_string());
    }

    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    Read::by_ref(&mut file)
        .take(STACK_BASIC_TEXT_FILE_MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "Text file could not be read".to_string())?;
    if bytes.len() as u64 > STACK_BASIC_TEXT_FILE_MAX_BYTES {
        return Err("Text file exceeds the 1 MiB limit".to_string());
    }
    if bytes.contains(&0) {
        return Err("Text file contains embedded NUL data".to_string());
    }
    let byte_length = bytes.len() as u64;
    let content =
        String::from_utf8(bytes).map_err(|_| "Text file is not valid UTF-8".to_string())?;
    Ok(StackBasicTextFile {
        path: stack_basic_text_file_final_path(&file, &candidate)?,
        content,
        byte_length,
        identity: stack_basic_text_file_identity(&file)?,
    })
}

#[tauri::command]
#[specta::specta]
pub async fn save_stack_basic_text_file(
    window: WebviewWindow,
    path: String,
    content: String,
    expected_content: String,
    expected_identity: String,
) -> Result<StackBasicTextFile, IpcError> {
    crate::ipc::policy::authorize(&window, "save_stack_basic_text_file")?;

    let admission = crate::graceful_exit::admit_mutation(window.app_handle())?;
    (tauri::async_runtime::spawn_blocking(move || {
        let _admission = admission;
        save_stack_basic_text_file_blocking(&path, &content, &expected_content, &expected_identity)
    })
    .await
    .map_err(|_| "Text file save task failed".to_string())?)
    .map_err(text_file_error)
}

fn save_stack_basic_text_file_blocking(
    path: &str,
    content: &str,
    expected_content: &str,
    expected_identity: &str,
) -> Result<StackBasicTextFile, String> {
    save_stack_basic_text_file_with_hooks(
        path,
        content,
        expected_content,
        expected_identity,
        |stage, contents| stage.write_all(contents),
        || {},
    )
}

/// Stages replacement bytes before opening the target for publication. The hooks keep the
/// production path and failure tests on the same staging/revalidation sequence.
fn save_stack_basic_text_file_with_hooks<W, P>(
    path: &str,
    content: &str,
    expected_content: &str,
    expected_identity: &str,
    write_stage: W,
    before_revalidate: P,
) -> Result<StackBasicTextFile, String>
where
    W: FnOnce(&mut fs::File, &[u8]) -> std::io::Result<()>,
    P: FnOnce(),
{
    validate_stack_basic_text_content(content)?;
    validate_stack_basic_text_content(expected_content)?;
    if expected_identity.is_empty() {
        return Err("Text file identity is unavailable; reload before saving".to_string());
    }

    let candidate = paths::resolve_stack_path_candidate(path);
    let parent = candidate
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .ok_or_else(|| "Text file parent is unavailable".to_string())?;
    let (mut staging, mut stage_file) = create_stack_basic_text_staging(parent)?;
    write_stage(&mut stage_file, content.as_bytes())
        .map_err(|_| "Text file could not be saved".to_string())?;
    stage_file
        .sync_all()
        .map_err(|_| "Text file could not be saved".to_string())?;
    drop(stage_file);

    // On Windows this handle excludes new write sharing while still allowing our atomic
    // replacement; on other platforms the immediate named-target revalidation below bounds
    // the basic-save check-to-publish window without claiming a conditional OS publish.
    let mut target_guard = open_stack_basic_text_file_for_save(&candidate)?;
    stack_basic_text_file_matches(&mut target_guard, expected_identity, expected_content)?;

    before_revalidate();
    let mut current_target = open_stack_basic_text_file(&candidate)?;
    stack_basic_text_file_matches(&mut current_target, expected_identity, expected_content)?;

    publish_stack_basic_text_staging(&staging.path, &candidate)?;
    staging.disarm();
    let mut published_target = open_stack_basic_text_file(&candidate)?;
    let published_identity = stack_basic_text_file_identity(&published_target)?;
    if read_stack_basic_text_file_content(&mut published_target)? != content {
        return Err(TEXT_CHANGED_DURING_SAVE.to_string());
    }
    Ok(StackBasicTextFile {
        path: stack_basic_text_file_final_path(&published_target, &candidate)?,
        content: content.to_string(),
        byte_length: content.len() as u64,
        identity: published_identity,
    })
}

struct StackBasicTextStaging {
    path: PathBuf,
    armed: bool,
}

impl StackBasicTextStaging {
    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for StackBasicTextStaging {
    fn drop(&mut self) {
        if self.armed {
            let _ = fs::remove_file(&self.path);
        }
    }
}

fn create_stack_basic_text_staging(
    parent: &Path,
) -> Result<(StackBasicTextStaging, fs::File), String> {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or_default();
    for attempt in 0..32_u8 {
        let path = parent.join(format!(
            ".jasonshell-stack-save-{}-{nonce:x}-{attempt:x}",
            std::process::id()
        ));
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(file) => {
                return Ok((StackBasicTextStaging { path, armed: true }, file));
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => return Err("Text file could not be saved".to_string()),
        }
    }
    Err("Text file could not be saved".to_string())
}

fn stack_basic_text_file_matches(
    file: &mut fs::File,
    expected_identity: &str,
    expected_content: &str,
) -> Result<(), String> {
    let identity = stack_basic_text_file_identity(file)?;
    if identity != expected_identity
        || read_stack_basic_text_file_content(file)? != expected_content
    {
        return Err(TEXT_CHANGED_ON_DISK.to_string());
    }
    Ok(())
}

fn read_stack_basic_text_file_content(file: &mut fs::File) -> Result<String, String> {
    let metadata = file
        .metadata()
        .map_err(|_| "Text file metadata is unavailable".to_string())?;
    if !metadata.file_type().is_file() || is_reparse_point(&metadata) {
        return Err("Text file target is not a regular file".to_string());
    }
    if metadata.len() > STACK_BASIC_TEXT_FILE_MAX_BYTES {
        return Err("Text file exceeds the 1 MiB limit".to_string());
    }
    file.seek(SeekFrom::Start(0))
        .map_err(|_| "Text file could not be read".to_string())?;
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    Read::by_ref(file)
        .take(STACK_BASIC_TEXT_FILE_MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "Text file could not be read".to_string())?;
    if bytes.len() as u64 > STACK_BASIC_TEXT_FILE_MAX_BYTES {
        return Err("Text file exceeds the 1 MiB limit".to_string());
    }
    if bytes.contains(&0) {
        return Err("Text file contains embedded NUL data".to_string());
    }
    String::from_utf8(bytes).map_err(|_| "Text file is not valid UTF-8".to_string())
}

#[cfg(target_os = "windows")]
fn publish_stack_basic_text_staging(staging: &Path, target: &Path) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::{ReplaceFileW, REPLACEFILE_WRITE_THROUGH};

    let staging = staging
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect::<Vec<_>>();
    let target = target
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect::<Vec<_>>();
    // SAFETY: both same-parent paths are NUL-terminated and remain live for the replacement.
    unsafe {
        ReplaceFileW(
            PCWSTR(target.as_ptr()),
            PCWSTR(staging.as_ptr()),
            None,
            REPLACEFILE_WRITE_THROUGH,
            None,
            None,
        )
    }
    .map_err(|_| "Text file could not be saved".to_string())
}

#[cfg(not(target_os = "windows"))]
fn publish_stack_basic_text_staging(staging: &Path, target: &Path) -> Result<(), String> {
    fs::rename(staging, target).map_err(|_| "Text file could not be saved".to_string())
}

fn validate_stack_basic_text_content(content: &str) -> Result<(), String> {
    if content.len() as u64 > STACK_BASIC_TEXT_FILE_MAX_BYTES {
        return Err("Text file exceeds the 1 MiB limit".to_string());
    }
    if content.as_bytes().contains(&0) {
        return Err("Text file contains embedded NUL data".to_string());
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn open_stack_basic_text_file(path: &Path) -> Result<fs::File, String> {
    use std::os::windows::fs::OpenOptionsExt;

    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    let mut options = fs::OpenOptions::new();
    options
        .read(true)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT);
    options
        .open(path)
        .map_err(|_| "Text file could not be opened".to_string())
}

#[cfg(target_os = "windows")]
fn open_stack_basic_text_file_for_save(path: &Path) -> Result<fs::File, String> {
    use std::os::windows::fs::OpenOptionsExt;

    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const FILE_SHARE_READ: u32 = 0x0000_0001;
    const FILE_SHARE_DELETE: u32 = 0x0000_0004;
    let mut options = fs::OpenOptions::new();
    options
        .read(true)
        .write(true)
        // Keep delete sharing for ReplaceFileW, but exclude new write sharing during the
        // check/revalidate/publish interval so normal Windows writers fail rather than race.
        .share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT);
    options
        .open(path)
        .map_err(|_| "Text file could not be opened".to_string())
}

#[cfg(not(target_os = "windows"))]
fn open_stack_basic_text_file(path: &Path) -> Result<fs::File, String> {
    let before = fs::symlink_metadata(path).map_err(|_| "Text file is unavailable".to_string())?;
    if before.file_type().is_symlink() || !before.file_type().is_file() {
        return Err("Text file target is not a regular file".to_string());
    }
    let file = fs::File::open(path).map_err(|_| "Text file could not be opened".to_string())?;
    let after = fs::symlink_metadata(path).map_err(|_| "Text file is unavailable".to_string())?;
    if after.file_type().is_symlink() || !same_file_identity(&before, &after, &file)? {
        return Err(TEXT_TARGET_CHANGED.to_string());
    }
    Ok(file)
}

#[cfg(not(target_os = "windows"))]
fn open_stack_basic_text_file_for_save(path: &Path) -> Result<fs::File, String> {
    let before = fs::symlink_metadata(path).map_err(|_| "Text file is unavailable".to_string())?;
    if before.file_type().is_symlink() || !before.file_type().is_file() {
        return Err("Text file target is not a regular file".to_string());
    }
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .map_err(|_| "Text file could not be opened".to_string())?;
    let after = fs::symlink_metadata(path).map_err(|_| "Text file is unavailable".to_string())?;
    if after.file_type().is_symlink() || !same_file_identity(&before, &after, &file)? {
        return Err(TEXT_TARGET_CHANGED.to_string());
    }
    Ok(file)
}

#[cfg(unix)]
fn same_file_identity(
    before: &fs::Metadata,
    after: &fs::Metadata,
    file: &fs::File,
) -> Result<bool, String> {
    use std::os::unix::fs::MetadataExt;

    let opened = file
        .metadata()
        .map_err(|_| "Text file metadata is unavailable".to_string())?;
    Ok(before.dev() == after.dev()
        && before.ino() == after.ino()
        && after.dev() == opened.dev()
        && after.ino() == opened.ino())
}

#[cfg(all(not(target_os = "windows"), not(unix)))]
fn same_file_identity(
    _before: &fs::Metadata,
    _after: &fs::Metadata,
    _file: &fs::File,
) -> Result<bool, String> {
    Ok(false)
}

#[cfg(target_os = "windows")]
fn stack_basic_text_file_final_path(file: &fs::File, _candidate: &Path) -> Result<String, String> {
    use std::ffi::c_void;
    use std::os::windows::io::AsRawHandle;

    #[link(name = "kernel32")]
    extern "system" {
        fn GetFinalPathNameByHandleW(
            file: *mut c_void,
            path: *mut u16,
            length: u32,
            flags: u32,
        ) -> u32;
    }

    let mut path = vec![0u16; 32_768];
    // SAFETY: handle remains owned/live for call; buffer is writable and length-matched.
    let length = unsafe {
        GetFinalPathNameByHandleW(
            file.as_raw_handle(),
            path.as_mut_ptr(),
            path.len() as u32,
            0,
        )
    } as usize;
    if length == 0 || length >= path.len() {
        return Err("Text file identity is unavailable".to_string());
    }
    path.truncate(length);
    let value =
        String::from_utf16(&path).map_err(|_| "Text file identity is unavailable".to_string())?;
    Ok(paths::stack_display_path_string(&value))
}

#[cfg(not(target_os = "windows"))]
fn stack_basic_text_file_final_path(file: &fs::File, candidate: &Path) -> Result<String, String> {
    #[cfg(target_os = "linux")]
    {
        use std::os::fd::AsRawFd;
        let handle_path = PathBuf::from(format!("/proc/self/fd/{}", file.as_raw_fd()));
        return fs::canonicalize(handle_path)
            .map(|path| path.to_string_lossy().into_owned())
            .map_err(|_| "Text file identity is unavailable".to_string());
    }
    #[cfg(not(target_os = "linux"))]
    {
        candidate
            .canonicalize()
            .map(|path| path.to_string_lossy().into_owned())
            .map_err(|_| "Text file identity is unavailable".to_string())
    }
}

#[cfg(target_os = "windows")]
fn stack_basic_text_file_identity(file: &fs::File) -> Result<String, String> {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::{
        Foundation::HANDLE,
        Storage::FileSystem::{GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION},
    };

    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: file owns a live handle and info is a correctly sized writable structure.
    unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info) }
        .map_err(|_| "Text file identity is unavailable".to_string())?;
    Ok(format!(
        "windows:{:08x}:{:08x}{:08x}",
        info.dwVolumeSerialNumber, info.nFileIndexHigh, info.nFileIndexLow
    ))
}

#[cfg(unix)]
fn stack_basic_text_file_identity(file: &fs::File) -> Result<String, String> {
    use std::os::unix::fs::MetadataExt;

    let metadata = file
        .metadata()
        .map_err(|_| "Text file identity is unavailable".to_string())?;
    Ok(format!("unix:{:x}:{:x}", metadata.dev(), metadata.ino()))
}

#[cfg(all(not(target_os = "windows"), not(unix)))]
fn stack_basic_text_file_identity(_file: &fs::File) -> Result<String, String> {
    Err("Text file identity is unavailable".to_string())
}

#[cfg(target_os = "windows")]
fn is_reparse_point(metadata: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    metadata.file_attributes() & 0x400 != 0
}

#[cfg(not(target_os = "windows"))]
fn is_reparse_point(_metadata: &fs::Metadata) -> bool {
    false
}

#[tauri::command]
#[specta::specta]
pub async fn start_stack_folder_watch(
    window: WebviewWindow,
    path: String,
) -> Result<folder_watch::StackFolderWatch, IpcError> {
    crate::ipc::policy::authorize(&window, "start_stack_folder_watch")?;
    (folder_watch::start(window, path).await).map_err(IpcError::from)
}

#[tauri::command]
#[specta::specta]
pub async fn stop_stack_folder_watch(
    window: WebviewWindow,
    watch_id: String,
) -> Result<(), IpcError> {
    crate::ipc::policy::authorize(&window, "stop_stack_folder_watch")?;
    (folder_watch::stop(window, watch_id).await).map_err(IpcError::from)
}

#[tauri::command]
#[specta::specta]
pub async fn get_stack_git_context(
    window: WebviewWindow,
    path: String,
) -> Result<Option<StackGitContext>, IpcError> {
    crate::ipc::policy::authorize(&window, "get_stack_git_context")?;
    let admission = crate::graceful_exit::admit_mutation(window.app_handle())?;
    (retain_stack_mutation(
        admission,
        git_status::stack_git_context_for_path_async(path),
    )
    .await)
        .map_err(IpcError::from)
}

#[tauri::command]
#[specta::specta]
pub async fn get_stack_git_summary(
    window: WebviewWindow,
    path: String,
) -> Result<Option<StackGitStatus>, IpcError> {
    crate::ipc::policy::authorize(&window, "get_stack_git_summary")?;
    let admission = crate::graceful_exit::admit_mutation(window.app_handle())?;
    (retain_stack_mutation(
        admission,
        git_status::stack_git_summary_for_path_async(path),
    )
    .await)
        .map_err(IpcError::from)
}

#[tauri::command]
#[specta::specta]
pub async fn get_stack_git_metadata(
    window: WebviewWindow,
    path: String,
) -> Result<Option<StackGitMetadata>, IpcError> {
    crate::ipc::policy::authorize(&window, "get_stack_git_metadata")?;
    let admission = crate::graceful_exit::admit_mutation(window.app_handle())?;
    (retain_stack_mutation(
        admission,
        git_status::stack_git_metadata_for_path_async(path),
    )
    .await)
        .map_err(IpcError::from)
}

#[tauri::command]
#[specta::specta]
pub async fn get_stack_git_status(
    window: WebviewWindow,
    path: String,
) -> Result<Option<StackGitStatus>, IpcError> {
    crate::ipc::policy::authorize(&window, "get_stack_git_status")?;
    let admission = crate::graceful_exit::admit_mutation(window.app_handle())?;
    (retain_stack_mutation(admission, git_status::stack_git_status_for_path_async(path)).await)
        .map_err(IpcError::from)
}

#[tauri::command]
#[specta::specta]
pub async fn open_stack_git_remote_url(window: WebviewWindow, url: String) -> Result<(), IpcError> {
    crate::ipc::policy::authorize(&window, "open_stack_git_remote_url")?;
    (crate::ipc::blocking::run_blocking("open_stack_git_remote_url", move || {
        open_stack_git_remote_url_blocking(url)
    })
    .await)
        .map_err(IpcError::from)
}

fn open_stack_git_remote_url_blocking(url: String) -> Result<(), String> {
    open_stack_git_remote_url_native(&validate_stack_git_remote_url(&url)?)
}

fn validate_stack_git_remote_url(url: &str) -> Result<String, String> {
    let trimmed = url.trim();
    if trimmed.is_empty() || trimmed.contains('\0') || trimmed.chars().any(char::is_whitespace) {
        return Err("Git remote URL is invalid".to_string());
    }

    let rest = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
        .ok_or_else(|| "Git remote URL must use http or https".to_string())?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.is_empty() || authority.contains('@') {
        return Err("Git remote URL must not include credentials".to_string());
    }

    Ok(trimmed.to_string())
}

#[cfg(target_os = "windows")]
fn open_stack_git_remote_url_native(url: &str) -> Result<(), String> {
    // ShellExecute may show a prompt or load protocol handlers: bounded interactive STA.
    let url = url.to_owned();
    crate::ipc::workers::run_interactive_blocking("open_stack_git_remote_url", move || {
        open_stack_git_remote_url_on_sta(&url)
    })
}

#[cfg(target_os = "windows")]
fn open_stack_git_remote_url_on_sta(url: &str) -> Result<(), String> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    fn to_wide(value: &OsStr) -> Vec<u16> {
        value.encode_wide().chain(std::iter::once(0)).collect()
    }

    let url_wide = to_wide(OsStr::new(url));
    let result = unsafe {
        ShellExecuteW(
            Some(HWND::default()),
            None,
            PCWSTR(url_wide.as_ptr()),
            None,
            None,
            SW_SHOWNORMAL,
        )
    };
    let code = result.0 as isize;
    if code <= 32 {
        return Err(format!(
            "ShellExecuteW failed to open git remote URL with code {code}"
        ));
    }
    Ok(())
}

#[cfg(not(target_os = "windows"))]
fn open_stack_git_remote_url_native(_url: &str) -> Result<(), String> {
    Err("Opening git remote URLs is only supported on Windows".to_string())
}

/// The runtime-owned async worker retains BOTH admission and the delegated
/// blocking worker's JoinHandle. Dropping an IPC future never cancels this task
/// or releases the reservation while Git/filesystem effects are still running.
async fn retain_stack_mutation<T, E, F>(
    admission: crate::graceful_exit::Admission,
    effect: F,
) -> Result<T, E>
where
    T: Send + 'static,
    E: From<String> + Send + 'static,
    F: std::future::Future<Output = Result<T, E>> + Send + 'static,
{
    tauri::async_runtime::spawn(async move {
        let _admission = admission;
        effect.await
    })
    .await
    .map_err(|_| E::from("Stack mutation worker completion unavailable".to_string()))?
}

#[tauri::command]
#[specta::specta]
pub async fn stack_git_add_paths(
    window: WebviewWindow,
    request: StackGitStageRequest,
) -> Result<StackGitOperationResult, IpcError> {
    crate::ipc::policy::authorize(&window, "stack_git_add_paths")?;
    let admission = crate::graceful_exit::admit_mutation(window.app_handle())?;
    (retain_stack_mutation(admission, git_status::stack_git_add_paths_async(request)).await)
        .map_err(IpcError::from)
}

#[tauri::command]
#[specta::specta]
pub async fn stack_git_ignore_path(
    window: WebviewWindow,
    request: StackGitIgnorePathRequest,
) -> Result<StackGitOperationResult, IpcError> {
    crate::ipc::policy::authorize(&window, "stack_git_ignore_path")?;
    let admission = crate::graceful_exit::admit_mutation(window.app_handle())?;
    (retain_stack_mutation(admission, git_status::stack_git_ignore_path_async(request)).await)
        .map_err(IpcError::from)
}

#[tauri::command]
#[specta::specta]
pub async fn stack_git_unstage_paths(
    window: WebviewWindow,
    request: StackGitStageRequest,
) -> Result<StackGitOperationResult, IpcError> {
    crate::ipc::policy::authorize(&window, "stack_git_unstage_paths")?;
    let admission = crate::graceful_exit::admit_mutation(window.app_handle())?;
    (retain_stack_mutation(
        admission,
        git_status::stack_git_unstage_paths_async(request),
    )
    .await)
        .map_err(IpcError::from)
}

#[tauri::command]
#[specta::specta]
pub async fn stack_git_revert_paths(
    window: WebviewWindow,
    request: StackGitRevertRequest,
) -> Result<StackGitOperationResult, IpcError> {
    crate::ipc::policy::authorize(&window, "stack_git_revert_paths")?;
    let admission = crate::graceful_exit::admit_mutation(window.app_handle())?;
    (retain_stack_mutation(admission, git_status::stack_git_revert_paths_async(request)).await)
        .map_err(IpcError::from)
}

#[tauri::command]
#[specta::specta]
pub async fn stack_git_diff(
    window: WebviewWindow,
    request: StackGitDiffRequest,
) -> Result<StackGitDiff, IpcError> {
    crate::ipc::policy::authorize(&window, "stack_git_diff")?;
    let admission = crate::graceful_exit::admit_mutation(window.app_handle())?;
    (retain_stack_mutation(admission, git_status::stack_git_diff_async(request)).await)
        .map_err(IpcError::from)
}

#[tauri::command]
#[specta::specta]
pub async fn stack_git_stashes(
    window: WebviewWindow,
    folder_path: String,
) -> Result<StackGitStashes, IpcError> {
    crate::ipc::policy::authorize(&window, "stack_git_stashes")?;
    let admission = crate::graceful_exit::admit_mutation(window.app_handle())?;
    (retain_stack_mutation(admission, git_status::stack_git_stashes_async(folder_path)).await)
        .map_err(IpcError::from)
}

#[tauri::command]
#[specta::specta]
pub async fn stack_git_stash(
    window: WebviewWindow,
    request: StackGitStashRequest,
) -> Result<StackGitOperationResult, IpcError> {
    crate::ipc::policy::authorize(&window, "stack_git_stash")?;
    let admission = crate::graceful_exit::admit_mutation(window.app_handle())?;
    (retain_stack_mutation(admission, git_status::stack_git_stash_async(request)).await)
        .map_err(IpcError::from)
}

#[tauri::command]
#[specta::specta]
pub async fn stack_git_stash_apply(
    window: WebviewWindow,
    request: StackGitStashRefRequest,
) -> Result<StackGitOperationResult, IpcError> {
    crate::ipc::policy::authorize(&window, "stack_git_stash_apply")?;
    let admission = crate::graceful_exit::admit_mutation(window.app_handle())?;
    (retain_stack_mutation(admission, git_status::stack_git_stash_apply_async(request)).await)
        .map_err(IpcError::from)
}

#[tauri::command]
#[specta::specta]
pub async fn stack_git_stash_pop(
    window: WebviewWindow,
    request: StackGitStashRefRequest,
) -> Result<StackGitOperationResult, IpcError> {
    crate::ipc::policy::authorize(&window, "stack_git_stash_pop")?;
    let admission = crate::graceful_exit::admit_mutation(window.app_handle())?;
    (retain_stack_mutation(admission, git_status::stack_git_stash_pop_async(request)).await)
        .map_err(IpcError::from)
}

#[tauri::command]
#[specta::specta]
pub async fn stack_git_stash_drop(
    window: WebviewWindow,
    request: StackGitStashRefRequest,
) -> Result<StackGitOperationResult, IpcError> {
    crate::ipc::policy::authorize(&window, "stack_git_stash_drop")?;
    let admission = crate::graceful_exit::admit_mutation(window.app_handle())?;
    (retain_stack_mutation(admission, git_status::stack_git_stash_drop_async(request)).await)
        .map_err(IpcError::from)
}

/// SEC-03: records the user's explicit in-memory trust decision for a repository
/// using the single-use token issued with a `repositoryTrustRequired` denial.
#[tauri::command]
#[specta::specta]
pub async fn trust_stack_git_repository(
    window: WebviewWindow,
    path: String,
    trust_token: String,
) -> Result<(), IpcError> {
    crate::ipc::policy::authorize(&window, "trust_stack_git_repository")?;
    tauri::async_runtime::spawn_blocking(move || git_trust::trust_repository(&path, &trust_token))
        .await
        .map_err(|error| {
            IpcError::internal(format!("Failed to join repository trust task: {error}"))
        })?
}

#[tauri::command]
#[specta::specta]
pub async fn stack_git_commit(
    window: WebviewWindow,
    request: StackGitCommitRequest,
) -> Result<StackGitOperationResult, IpcError> {
    crate::ipc::policy::authorize(&window, "stack_git_commit")?;
    let admission = crate::graceful_exit::admit_mutation(window.app_handle())?;
    (retain_stack_mutation(admission, git_status::stack_git_commit_async(request)).await)
        .map_err(IpcError::from)
}

#[tauri::command]
#[specta::specta]
pub async fn stack_git_commit_files(
    window: WebviewWindow,
    request: StackGitCommitFilesRequest,
) -> Result<StackGitCommitFiles, IpcError> {
    crate::ipc::policy::authorize(&window, "stack_git_commit_files")?;
    let admission = crate::graceful_exit::admit_mutation(window.app_handle())?;
    (retain_stack_mutation(admission, git_status::stack_git_commit_files_async(request)).await)
        .map_err(IpcError::from)
}

#[tauri::command]
#[specta::specta]
pub async fn stack_git_commit_file_diff(
    window: WebviewWindow,
    request: StackGitCommitFileDiffRequest,
) -> Result<StackGitCommitFileDiff, IpcError> {
    crate::ipc::policy::authorize(&window, "stack_git_commit_file_diff")?;
    let admission = crate::graceful_exit::admit_mutation(window.app_handle())?;
    (retain_stack_mutation(
        admission,
        git_status::stack_git_commit_file_diff_async(request),
    )
    .await)
        .map_err(IpcError::from)
}

#[tauri::command]
#[specta::specta]
pub async fn stack_git_stash_files(
    window: WebviewWindow,
    request: StackGitStashFilesRequest,
) -> Result<StackGitStashFiles, IpcError> {
    crate::ipc::policy::authorize(&window, "stack_git_stash_files")?;
    let admission = crate::graceful_exit::admit_mutation(window.app_handle())?;
    (retain_stack_mutation(admission, git_status::stack_git_stash_files_async(request)).await)
        .map_err(IpcError::from)
}

#[tauri::command]
#[specta::specta]
pub async fn stack_git_stash_file_diff(
    window: WebviewWindow,
    request: StackGitStashFileDiffRequest,
) -> Result<StackGitStashFileDiff, IpcError> {
    crate::ipc::policy::authorize(&window, "stack_git_stash_file_diff")?;
    let admission = crate::graceful_exit::admit_mutation(window.app_handle())?;
    (retain_stack_mutation(
        admission,
        git_status::stack_git_stash_file_diff_async(request),
    )
    .await)
        .map_err(IpcError::from)
}

#[tauri::command]
#[specta::specta]
pub async fn stack_git_log(
    window: WebviewWindow,
    request: StackGitLogRequest,
) -> Result<StackGitLog, IpcError> {
    crate::ipc::policy::authorize(&window, "stack_git_log")?;
    let admission = crate::graceful_exit::admit_mutation(window.app_handle())?;
    (retain_stack_mutation(admission, git_status::stack_git_log_async(request)).await)
        .map_err(IpcError::from)
}

#[tauri::command]
#[specta::specta]
pub async fn stack_git_tree(
    window: WebviewWindow,
    request: StackGitTreeRequest,
) -> Result<StackGitTree, IpcError> {
    crate::ipc::policy::authorize(&window, "stack_git_tree")?;
    let admission = crate::graceful_exit::admit_mutation(window.app_handle())?;
    (retain_stack_mutation(admission, git_status::stack_git_tree_async(request)).await)
        .map_err(IpcError::from)
}

#[tauri::command]
#[specta::specta]
pub async fn stack_git_branches(
    window: WebviewWindow,
    path: String,
) -> Result<StackGitBranches, IpcError> {
    crate::ipc::policy::authorize(&window, "stack_git_branches")?;
    let admission = crate::graceful_exit::admit_mutation(window.app_handle())?;
    (retain_stack_mutation(admission, git_status::stack_git_branches_async(path)).await)
        .map_err(IpcError::from)
}

#[tauri::command]
#[specta::specta]
pub async fn stack_git_fetch(
    window: WebviewWindow,
    folder_path: String,
) -> Result<StackGitOperationResult, IpcError> {
    crate::ipc::policy::authorize(&window, "stack_git_fetch")?;
    let admission = crate::graceful_exit::admit_mutation(window.app_handle())?;
    (retain_stack_mutation(admission, git_status::stack_git_fetch_async(folder_path)).await)
        .map_err(IpcError::from)
}

#[tauri::command]
#[specta::specta]
pub async fn stack_git_pull(
    window: WebviewWindow,
    folder_path: String,
) -> Result<StackGitOperationResult, IpcError> {
    crate::ipc::policy::authorize(&window, "stack_git_pull")?;
    let admission = crate::graceful_exit::admit_mutation(window.app_handle())?;
    (retain_stack_mutation(admission, git_status::stack_git_pull_async(folder_path)).await)
        .map_err(IpcError::from)
}

#[tauri::command]
#[specta::specta]
pub async fn stack_git_push(
    window: WebviewWindow,
    folder_path: String,
) -> Result<StackGitOperationResult, IpcError> {
    crate::ipc::policy::authorize(&window, "stack_git_push")?;
    let admission = crate::graceful_exit::admit_mutation(window.app_handle())?;
    (retain_stack_mutation(admission, git_status::stack_git_push_async(folder_path)).await)
        .map_err(IpcError::from)
}

#[tauri::command]
#[specta::specta]
pub async fn stack_git_checkout_branch(
    window: WebviewWindow,
    request: StackGitBranchRequest,
) -> Result<StackGitOperationResult, IpcError> {
    crate::ipc::policy::authorize(&window, "stack_git_checkout_branch")?;
    let admission = crate::graceful_exit::admit_mutation(window.app_handle())?;
    (retain_stack_mutation(
        admission,
        git_status::stack_git_checkout_branch_async(request),
    )
    .await)
        .map_err(IpcError::from)
}

#[tauri::command]
#[specta::specta]
pub async fn stack_git_create_branch(
    window: WebviewWindow,
    request: StackGitBranchRequest,
) -> Result<StackGitOperationResult, IpcError> {
    crate::ipc::policy::authorize(&window, "stack_git_create_branch")?;
    let admission = crate::graceful_exit::admit_mutation(window.app_handle())?;
    (retain_stack_mutation(
        admission,
        git_status::stack_git_create_branch_async(request),
    )
    .await)
        .map_err(IpcError::from)
}

#[tauri::command]
#[specta::specta]
pub async fn stack_git_delete_branch(
    window: WebviewWindow,
    request: StackGitBranchRequest,
) -> Result<StackGitOperationResult, IpcError> {
    crate::ipc::policy::authorize(&window, "stack_git_delete_branch")?;
    let admission = crate::graceful_exit::admit_mutation(window.app_handle())?;
    (retain_stack_mutation(
        admission,
        git_status::stack_git_delete_branch_async(request),
    )
    .await)
        .map_err(IpcError::from)
}

#[tauri::command]
#[specta::specta]
pub async fn suggest_stack_paths(
    window: tauri::WebviewWindow,
    parent_path: String,
    segment: String,
    limit: Option<crate::ipc::wire::SafeUsize>,
) -> Result<Vec<StackPathSuggestion>, IpcError> {
    crate::ipc::policy::authorize(&window, "suggest_stack_paths")?;
    let limit = limit.map(|limit| limit.0);
    (crate::ipc::blocking::run_blocking("suggest_stack_paths", move || {
        suggest_stack_paths_blocking(parent_path, segment, limit)
    })
    .await)
        .map_err(IpcError::from)
}

fn suggest_stack_paths_blocking(
    parent_path: String,
    segment: String,
    limit: Option<usize>,
) -> Result<Vec<StackPathSuggestion>, String> {
    let parent = paths::normalize_existing_dir(&parent_path)
        .map_err(|error| format!("Folder unavailable: {error}"))?;
    let normalized_segment = segment.to_lowercase();
    let max = limit.unwrap_or(20).clamp(1, 50);
    let mut suggestions = Vec::new();
    for entry in
        std::fs::read_dir(&parent).map_err(|error| format!("Folder unavailable: {error}"))?
    {
        let entry = entry.map_err(|error| format!("Folder unavailable: {error}"))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if !normalized_segment.is_empty() && !name.to_lowercase().starts_with(&normalized_segment) {
            continue;
        }
        let path = entry.path();
        // Directory kind comes from the enumeration; only symlink/junction rows
        // are resolved with a per-path stat (same result as `path.is_dir()`).
        let is_dir = match entry.file_type() {
            Ok(file_type) if file_type.is_dir() => true,
            Ok(file_type) if file_type.is_symlink() => path.is_dir(),
            Ok(_) => false,
            Err(_) => path.is_dir(),
        };
        if !is_dir {
            continue;
        }
        suggestions.push(StackPathSuggestion {
            name,
            path: path.to_string_lossy().into_owned(),
        });
    }
    suggestions.sort_by_cached_key(|suggestion| paging::sort_key_for(&suggestion.name));
    suggestions.truncate(max);
    Ok(suggestions)
}

#[tauri::command]
#[specta::specta]
pub async fn resolve_stack_item_icons(
    window: tauri::WebviewWindow,
    paths: Vec<String>,
) -> Result<StackItemIconResolutionBatch, IpcError> {
    crate::ipc::policy::authorize(&window, "resolve_stack_item_icons")?;
    (icons::resolve_stack_item_icons_for_paths_async(paths).await).map_err(IpcError::from)
}

#[tauri::command]
#[specta::specta]
pub async fn open_stack_item(window: WebviewWindow, path: String) -> Result<(), IpcError> {
    crate::ipc::policy::authorize(&window, "open_stack_item")?;
    (crate::ipc::blocking::run_blocking("open_stack_item", move || open_stack_item_blocking(path))
        .await)
        .map_err(IpcError::from)
}

fn open_stack_item_blocking(path: String) -> Result<(), String> {
    let path = paths::normalize_existing_path(&path)?;
    if shell_paths::classify_stack_item_open_route(Path::new(&path))
        == shell_paths::StackItemOpenRoute::AuditedApp
    {
        return shell_paths::launch_app_path_blocking(path);
    }
    shell_paths::open_shell_path_blocking(path)
}

#[tauri::command]
#[specta::specta]
pub async fn open_stack_item_with_picker(
    window: WebviewWindow,
    path: String,
) -> Result<(), IpcError> {
    crate::ipc::policy::authorize(&window, "open_stack_item_with_picker")?;
    (tauri::async_runtime::spawn_blocking(move || {
        let path = paths::normalize_existing_path(&path)?;
        if Path::new(&path).is_dir() {
            return Err("Open with is only available for files".to_string());
        }
        shell_paths::open_shell_path_with_picker(path)
    })
    .await
    .map_err(|error| format!("Failed to join open with picker task: {error}"))?)
    .map_err(IpcError::from)
}

#[tauri::command]
#[specta::specta]
pub async fn list_stack_open_with_candidates(
    window: WebviewWindow,
    path: String,
) -> Result<Vec<StackOpenWithCandidate>, IpcError> {
    crate::ipc::policy::authorize(&window, "list_stack_open_with_candidates")?;
    (tauri::async_runtime::spawn_blocking(move || {
        let path = paths::normalize_existing_path(&path)?;
        if Path::new(&path).is_dir() {
            return Err("Open with is only available for files".to_string());
        }
        open_with::open_with_candidates_for_path(Path::new(&path))
    })
    .await
    .map_err(|error| format!("Failed to join open with candidate task: {error}"))?)
    .map_err(IpcError::from)
}

#[tauri::command]
#[specta::specta]
pub async fn open_stack_item_with_app(
    window: WebviewWindow,
    path: String,
    app_id: String,
) -> Result<(), IpcError> {
    crate::ipc::policy::authorize(&window, "open_stack_item_with_app")?;
    (tauri::async_runtime::spawn_blocking(move || {
        let path = paths::normalize_existing_path(&path)?;
        if Path::new(&path).is_dir() {
            return Err("Open with is only available for files".to_string());
        }
        open_with::open_with_app(Path::new(&path), &app_id)
    })
    .await
    .map_err(|error| format!("Failed to join open with app task: {error}"))?)
    .map_err(IpcError::from)
}

#[tauri::command]
#[specta::specta]
pub async fn rename_stack_item(
    window: WebviewWindow,
    path: String,
    new_name: String,
) -> Result<StackItem, IpcError> {
    crate::ipc::policy::authorize(&window, "rename_stack_item")?;
    let admission = crate::graceful_exit::admit_mutation(window.app_handle())?;
    (crate::ipc::blocking::run_blocking("rename_stack_item", move || {
        let _admission = admission;
        rename_stack_item_blocking(path, new_name)
    })
    .await)
        .map_err(IpcError::from)
}

fn rename_stack_item_blocking(path: String, new_name: String) -> Result<StackItem, String> {
    file_ops::rename_stack_item_path(path, new_name)
}

/// Copy/cut publish the native clipboard (OLE) and the internal snapshot; one lane
/// keeps a copy followed by a cut (or the reverse) in invocation order.
static CLIPBOARD_LANE: std::sync::LazyLock<crate::ipc::lane::KeyedLane> =
    std::sync::LazyLock::new(crate::ipc::lane::KeyedLane::new);
const CLIPBOARD_LANE_KEY: &str = "clipboard";

#[tauri::command]
#[specta::specta]
pub async fn copy_stack_items(window: WebviewWindow, paths: Vec<String>) -> Result<(), IpcError> {
    crate::ipc::policy::authorize(&window, "copy_stack_items")?;
    let admission = crate::graceful_exit::admit_mutation(window.app_handle())?;
    (CLIPBOARD_LANE
        .run(CLIPBOARD_LANE_KEY, "copy_stack_items", move || {
            let _admission = admission;
            let state = window.state::<Mutex<StackTransferState>>();
            clipboard::set_stack_clipboard(&window, &state, models::ClipboardMode::Copy, paths)
        })
        .await)
        .map_err(IpcError::from)
}

#[tauri::command]
#[specta::specta]
pub async fn start_stack_file_drag(
    window: WebviewWindow,
    app_handle: AppHandle,
    state: State<'_, Mutex<StackPopupWindowState>>,
    paths: Vec<String>,
) -> Result<StackNativeDragOutcome, IpcError> {
    crate::ipc::policy::authorize(&window, "start_stack_file_drag")?;
    let started = std::time::Instant::now();
    let admission = crate::graceful_exit::admit_mutation(&app_handle)?;
    let request_id = format!(
        "stack-drag-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    );
    let item_count = paths.len();
    let outcome = |result: native_drag::NativeDragResult| StackNativeDragOutcome {
        request_id: request_id.clone(),
        item_count,
        status: result.status,
        effect: result.effect,
        duration_ms: started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64,
        mechanism: native_drag::native_drag_mechanism().to_string(),
        stage: result.stage,
        message: result.message,
    };
    let normalized = crate::ipc::blocking::run_blocking("start_stack_file_drag", move || {
        native_drag::normalize_drag_paths(paths)
    })
    .await;
    let paths = match normalized {
        Ok(paths) => paths,
        Err(_) => {
            return Ok(outcome(native_drag::NativeDragResult::new(
                "failed",
                "none",
                Some("paths"),
                Some("Drag items unavailable".into()),
            )))
        }
    };
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (app_handle, state, window, paths);
        return Ok(outcome(native_drag::NativeDragResult::new(
            "unsupported",
            "none",
            Some("platform"),
            Some("Native drag requires Windows".into()),
        )));
    }
    #[cfg(target_os = "windows")]
    {
        let owner = stack_popup_owner_hwnd(&app_handle)?.0 as isize;
        if window.hwnd().ok().map(|hwnd| hwnd.0 as isize) != Some(owner) {
            return Err("Stack popup drag owner unavailable".into());
        }
        {
            let mut guard = state.lock_or_recover();
            if guard.native_drag_active || guard.local_drop_hiding {
                return Ok(outcome(native_drag::NativeDragResult::new(
                    "cancelled",
                    "none",
                    Some("already-active"),
                    None,
                )));
            }
            guard.native_drag_active = true;
            guard.local_drop_generation = guard.local_drop_generation.wrapping_add(1);
            guard.native_drop = None;
        }
        let (sender, receiver) = std::sync::mpsc::sync_channel(1);
        let ui_app = app_handle.clone();
        let dispatch = app_handle.run_on_main_thread(move || {
            let _admission = admission;
            let hold = popup_window::NativeDragHold::new(ui_app.clone());
            let result = match stack_popup_owner_hwnd(&ui_app) {
                Ok(hwnd) if hwnd.0 as isize == owner => {
                    match set_stack_popup_topmost(hwnd, false) {
                        Ok(()) => native_drag::start_native_file_drag(&paths, hwnd),
                        Err(_) => native_drag::NativeDragResult::new(
                            "failed",
                            "none",
                            Some("demote"),
                            Some("Failed to lower Stack popup during drag".into()),
                        ),
                    }
                }
                _ => native_drag::NativeDragResult::new(
                    "failed",
                    "none",
                    Some("owner-hwnd"),
                    Some("Stack popup drag owner unavailable".into()),
                ),
            };
            drop(hold);
            let _ = sender.send(result);
        });
        if dispatch.is_err() {
            state.lock_or_recover().native_drag_active = false;
            return Ok(outcome(native_drag::NativeDragResult::new(
                "failed",
                "none",
                Some("ui-dispatch"),
                Some("Failed to schedule native drag on UI thread".into()),
            )));
        }
        let result = tauri::async_runtime::spawn_blocking(move || receiver.recv()).await;
        match result {
            Ok(Ok(result)) => Ok(outcome(result)),
            _ => Ok(outcome(native_drag::NativeDragResult::new(
                "failed",
                "none",
                Some("ui-result"),
                Some("Native drag result unavailable".into()),
            ))),
        }
    }
}

#[tauri::command]
#[specta::specta]
pub async fn prepare_stack_local_drop(
    window: WebviewWindow,
    app_handle: AppHandle,
    state: State<'_, Mutex<StackPopupWindowState>>,
    paths: Vec<String>,
) -> Result<PreparedStackLocalDrop, IpcError> {
    crate::ipc::policy::authorize(&window, "prepare_stack_local_drop")?;
    #[cfg(windows)]
    {
        let admission = crate::graceful_exit::admit_mutation(&app_handle)?;
        let generation = {
            let mut guard = state.lock_or_recover();
            if guard.native_drag_active || guard.local_drop_hiding {
                return Err("Stack popup is not available for this move".into());
            }
            guard.local_drop_generation = guard.local_drop_generation.wrapping_add(1);
            guard.native_drop = None;
            guard.local_drop_generation
        };
        let owner = visible_local_drop_owner(&app_handle, &window)?;
        if paths.is_empty()
            || paths.len() > local_drop::MAX_LOCAL_ITEMS
            || paths
                .iter()
                .any(|path| path.len() > 131_068 || path.contains('\0'))
        {
            return Err("Invalid local move selection".into());
        }
        let (sources, _admission) = tauri::async_runtime::spawn_blocking(move || {
            (
                local_drop::Sources::snapshot_listed_paths(&paths),
                admission,
            )
        })
        .await
        .map_err(|_| "Local move preparation unavailable")?;
        let sources =
            sources.ok_or("Local move requires distinct, non-linked items from the same folder")?;
        if visible_local_drop_owner(&app_handle, &window)? != owner {
            return Err("Stack popup changed during move preparation".into());
        }
        let mut guard = state.lock_or_recover();
        if guard.local_drop_generation != generation
            || guard.local_drop_hiding
            || guard.native_drag_active
        {
            return Err("Local move preparation superseded".into());
        }
        let request_id = format!("stack-local-{}-{generation}", std::process::id());
        guard.native_drop = Some(local_drop::Receipt::new(request_id.clone(), owner, sources));
        Ok(PreparedStackLocalDrop { request_id })
    }
    #[cfg(not(windows))]
    {
        let _ = (app_handle, state, paths);
        Err("Local drops require Windows".into())
    }
}

#[derive(Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct PreparedStackLocalDrop {
    request_id: String,
}

#[cfg(windows)]
fn visible_local_drop_owner(app: &AppHandle, window: &WebviewWindow) -> Result<isize, String> {
    let owner = stack_popup_owner_hwnd(app)?.0 as isize;
    if window.hwnd().ok().map(|hwnd| hwnd.0 as isize) != Some(owner)
        || !window.is_visible().unwrap_or(false)
    {
        return Err("Stack popup is not available for this move".into());
    }
    Ok(owner)
}

#[cfg(windows)]
fn record_stack_move(
    state: &Mutex<StackTransferState>,
    permit: &local_drop::MovePermit,
    owner: Option<isize>,
    moved: usize,
    items: Vec<local_drop::UndoItem>,
) -> Option<Option<String>> {
    if moved == 0 {
        return None;
    }
    let receipt = if owner.is_some() && items.len() == moved {
        // SAFETY: CoCreateGuid has no input pointers; the binding owns the GUID output.
        unsafe { windows::Win32::System::Com::CoCreateGuid() }
            .ok()
            .map(|guid| (format!("{guid:?}"), items))
    } else {
        None
    };
    Some(
        state
            .lock_or_recover()
            .move_undo
            .replace(permit, owner, receipt),
    )
}

#[cfg(windows)]
pub(crate) fn retire_move_undo(app: &AppHandle) {
    // Two independent locks taken one after the other (window first), never nested here.
    if let Some(state) = app.try_state::<Mutex<StackPopupWindowState>>() {
        let mut state = state.lock_or_recover();
        state.native_drop = None;
        state.local_drop_generation = state.local_drop_generation.wrapping_add(1);
    }
    if let Some(transfer) = app.try_state::<Mutex<StackTransferState>>() {
        transfer.lock_or_recover().move_undo.retire_owner();
    }
}

#[tauri::command]
#[specta::specta]
pub async fn commit_stack_local_drop(
    window: WebviewWindow,
    app_handle: AppHandle,
    state: State<'_, Mutex<StackPopupWindowState>>,
    transfer: State<'_, Mutex<StackTransferState>>,
    request_id: String,
    destination: String,
) -> Result<StackLocalDropResult, IpcError> {
    crate::ipc::policy::authorize(&window, "commit_stack_local_drop")?;
    #[cfg(windows)]
    {
        let admission = crate::graceful_exit::admit_mutation(&app_handle)?;
        let owner = visible_local_drop_owner(&app_handle, &window)?;
        let (receipt, permit) = {
            let mut guard = state.lock_or_recover();
            if guard.native_drag_active
                || guard.local_drop_hiding
                || !guard
                    .native_drop
                    .as_ref()
                    .is_some_and(|receipt| receipt.matches(&request_id, owner))
            {
                return Err("Local drop receipt unavailable".into());
            }
            // Lock order: window, then transfer (see `StackPopupWindowState`). The check above and this reserve
            // stay atomic against a drag start because the window guard is held across both.
            let permit = transfer.lock_or_recover().move_undo.reserve()?;
            (
                guard
                    .native_drop
                    .take()
                    .ok_or("Local drop receipt unavailable")?,
                permit,
            )
        };
        return tauri::async_runtime::spawn_blocking(move || {
            let _admission = admission;
            let (mut result, items) = receipt.commit(Path::new(&destination))?;
            let transfer = app_handle.state::<Mutex<StackTransferState>>();
            result.undo_move_id =
                record_stack_move(&transfer, &permit, Some(owner), result.moved, items);
            Ok(result)
        })
        .await
        .map_err(|_| "Local drop worker unavailable".to_string())?;
    }
    #[cfg(not(windows))]
    {
        let _ = (app_handle, state, transfer, request_id, destination);
        Err("Local drops require Windows".into())
    }
}

#[tauri::command]
#[specta::specta]
pub async fn undo_stack_move(
    window: WebviewWindow,
    app_handle: AppHandle,
    state: State<'_, Mutex<StackPopupWindowState>>,
    transfer: State<'_, Mutex<StackTransferState>>,
    undo_move_id: String,
) -> Result<StackUndoMoveResult, IpcError> {
    crate::ipc::policy::authorize(&window, "undo_stack_move")?;
    #[cfg(windows)]
    {
        let admission = crate::graceful_exit::admit_mutation(&app_handle)?;
        let owner = visible_local_drop_owner(&app_handle, &window)?;
        let (items, permit) = {
            let guard = state.lock_or_recover();
            if guard.native_drag_active || guard.local_drop_hiding {
                return Err("Stack popup is not available to undo this move".into());
            }
            // Lock order: window, then transfer.
            let mut transfer = transfer.lock_or_recover();
            let permit = transfer.move_undo.reserve()?;
            (transfer.move_undo.take(&undo_move_id, owner)?, permit)
        };
        tauri::async_runtime::spawn_blocking(move || {
            let (_admission, _permit) = (admission, permit);
            local_drop::undo_moves(items)
        })
        .await
        .map_err(|_| "Move undo worker unavailable".into())
    }
    #[cfg(not(windows))]
    {
        let _ = (app_handle, state, transfer, undo_move_id);
        Err("Move undo requires Windows".into())
    }
}

#[tauri::command]
#[specta::specta]
pub async fn cut_stack_items(window: WebviewWindow, paths: Vec<String>) -> Result<(), IpcError> {
    crate::ipc::policy::authorize(&window, "cut_stack_items")?;
    let admission = crate::graceful_exit::admit_mutation(window.app_handle())?;
    (CLIPBOARD_LANE
        .run(CLIPBOARD_LANE_KEY, "cut_stack_items", move || {
            let _admission = admission;
            let state = window.state::<Mutex<StackTransferState>>();
            clipboard::set_stack_clipboard(&window, &state, models::ClipboardMode::Cut, paths)
        })
        .await)
        .map_err(IpcError::from)
}

#[tauri::command]
#[specta::specta]
pub async fn paste_stack_items(
    window: WebviewWindow,
    app_handle: AppHandle,
    state: State<'_, Mutex<StackTransferState>>,
    destination: String,
    operation_id: String,
) -> Result<StackPasteResult, IpcError> {
    crate::ipc::policy::authorize(&window, "paste_stack_items")?;
    let admission = crate::graceful_exit::admit_mutation(&app_handle)?;
    let _ = state;
    (retain_stack_mutation(admission, async move {
        let state = app_handle.state::<Mutex<StackTransferState>>();
        clipboard::paste_stack_clipboard_items_async(
            &app_handle,
            &state,
            destination,
            window,
            operation_id,
        )
        .await
    })
    .await)
        .map_err(IpcError::from)
}

#[tauri::command]
#[specta::specta]
pub async fn delete_stack_items(
    window: WebviewWindow,
    app_handle: AppHandle,
    state: State<'_, Mutex<StackPopupWindowState>>,
    transfer: State<'_, Mutex<StackTransferState>>,
    paths: Vec<String>,
    operation_id: String,
) -> Result<StackDeleteResult, IpcError> {
    crate::ipc::policy::authorize(&window, "delete_stack_items")?;
    #[cfg(windows)]
    {
        let admission = crate::graceful_exit::admit_mutation(&app_handle)?;
        let owner = visible_local_drop_owner(&app_handle, &window)?;
        let permit = {
            let guard = state.lock_or_recover();
            if guard.native_drag_active || guard.local_drop_hiding {
                return Err("Stack popup is not available for recoverable delete".into());
            }
            // Lock order: window, then transfer.
            let permit = transfer.lock_or_recover().move_undo.reserve()?;
            permit
        };
        if paths.is_empty()
            || paths.len() > local_drop::MAX_LOCAL_ITEMS
            || paths
                .iter()
                .any(|path| path.len() > 131_068 || path.contains('\0'))
        {
            return Err("Invalid recoverable-delete selection".into());
        }
        let staging = app_handle
            .path()
            .app_local_data_dir()
            .map_err(|_| "Recovery storage unavailable")?
            .join("stack-deleted");
        (tauri::async_runtime::spawn_blocking(move || {
            let _admission = admission;
            let paths: Vec<_> = paths.into_iter().map(PathBuf::from).collect();
            let mut progress = models::StackFileOperationProgress::new(
                operation_id,
                "delete",
                "deleting",
                file_ops::now_ms(),
            );
            let report = |progress: &models::StackFileOperationProgress| {
                let _ = crate::ipc::emit::to_label(
                    &window,
                    window.label(),
                    crate::contracts::events::STACK_FILE_OPERATION_PROGRESS,
                    progress,
                );
            };
            report(&progress);
            let outcome =
                local_drop::stage_deleted_items(&paths, &staging).map(|(mut result, items)| {
                    let transfer = app_handle.state::<Mutex<StackTransferState>>();
                    result.undo_move_id =
                        record_stack_move(&transfer, &permit, Some(owner), result.deleted, items);
                    result
                });
            progress.error = match &outcome {
                Ok(result) if !result.failures.is_empty() => Some(format!(
                    "{} item(s) could not be moved to recovery storage",
                    result.failures.len()
                )),
                Err(error) => Some(error.clone()),
                _ => None,
            };
            progress.phase(if progress.error.is_some() {
                "failed"
            } else {
                "completed"
            });
            report(&progress);
            outcome
        })
        .await
        .map_err(|_| "Recoverable-delete worker unavailable".to_string())?)
        .map_err(IpcError::from)
    }
    #[cfg(not(windows))]
    {
        let _ = (app_handle, state, transfer, paths, operation_id);
        Err("Recoverable delete requires Windows".into())
    }
}

#[tauri::command]
#[specta::specta]
pub async fn new_stack_folder(
    window: WebviewWindow,
    parent: String,
    name: String,
) -> Result<StackItem, IpcError> {
    crate::ipc::policy::authorize(&window, "new_stack_folder")?;
    let admission = crate::graceful_exit::admit_mutation(window.app_handle())?;
    (crate::ipc::blocking::run_blocking("new_stack_folder", move || {
        let _admission = admission;
        new_stack_folder_blocking(parent, name)
    })
    .await)
        .map_err(IpcError::from)
}

fn new_stack_folder_blocking(parent: String, name: String) -> Result<StackItem, String> {
    file_ops::new_stack_folder_path(parent, name)
}

#[tauri::command]
#[specta::specta]
pub async fn new_stack_text_file(
    window: WebviewWindow,
    parent: String,
) -> Result<StackItem, IpcError> {
    crate::ipc::policy::authorize(&window, "new_stack_text_file")?;
    let admission = crate::graceful_exit::admit_mutation(window.app_handle())?;
    (crate::ipc::blocking::run_blocking("new_stack_text_file", move || {
        let _admission = admission;
        new_stack_text_file_blocking(parent)
    })
    .await)
        .map_err(IpcError::from)
}

fn new_stack_text_file_blocking(parent: String) -> Result<StackItem, String> {
    file_ops::new_stack_text_file_path(parent)
}

#[tauri::command]
#[specta::specta]
pub async fn open_stack_terminal_here(window: WebviewWindow, path: String) -> Result<(), IpcError> {
    crate::ipc::policy::authorize(&window, "open_stack_terminal_here")?;
    let admission = crate::graceful_exit::admit_mutation(window.app_handle())?;
    (crate::ipc::blocking::run_blocking("open_stack_terminal_here", move || {
        let _admission = admission;
        open_stack_terminal_here_blocking(path)
    })
    .await)
        .map_err(IpcError::from)
}

fn open_stack_terminal_here_blocking(path: String) -> Result<(), String> {
    file_ops::open_terminal_here_path(path)
}

#[tauri::command]
#[specta::specta]
pub async fn start_persistent_terminal(
    window: WebviewWindow,
    app_handle: AppHandle,
    state: State<'_, Mutex<StackTerminalState>>,
) -> Result<StackTerminalSessionSnapshot, IpcError> {
    crate::ipc::policy::authorize(&window, "start_persistent_terminal")?;
    let folder_path = crate::ipc::blocking::run_blocking("start_persistent_terminal", || {
        std::env::var("USERPROFILE")
            .ok()
            .filter(|path| Path::new(path).is_dir())
            .or_else(|| {
                std::env::current_dir()
                    .ok()
                    .map(|path| path.to_string_lossy().into_owned())
            })
            .ok_or_else(|| "No startup directory is available for the terminal".to_string())
    })
    .await?;
    (terminal::start_stack_terminal_session(
        &app_handle,
        &state,
        window.label(),
        StackTerminalStartRequest {
            folder_path,
            profile: None,
            target_label: Some(crate::shell_windows::TERMINAL_PANEL_LABEL.to_string()),
        },
    )
    .await)
        .map_err(IpcError::from)
}

#[tauri::command]
#[specta::specta]
pub async fn start_stack_terminal(
    window: WebviewWindow,
    app_handle: AppHandle,
    state: State<'_, Mutex<StackTerminalState>>,
    request: StackTerminalStartRequest,
) -> Result<StackTerminalSessionSnapshot, IpcError> {
    authorize_stack_command(
        &window,
        StackCommandAuth::TerminalSessionTarget {
            command: crate::contracts::commands::START_STACK_TERMINAL,
            callers: &[
                crate::shell_windows::TERMINAL_PANEL_LABEL,
                crate::shell_windows::STACK_POPUP_LABEL,
            ],
        },
    )?;
    (terminal::start_stack_terminal_session(&app_handle, &state, window.label(), request).await)
        .map_err(IpcError::from)
}

#[tauri::command]
#[specta::specta]
pub async fn write_stack_terminal(
    window: WebviewWindow,
    app_handle: AppHandle,
    state: State<'_, Mutex<StackTerminalState>>,
    session_id: String,
    input: String,
) -> Result<(), IpcError> {
    authorize_stack_command(
        &window,
        StackCommandAuth::TerminalSessionTarget {
            command: crate::contracts::commands::WRITE_STACK_TERMINAL,
            callers: &[
                crate::shell_windows::STACK_POPUP_LABEL,
                crate::shell_windows::TERMINAL_PANEL_LABEL,
            ],
        },
    )?;
    (terminal::write_stack_terminal(
        &app_handle,
        &state,
        window.label(),
        StackTerminalWriteRequest { session_id, input },
    )
    .await)
        .map_err(IpcError::from)
}

#[tauri::command]
#[specta::specta]
pub async fn resize_stack_terminal(
    window: WebviewWindow,
    session_id: String,
    cols: u16,
    rows: u16,
    pixel_width: Option<u16>,
    pixel_height: Option<u16>,
) -> Result<(), IpcError> {
    authorize_stack_command(
        &window,
        StackCommandAuth::TerminalSessionTarget {
            command: crate::contracts::commands::RESIZE_STACK_TERMINAL,
            callers: &[
                crate::shell_windows::STACK_POPUP_LABEL,
                crate::shell_windows::TERMINAL_PANEL_LABEL,
            ],
        },
    )?;
    let admission = crate::graceful_exit::admit_mutation(window.app_handle())?;
    let caller = window.label().to_owned();
    let app = window.app_handle().clone();
    let lane_key = session_id.clone();
    // ConPTY resize can block; it shares the per-session lane with PTY writes.
    (terminal::TERMINAL_IO_LANE
        .run(&lane_key, "resize_stack_terminal", move || {
            let _admission = admission;
            let state = app.state::<Mutex<StackTerminalState>>();
            terminal::resize_stack_terminal_session(
                &state,
                &caller,
                StackTerminalResizeRequest {
                    session_id,
                    cols,
                    rows,
                    pixel_width,
                    pixel_height,
                },
            )
        })
        .await)
        .map_err(IpcError::from)
}

#[tauri::command]
#[specta::specta]
pub async fn stop_stack_terminal(
    window: WebviewWindow,
    app_handle: AppHandle,
    state: State<'_, Mutex<StackTerminalState>>,
    session_id: String,
) -> Result<(), IpcError> {
    authorize_stack_command(
        &window,
        StackCommandAuth::TerminalSessionTarget {
            command: crate::contracts::commands::STOP_STACK_TERMINAL,
            callers: &[
                crate::shell_windows::STACK_POPUP_LABEL,
                crate::shell_windows::TERMINAL_PANEL_LABEL,
            ],
        },
    )?;
    let admission = crate::graceful_exit::admit_mutation(&app_handle)?;
    let _ = state;
    let caller = window.label().to_string();
    (tauri::async_runtime::spawn_blocking(move || {
        let _admission = admission;
        let state = app_handle.state::<Mutex<StackTerminalState>>();
        terminal::stop_stack_terminal(
            &app_handle,
            &state,
            &caller,
            StackTerminalStopRequest { session_id },
        )
    })
    .await
    .map_err(|_| "Terminal stop worker unavailable".to_string())?)
    .map_err(IpcError::from)
}

#[tauri::command]
#[specta::specta]
pub fn list_stack_terminals(
    window: WebviewWindow,
    state: State<'_, Mutex<StackTerminalState>>,
    target_label: Option<String>,
) -> Result<Vec<StackTerminalSessionSnapshot>, IpcError> {
    authorize_stack_command(
        &window,
        StackCommandAuth::TerminalSessionTarget {
            command: crate::contracts::commands::LIST_STACK_TERMINALS,
            callers: &[
                crate::shell_windows::STACK_POPUP_LABEL,
                crate::shell_windows::TERMINAL_PANEL_LABEL,
            ],
        },
    )?;
    terminal::reap_finished_terminal_drains(window.app_handle(), &state)?;
    (terminal::list_stack_terminals(&state, window.label(), target_label)).map_err(IpcError::from)
}

#[tauri::command]
#[specta::specta]
pub fn rename_stack_terminal(
    window: WebviewWindow,
    state: State<'_, Mutex<StackTerminalState>>,
    session_id: String,
    title: String,
) -> Result<StackTerminalSessionSnapshot, IpcError> {
    authorize_stack_command(
        &window,
        StackCommandAuth::TerminalSessionTarget {
            command: crate::contracts::commands::RENAME_STACK_TERMINAL,
            callers: &[
                crate::shell_windows::STACK_POPUP_LABEL,
                crate::shell_windows::TERMINAL_PANEL_LABEL,
            ],
        },
    )?;
    let _admission = crate::graceful_exit::admit_mutation(window.app_handle())?;
    (terminal::rename_stack_terminal(
        &state,
        window.label(),
        StackTerminalRenameRequest { session_id, title },
    ))
    .map_err(IpcError::from)
}

#[tauri::command]
#[specta::specta]
pub async fn stop_terminal_panel_sessions(
    window: WebviewWindow,
    app_handle: AppHandle,
    state: State<'_, Mutex<StackTerminalState>>,
) -> Result<(), IpcError> {
    crate::ipc::policy::authorize(&window, "stop_terminal_panel_sessions")?;
    let admission = crate::graceful_exit::admit_mutation(&app_handle)?;
    let _ = state;
    (tauri::async_runtime::spawn_blocking(move || {
        let _admission = admission;
        let state = app_handle.state::<Mutex<StackTerminalState>>();
        terminal::stop_terminal_sessions_for_target(
            &app_handle,
            &state,
            crate::shell_windows::TERMINAL_PANEL_LABEL,
        )
    })
    .await
    .map_err(|_| "Terminal stop worker unavailable".to_string())?)
    .map_err(IpcError::from)
}

#[tauri::command]
#[specta::specta]
pub fn get_stack_terminal_cwd(
    window: WebviewWindow,
    state: State<'_, Mutex<StackTerminalState>>,
    session_id: String,
) -> Result<StackTerminalSessionSnapshot, IpcError> {
    authorize_stack_command(
        &window,
        StackCommandAuth::TerminalSessionTarget {
            command: crate::contracts::commands::GET_STACK_TERMINAL_CWD,
            callers: &[
                crate::shell_windows::STACK_POPUP_LABEL,
                crate::shell_windows::TERMINAL_PANEL_LABEL,
            ],
        },
    )?;
    (terminal::get_stack_terminal_cwd(&state, window.label(), session_id)).map_err(IpcError::from)
}

/// Binds the caller's Channel to the session output (raw bytes, framed; see `terminal_stream`).
/// `from_offset` is the stream position the renderer already holds.
#[tauri::command]
#[specta::specta]
pub fn attach_stack_terminal_session(
    window: WebviewWindow,
    state: State<'_, Mutex<StackTerminalState>>,
    session_id: String,
    from_offset: crate::ipc::wire::SafeU64,
    owner: crate::ipc::wire::SafeU64,
    channel: tauri::ipc::Channel<terminal::TerminalFrame>,
) -> Result<(), IpcError> {
    authorize_stack_command(
        &window,
        StackCommandAuth::TerminalSessionTarget {
            command: crate::contracts::commands::ATTACH_STACK_TERMINAL_SESSION,
            callers: &[
                crate::shell_windows::STACK_POPUP_LABEL,
                crate::shell_windows::TERMINAL_PANEL_LABEL,
            ],
        },
    )?;
    (terminal::attach_stack_terminal_session(
        &state,
        window.label(),
        &session_id,
        from_offset.0,
        owner.0,
        channel,
    ))
    .map_err(IpcError::from)
}

/// The renderer received every output byte before `offset`.
#[tauri::command]
#[specta::specta]
pub fn ack_stack_terminal_output(
    window: WebviewWindow,
    state: State<'_, Mutex<StackTerminalState>>,
    session_id: String,
    offset: crate::ipc::wire::SafeU64,
    owner: crate::ipc::wire::SafeU64,
) -> Result<(), IpcError> {
    authorize_stack_command(
        &window,
        StackCommandAuth::TerminalSessionTarget {
            command: crate::contracts::commands::ACK_STACK_TERMINAL_OUTPUT,
            callers: &[
                crate::shell_windows::STACK_POPUP_LABEL,
                crate::shell_windows::TERMINAL_PANEL_LABEL,
            ],
        },
    )?;
    (terminal::ack_stack_terminal_output(&state, window.label(), &session_id, offset.0, owner.0))
        .map_err(IpcError::from)
}

/// Stops delivery to the attached channel; output keeps accumulating in the replay ring.
#[tauri::command]
#[specta::specta]
pub fn detach_stack_terminal_session(
    window: WebviewWindow,
    state: State<'_, Mutex<StackTerminalState>>,
    session_id: String,
    owner: crate::ipc::wire::SafeU64,
) -> Result<(), IpcError> {
    authorize_stack_command(
        &window,
        StackCommandAuth::TerminalSessionTarget {
            command: crate::contracts::commands::DETACH_STACK_TERMINAL_SESSION,
            callers: &[
                crate::shell_windows::STACK_POPUP_LABEL,
                crate::shell_windows::TERMINAL_PANEL_LABEL,
            ],
        },
    )?;
    (terminal::detach_stack_terminal_session(&state, window.label(), &session_id, owner.0))
        .map_err(IpcError::from)
}

#[tauri::command]
#[specta::specta]
pub async fn open_stack_folder_in_vscode(
    window: WebviewWindow,
    path: String,
) -> Result<(), IpcError> {
    crate::ipc::policy::authorize(&window, "open_stack_folder_in_vscode")?;
    (crate::ipc::blocking::run_blocking("open_stack_folder_in_vscode", move || {
        open_stack_folder_in_vscode_blocking(path)
    })
    .await)
        .map_err(IpcError::from)
}

fn open_stack_folder_in_vscode_blocking(path: String) -> Result<(), String> {
    let path = paths::normalize_existing_dir(&path)?;
    crate::shell_paths::open_folder_in_vscode(path)
}

#[tauri::command]
#[specta::specta]
pub async fn reveal_stack_item(
    window: WebviewWindow,
    app: AppHandle,
    path: String,
) -> Result<(), IpcError> {
    crate::ipc::policy::authorize(&window, "reveal_stack_item")?;
    (crate::ipc::blocking::run_blocking("reveal_stack_item", move || {
        reveal_stack_item_blocking(app, path)
    })
    .await)
        .map_err(IpcError::from)
}

/// Popup state is taken only briefly (never across a window call) so this worker
/// cannot deadlock against the main-thread popup commands.
fn reveal_stack_item_blocking(app: AppHandle, path: String) -> Result<(), String> {
    let state = app.state::<Mutex<StackPopupWindowState>>();
    let path = paths::normalize_existing_path(&path)?;
    #[cfg(not(target_os = "windows"))]
    let _ = (&app, &state);
    #[cfg(target_os = "windows")]
    let demoted_hwnd = {
        popup_window::suppress_next_stack_popup_focus_loss(&state);
        popup_window::suppress_next_stack_popup_topmost_restore(&state);
        match demote_stack_popup_for_external_foreground(&app) {
            Ok(hwnd) => hwnd,
            Err(error) => {
                popup_window::clear_stack_popup_focus_loss_suppression(&state);
                popup_window::clear_stack_popup_topmost_restore_suppression(&state);
                return Err(error);
            }
        }
    };

    match file_ops::reveal_stack_item_path(path) {
        Ok(()) => Ok(()),
        Err(error) => {
            #[cfg(target_os = "windows")]
            {
                popup_window::clear_stack_popup_focus_loss_suppression(&state);
                popup_window::clear_stack_popup_topmost_restore_suppression(&state);
                if let Some(hwnd) = demoted_hwnd {
                    let _ = set_stack_popup_topmost(hwnd, true);
                }
            }
            Err(error)
        }
    }
}

#[tauri::command]
#[specta::specta]
pub async fn extract_stack_archive(
    window: WebviewWindow,
    archive_path: String,
    destination_mode: ArchiveDestinationMode,
    extractor: ArchiveExtractor,
    operation_id: String,
) -> Result<(), IpcError> {
    crate::ipc::policy::authorize(&window, "extract_stack_archive")?;
    let mut progress = models::StackFileOperationProgress::new(
        operation_id,
        "extract",
        "planning",
        file_ops::now_ms(),
    );
    let admission = crate::graceful_exit::admit_mutation(window.app_handle())?;
    (retain_stack_mutation(admission, async move {
        progress.current_path = Some(archive_path.clone());
        let report = |progress: &models::StackFileOperationProgress| {
            let _ = crate::ipc::emit::to_label(
                &window,
                window.label(),
                crate::contracts::events::STACK_FILE_OPERATION_PROGRESS,
                progress,
            );
        };
        report(&progress);
        let result: Result<(), String> = async {
            let archive = PathBuf::from(paths::normalize_existing_path(&archive_path)?);
            if !archive.is_absolute() {
                return Err("Archive path must be absolute".to_string());
            }
            if !archive.is_file() {
                return Err("Archive path must be a file".to_string());
            }
            let kind = ArchiveKind::from_path(&archive)
                .ok_or_else(|| "Unsupported archive type".to_string())?;
            let seven_zip = if extractor == ArchiveExtractor::SevenZip || kind == ArchiveKind::Rar {
                find_seven_zip()
            } else {
                None
            };
            let plan =
                build_archive_extraction_plan(&archive, destination_mode, extractor, seven_zip)?;
            progress.phase("extracting");
            report(&progress);
            tauri::async_runtime::spawn_blocking(move || run_archive_extraction_plan(plan))
                .await
                .map_err(|error| format!("Failed to join archive extraction task: {error}"))?
        }
        .await;
        match &result {
            Ok(()) => {
                progress.phase("completed");
            }
            Err(error) => {
                progress.error = Some(error.clone());
                progress.phase("failed");
            }
        }
        report(&progress);
        result
    })
    .await)
        .map_err(IpcError::from)
}

fn run_archive_extraction_plan(plan: ArchiveExtractionPlan) -> Result<(), String> {
    let timeout = archive_extraction_timeout();
    let spec = process_runner::ProcessRunSpec {
        program: plan.executable.to_string_lossy().to_string(),
        args: plan.args,
        cwd: plan.destination_path.parent().map(Path::to_path_buf),
        envs: vec![],
        stdin: None,
        timeout,
        stdout_cap: 64 * 1024,
        stderr_cap: 64 * 1024,
        poll_interval: Duration::from_millis(50),
        kill_tree: true,
    };
    match process_runner::run_process(spec) {
        Ok(output) => {
            if output.status.success() {
                Ok(())
            } else {
                Err(format!(
                    "Archive extraction failed with status {}",
                    output.status
                ))
            }
        }
        Err(process_runner::ProcessRunError::Spawn(error)) => {
            Err(format!("Failed to extract archive: {error}"))
        }
        Err(process_runner::ProcessRunError::StdinWrite(_)) => {
            Err("Failed to extract archive: process input failed".to_string())
        }
        Err(process_runner::ProcessRunError::Timeout { .. }) => Err(format!(
            "Failed to extract archive: timed out after {}s",
            timeout.as_secs()
        )),
        Err(process_runner::ProcessRunError::StatusQuery { .. }) => {
            Err("Failed to extract archive: process status unavailable".to_string())
        }
        Err(process_runner::ProcessRunError::NonZero { status, .. }) => Err(format!(
            "Archive extraction failed with status {}",
            status.map_or_else(|| "unknown".to_string(), |code| code.to_string())
        )),
        Err(process_runner::ProcessRunError::CleanupIncomplete { reason, .. }) => {
            Err(format!("Failed to extract archive: {reason}"))
        }
    }
}

fn archive_extraction_timeout() -> Duration {
    const DEFAULT_SECONDS: u64 = 600;
    const MIN_SECONDS: u64 = 30;
    const MAX_SECONDS: u64 = 3600;
    let seconds = std::env::var("JASONSHELL_ARCHIVE_EXTRACTION_TIMEOUT_SECS")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(DEFAULT_SECONDS)
        .clamp(MIN_SECONDS, MAX_SECONDS);
    Duration::from_secs(seconds)
}

#[tauri::command]
#[specta::specta]
pub async fn show_stack_item_properties(
    window: WebviewWindow,
    app: AppHandle,
    path: String,
) -> Result<(), IpcError> {
    crate::ipc::policy::authorize(&window, "show_stack_item_properties")?;
    (crate::ipc::blocking::run_blocking("show_stack_item_properties", move || {
        show_stack_item_properties_blocking(app, path)
    })
    .await)
        .map_err(IpcError::from)
}

fn show_stack_item_properties_blocking(app: AppHandle, path: String) -> Result<(), String> {
    let state = app.state::<Mutex<StackPopupWindowState>>();
    let path = PathBuf::from(paths::normalize_existing_path(&path)?);
    let plan = build_stack_item_properties_plan(&path)?;
    popup_window::suppress_next_stack_popup_focus_loss(&state);
    popup_window::suppress_next_stack_popup_topmost_restore(&state);
    match show_stack_item_properties_native(&app, &plan) {
        Ok(()) => Ok(()),
        Err(error) => {
            popup_window::clear_stack_popup_focus_loss_suppression(&state);
            popup_window::clear_stack_popup_topmost_restore_suppression(&state);
            Err(error)
        }
    }
}

#[cfg(target_os = "windows")]
fn show_stack_item_properties_native(
    app: &AppHandle,
    plan: &StackItemPropertiesPlan,
) -> Result<(), String> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_INVOKEIDLIST, SHELLEXECUTEINFOW};
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    fn to_wide(value: &OsStr) -> Vec<u16> {
        value.encode_wide().chain(std::iter::once(0)).collect()
    }

    let owner_hwnd = stack_popup_owner_hwnd(app)?;
    set_stack_popup_topmost(owner_hwnd, false)?;
    let owner_raw = owner_hwnd.0 as isize;
    let path = plan.path.clone();
    let verb = plan.verb;
    let invoke_id_list = plan.invoke_id_list;
    // The property sheet is owned by the shell thread this call creates, which
    // needs a live, message-pumping STA for as long as the sheet is open: the
    // dedicated, never-torn-down properties worker, outside the launch budget.
    let outcome = crate::ipc::workers::properties().run(move || {
        let path_wide = to_wide(path.as_os_str());
        let verb_wide = to_wide(OsStr::new(verb));
        let mut execute_info = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: if invoke_id_list {
                SEE_MASK_INVOKEIDLIST
            } else {
                0
            },
            hwnd: HWND(owner_raw as *mut _),
            lpVerb: PCWSTR(verb_wide.as_ptr()),
            lpFile: PCWSTR(path_wide.as_ptr()),
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        unsafe { ShellExecuteExW(&mut execute_info) }.map_err(|error| error.to_string())
    });
    match outcome {
        Ok(()) => Ok(()),
        Err(error) => {
            let _ = set_stack_popup_topmost(owner_hwnd, true);
            Err(format!(
                "ShellExecuteExW failed to show properties for {}: {error}",
                plan.path.display()
            ))
        }
    }
}

#[cfg(target_os = "windows")]
fn demote_stack_popup_for_external_foreground(
    app: &AppHandle,
) -> Result<Option<windows::Win32::Foundation::HWND>, String> {
    use tauri::Manager;

    if app
        .get_webview_window(crate::shell_windows::STACK_POPUP_LABEL)
        .is_none()
    {
        return Ok(None);
    }

    let hwnd = stack_popup_owner_hwnd(app)?;
    set_stack_popup_topmost(hwnd, false)?;
    Ok(Some(hwnd))
}

#[cfg(target_os = "windows")]
fn stack_popup_owner_hwnd(app: &AppHandle) -> Result<windows::Win32::Foundation::HWND, String> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use tauri::Manager;
    use windows::Win32::Foundation::HWND;

    let window = app
        .get_webview_window(crate::shell_windows::STACK_POPUP_LABEL)
        .ok_or_else(|| "Stack popup window is unavailable".to_string())?;
    let handle = window
        .window_handle()
        .map_err(|error| format!("Failed to get stack popup window handle: {error}"))?;
    match handle.as_raw() {
        RawWindowHandle::Win32(handle) => Ok(HWND(handle.hwnd.get() as *mut _)),
        other => Err(format!("Unsupported stack popup window handle: {other:?}")),
    }
}

#[cfg(target_os = "windows")]
fn set_stack_popup_topmost(
    hwnd: windows::Win32::Foundation::HWND,
    topmost: bool,
) -> Result<(), String> {
    use windows::Win32::UI::WindowsAndMessaging::{
        SetWindowPos, HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    };

    let insert_after = if topmost {
        HWND_TOPMOST
    } else {
        HWND_NOTOPMOST
    };
    unsafe {
        SetWindowPos(
            hwnd,
            Some(insert_after),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        )
    }
    .map_err(|error| format!("Failed to update stack popup z-order: {error}"))
}

#[cfg(not(target_os = "windows"))]
fn show_stack_item_properties_native(
    _app: &AppHandle,
    _plan: &StackItemPropertiesPlan,
) -> Result<(), String> {
    Err("Stack item properties are only supported on Windows".to_string())
}

#[cfg(test)]
mod tests {
    use super::{
        available_destination_path, backup_corrupt_pin_store, clipboard_mode_from_drop_effect,
        copy_dir, move_path_with_rename, native_drag_mechanism, next_new_text_document_path,
        paste_clipboard_items, paths_match_for_unpin, read_stack_basic_text_file_blocking,
        read_stack_basic_text_file_with_open_hook, read_stack_folder_page,
        read_stack_folder_page_with_session, reorder_pins_by_paths,
        resolve_stack_alias_with_profile, resolve_stack_item_icons_batch,
        resolve_stack_item_icons_for_paths, resolve_stack_item_icons_for_paths_async,
        save_stack_basic_text_file_blocking, save_stack_basic_text_file_with_hooks,
        stack_file_attributes_from_bits, stack_folder_warning, stack_item_from_path,
        validate_child_name, validate_stack_git_remote_url, windows_explorer_reveal_launch_plan,
        windows_explorer_reveal_select_arg, windows_explorer_reveal_show_mode, ClipboardMode,
        PinnedStackFolder, ShowStackPopupRequest, StackClipboard, StackItem,
        WindowsExplorerRevealShowMode, STACK_BASIC_TEXT_FILE_MAX_BYTES,
    };
    use std::fs;
    use std::io::{self, Write};
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    #[test]
    fn basic_text_file_read_returns_utf8_and_exact_byte_length() {
        let root = temp_test_dir("basic-text-valid");
        let path = root.join("hello.txt");
        fs::write(&path, "hello 🦀").expect("write fixture");

        let result =
            read_stack_basic_text_file_blocking(&path.to_string_lossy()).expect("read valid text");

        assert_eq!(result.content, "hello 🦀");
        assert_eq!(result.byte_length, 10);
        assert_eq!(
            result.path,
            super::paths::normalize_existing_path(&path.to_string_lossy()).unwrap()
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn basic_text_file_read_rejects_oversize_before_content_output() {
        let root = temp_test_dir("basic-text-oversize");
        let path = root.join("large.txt");
        fs::write(
            &path,
            vec![b'a'; STACK_BASIC_TEXT_FILE_MAX_BYTES as usize + 1],
        )
        .expect("write fixture");

        let error = read_stack_basic_text_file_blocking(&path.to_string_lossy()).unwrap_err();

        assert_eq!(error, "Text file exceeds the 1 MiB limit");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn basic_text_file_read_accepts_exact_size_limit() {
        let root = temp_test_dir("basic-text-exact-limit");
        let path = root.join("exact.txt");
        fs::write(&path, vec![b'a'; STACK_BASIC_TEXT_FILE_MAX_BYTES as usize])
            .expect("write fixture");

        let result = read_stack_basic_text_file_blocking(&path.to_string_lossy())
            .expect("read exact-limit text");

        assert_eq!(result.byte_length, STACK_BASIC_TEXT_FILE_MAX_BYTES);
        assert_eq!(
            result.content.len(),
            STACK_BASIC_TEXT_FILE_MAX_BYTES as usize
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn basic_text_file_save_updates_matching_loaded_file() {
        let root = temp_test_dir("basic-text-save");
        let path = root.join("draft.txt");
        fs::write(&path, "before").expect("write fixture");
        let loaded =
            read_stack_basic_text_file_blocking(&path.to_string_lossy()).expect("read fixture");

        let saved = save_stack_basic_text_file_blocking(
            &path.to_string_lossy(),
            "after",
            &loaded.content,
            &loaded.identity,
        )
        .expect("save matching file");

        assert_eq!(saved.content, "after");
        assert_eq!(
            fs::read_to_string(&path).expect("read saved fixture"),
            "after"
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn basic_text_file_save_rejects_changed_content_or_identity() {
        let root = temp_test_dir("basic-text-save-conflict");
        let path = root.join("draft.txt");
        fs::write(&path, "before").expect("write fixture");
        let loaded =
            read_stack_basic_text_file_blocking(&path.to_string_lossy()).expect("read fixture");

        fs::write(&path, "external update").expect("mutate fixture");
        assert_eq!(
            save_stack_basic_text_file_blocking(
                &path.to_string_lossy(),
                "editor update",
                &loaded.content,
                &loaded.identity,
            )
            .unwrap_err(),
            "Text file changed on disk; reload before saving"
        );

        let replacement = root.join("replacement.txt");
        fs::write(&replacement, "before").expect("write replacement fixture");
        fs::remove_file(&path).expect("remove original fixture");
        fs::rename(&replacement, &path).expect("replace fixture");
        assert_eq!(
            save_stack_basic_text_file_blocking(
                &path.to_string_lossy(),
                "editor update",
                &loaded.content,
                &loaded.identity,
            )
            .unwrap_err(),
            "Text file changed on disk; reload before saving"
        );
        assert_eq!(
            fs::read_to_string(&path).expect("read unchanged fixture"),
            "before"
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn basic_text_file_save_preserves_target_when_staging_fails_and_cleans_up() {
        let root = temp_test_dir("basic-text-save-stage-failure");
        let path = root.join("draft.txt");
        fs::write(&path, "before").expect("write fixture");
        let loaded =
            read_stack_basic_text_file_blocking(&path.to_string_lossy()).expect("read fixture");

        let error = save_stack_basic_text_file_with_hooks(
            &path.to_string_lossy(),
            "after",
            &loaded.content,
            &loaded.identity,
            |_stage, _contents| Err(io::Error::other("injected stage write failure")),
            || {},
        )
        .unwrap_err();

        assert_eq!(error, "Text file could not be saved");
        assert_eq!(
            fs::read_to_string(&path).expect("read original fixture"),
            "before"
        );
        assert!(
            fs::read_dir(&root)
                .expect("read fixture directory")
                .all(|entry| !entry
                    .expect("read fixture entry")
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".jasonshell-stack-save-")),
            "failed staging leaves no temporary file"
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn basic_text_file_save_rejects_replacement_before_publish_and_cleans_up() {
        let root = temp_test_dir("basic-text-save-prepublish-conflict");
        let path = root.join("draft.txt");
        let replacement = root.join("replacement.txt");
        fs::write(&path, "before").expect("write fixture");
        let loaded =
            read_stack_basic_text_file_blocking(&path.to_string_lossy()).expect("read fixture");

        let error = save_stack_basic_text_file_with_hooks(
            &path.to_string_lossy(),
            "editor update",
            &loaded.content,
            &loaded.identity,
            |stage, contents| stage.write_all(contents),
            || {
                fs::write(&replacement, "before").expect("write replacement");
                fs::rename(&replacement, &path).expect("replace target before publish");
            },
        )
        .unwrap_err();

        assert_eq!(error, "Text file changed on disk; reload before saving");
        assert_eq!(
            fs::read_to_string(&path).expect("read replacement fixture"),
            "before"
        );
        assert!(
            fs::read_dir(&root)
                .expect("read fixture directory")
                .all(|entry| !entry
                    .expect("read fixture entry")
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".jasonshell-stack-save-")),
            "conflicted staging leaves no temporary file"
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn basic_text_file_save_rejects_oversize_or_embedded_nul_content() {
        let root = temp_test_dir("basic-text-save-validation");
        let path = root.join("draft.txt");
        fs::write(&path, "before").expect("write fixture");
        let loaded =
            read_stack_basic_text_file_blocking(&path.to_string_lossy()).expect("read fixture");

        assert_eq!(
            save_stack_basic_text_file_blocking(
                &path.to_string_lossy(),
                &"a".repeat(STACK_BASIC_TEXT_FILE_MAX_BYTES as usize + 1),
                &loaded.content,
                &loaded.identity,
            )
            .unwrap_err(),
            "Text file exceeds the 1 MiB limit"
        );
        assert_eq!(
            save_stack_basic_text_file_blocking(
                &path.to_string_lossy(),
                "after\0bad",
                &loaded.content,
                &loaded.identity,
            )
            .unwrap_err(),
            "Text file contains embedded NUL data"
        );
        assert_eq!(
            fs::read_to_string(&path).expect("read unchanged fixture"),
            "before"
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn basic_text_file_read_rejects_symlink() {
        let root = temp_test_dir("basic-text-symlink");
        let target = root.join("target.txt");
        let link = root.join("link.txt");
        fs::write(&target, "linked secret").expect("write fixture");
        create_file_symlink(&target, &link).expect("create symlink fixture");

        let error = read_stack_basic_text_file_blocking(&link.to_string_lossy()).unwrap_err();

        assert!(!error.contains("linked secret"));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn basic_text_file_read_never_follows_replacement_after_open() {
        let root = temp_test_dir("basic-text-open-race");
        let requested = root.join("requested.txt");
        let original = root.join("original.txt");
        let linked = root.join("linked.txt");
        fs::write(&requested, "original text").expect("write original fixture");
        fs::write(&linked, "linked secret").expect("write linked fixture");

        let result =
            read_stack_basic_text_file_with_open_hook(&requested.to_string_lossy(), || {
                fs::rename(&requested, &original).expect("rename opened fixture");
                create_file_symlink(&linked, &requested).expect("replace path with symlink");
            });

        match result {
            Ok(file) => assert_eq!(file.content, "original text"),
            Err(error) => assert!(!error.contains("linked secret")),
        }
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn basic_text_file_read_rejects_invalid_utf8_nul_and_directories() {
        let root = temp_test_dir("basic-text-invalid");
        let invalid_utf8 = root.join("invalid.txt");
        let nul = root.join("embedded-nul.txt");
        fs::write(&invalid_utf8, [0xff]).expect("write invalid UTF-8 fixture");
        fs::write(&nul, b"before\0after").expect("write NUL fixture");

        assert_eq!(
            read_stack_basic_text_file_blocking(&invalid_utf8.to_string_lossy()).unwrap_err(),
            "Text file is not valid UTF-8"
        );
        assert_eq!(
            read_stack_basic_text_file_blocking(&nul.to_string_lossy()).unwrap_err(),
            "Text file contains embedded NUL data"
        );
        assert_eq!(
            read_stack_basic_text_file_blocking(&root.to_string_lossy()).unwrap_err(),
            "Text file target is not a regular file"
        );
        let _ = fs::remove_dir_all(root);
    }

    fn temp_test_dir(label: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "jasonshell-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&path).expect("create temp fixture directory");
        path
    }

    #[cfg(windows)]
    fn create_file_symlink(target: &Path, link: &Path) -> io::Result<()> {
        std::os::windows::fs::symlink_file(target, link)
    }

    #[cfg(unix)]
    fn create_file_symlink(target: &Path, link: &Path) -> io::Result<()> {
        std::os::unix::fs::symlink(target, link)
    }

    #[test]
    fn stack_git_remote_url_validation_allows_only_safe_browser_urls() {
        assert_eq!(
            validate_stack_git_remote_url("https://github.com/acme/repo").as_deref(),
            Ok("https://github.com/acme/repo")
        );
        assert_eq!(
            validate_stack_git_remote_url(" http://gitlab.com/acme/repo ").as_deref(),
            Ok("http://gitlab.com/acme/repo")
        );
        assert!(validate_stack_git_remote_url("git@github.com:acme/repo").is_err());
        assert!(validate_stack_git_remote_url("file:///C:/repo").is_err());
        assert!(validate_stack_git_remote_url("javascript:alert(1)").is_err());
        assert!(validate_stack_git_remote_url("https://user:token@github.com/acme/repo").is_err());
        assert!(validate_stack_git_remote_url("https://github.com/acme/re po").is_err());
        assert!(validate_stack_git_remote_url("https://github.com/acme/repo\0bad").is_err());
    }

    #[test]
    fn rejects_invalid_rename_child_names() {
        assert!(validate_child_name("").is_err());
        assert!(validate_child_name("a\\b").is_err());
        assert!(validate_child_name("a/b").is_err());
        assert!(validate_child_name("bad:name").is_err());
        assert!(validate_child_name("bad*name").is_err());
        assert!(validate_child_name("bad\u{0001}name").is_err());
        assert!(validate_child_name("Name.").is_err());
        assert!(validate_child_name("Name ").is_err());
        assert!(validate_child_name("CON").is_err());
        assert!(validate_child_name("con.txt").is_err());
        assert!(validate_child_name("COM1").is_err());
        assert!(validate_child_name("LPT9.log").is_err());
        assert_eq!(validate_child_name("Notes.txt").unwrap(), "Notes.txt");
        assert_eq!(
            validate_child_name("Project Notes.txt").unwrap(),
            "Project Notes.txt"
        );
    }

    #[test]
    fn chooses_next_new_text_document_name_without_overwrite() {
        let root = test_dir("new-text-document");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("New Text Document.txt"), b"one").unwrap();
        fs::write(root.join("New Text Document (2).txt"), b"two").unwrap();

        let next = next_new_text_document_path(&root).unwrap();

        assert_eq!(next.file_name().unwrap(), "New Text Document (3).txt");
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn open_with_candidate_serialization_exposes_no_executable_or_native_pointer() {
        let candidate = super::models::StackOpenWithCandidate {
            id: "00410042".into(),
            label: "Registered application".into(),
            source: "windows-association".into(),
        };
        assert_eq!(
            serde_json::to_value(candidate).unwrap(),
            serde_json::json!({
                "id": "00410042", "label": "Registered application", "source": "windows-association"
            })
        );
    }

    #[test]
    fn stack_file_drag_uses_native_drag_mechanism() {
        #[cfg(windows)]
        assert_eq!(native_drag_mechanism(), "ole-do-drag-drop");

        #[cfg(not(windows))]
        assert_eq!(native_drag_mechanism(), "unsupported");
    }

    #[test]
    fn reads_folder_details_with_folders_first() {
        let root = test_dir("read-folder");
        fs::create_dir_all(root.join("Folder")).unwrap();
        fs::write(root.join("alpha.txt"), b"hello").unwrap();

        let page = read_stack_folder_page(root.to_str().unwrap(), 0, 10).unwrap();

        assert_eq!(page.total, 2);
        assert_eq!(page.items[0].kind, "folder");
        assert_eq!(page.items[1].name, "alpha.txt");
        assert!(page.warnings.is_empty());
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn serializes_stack_item_icon_url_for_frontend() {
        let item = StackItem {
            path: r"C:\Items\app.exe".to_string(),
            name: "app.exe".to_string(),
            kind: "file".to_string(),
            type_label: "EXE File".to_string(),
            icon_url: Some("http://icon.localhost/00000000000000000000000000000000".to_string()),
            size_bytes: Some(1),
            modified_at: None,
            is_hidden: false,
            is_readonly: false,
            is_system: false,
            is_symlink: false,
            is_reparse_point: false,
        };

        let serialized = serde_json::to_value(item).unwrap();

        assert_eq!(
            serialized["iconUrl"],
            "http://icon.localhost/00000000000000000000000000000000"
        );
        assert!(serialized.get("iconDataUrl").is_none());
    }

    #[test]
    fn deserializes_stack_item_without_icon_payload() {
        let parsed: StackItem = serde_json::from_value(serde_json::json!({
            "path": r"C:\Items\notes.txt",
            "name": "notes.txt",
            "kind": "file",
            "typeLabel": "TXT File",
            "sizeBytes": 1,
            "modifiedAt": 1700000000000u64,
            "isHidden": false,
            "isReadonly": false,
            "isSystem": false,
            "isSymlink": false,
            "isReparsePoint": false
        }))
        .unwrap();

        assert_eq!(parsed.icon_url, None);
    }

    #[test]
    fn normalizes_show_stack_popup_request_before_delivery() {
        let root = test_dir("show-request");
        fs::create_dir_all(&root).unwrap();

        let request = ShowStackPopupRequest {
            path: root.to_string_lossy().into_owned(),
            anchor_left: 12.0,
            anchor_width: 34.0,
            request_id: Some("open-1".to_string()),
        };
        let normalized = super::normalize_show_stack_popup_request(request).unwrap();

        assert_eq!(
            fs::canonicalize(&normalized.path).unwrap(),
            fs::canonicalize(&root).unwrap()
        );
        assert_eq!(normalized.anchor_left, 12.0);
        assert_eq!(normalized.anchor_width, 34.0);
        assert_eq!(normalized.request_id.as_deref(), Some("open-1"));
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn deserializes_legacy_show_stack_popup_request_without_request_id() {
        let request: ShowStackPopupRequest = serde_json::from_value(serde_json::json!({
            "path": r"C:\Pins\Docs",
            "anchorLeft": 12.0,
            "anchorWidth": 34.0
        }))
        .unwrap();

        assert_eq!(request.request_id, None);
    }

    #[test]
    fn paginates_large_stack_folders_without_truncating_metadata() {
        let root = test_dir("large-folder");
        fs::create_dir_all(&root).unwrap();
        for index in 0..505 {
            fs::write(root.join(format!("file-{index:03}.txt")), b"x").unwrap();
        }

        let first_page =
            read_stack_folder_page_with_session(root.to_str().unwrap(), None, 0, 500).unwrap();
        let session_id = first_page.session_id.clone().unwrap();
        let second_page = read_stack_folder_page_with_session(
            root.to_str().unwrap(),
            Some(&session_id),
            200,
            500,
        )
        .unwrap();
        let third_page = read_stack_folder_page_with_session(
            root.to_str().unwrap(),
            Some(&session_id),
            400,
            500,
        )
        .unwrap();

        assert_eq!(first_page.total, 505);
        assert_eq!(first_page.items.len(), 200);
        assert!(first_page.has_more);
        assert_eq!(second_page.items.len(), 200);
        assert!(second_page.has_more);
        assert_eq!(third_page.items.len(), 105);
        assert!(!third_page.has_more);
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn preserves_original_symlink_paths_when_materializing_page_items() {
        let root = test_dir("symlink-page-items");
        let target = root.join("target-folder");
        let live_link = root.join("Folder Alias");
        let broken_link = root.join("Broken Alias");
        fs::create_dir_all(&target).unwrap();

        if create_dir_symlink(&target, &live_link).is_err()
            || create_dir_symlink(&root.join("missing-target"), &broken_link).is_err()
        {
            fs::remove_dir_all(root).ok();
            return;
        }

        let page = read_stack_folder_page(root.to_str().unwrap(), 0, 10).unwrap();
        let live_item = page
            .items
            .iter()
            .find(|item| item.name == "Folder Alias")
            .unwrap();
        let broken_item = page
            .items
            .iter()
            .find(|item| item.name == "Broken Alias")
            .unwrap();

        assert_eq!(PathBuf::from(&live_item.path), live_link);
        assert_eq!(live_item.name, "Folder Alias");
        assert_eq!(live_item.kind, "folder");
        assert!(live_item.is_symlink || live_item.is_reparse_point);

        assert_eq!(PathBuf::from(&broken_item.path), broken_link);
        assert_eq!(broken_item.name, "Broken Alias");
        assert!(broken_item.is_symlink || broken_item.is_reparse_point);
        assert!(page.warnings.is_empty());

        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn builds_partial_listing_warnings_with_optional_paths() {
        let warning = stack_folder_warning(
            Some(PathBuf::from(r"C:\missing\child")),
            "denied".to_string(),
        );

        assert_eq!(warning.path.as_deref(), Some(r"C:\missing\child"));
        assert_eq!(warning.message, "denied");
    }

    #[test]
    fn suggests_stack_paths_with_directories_only_sorted_and_bounded() {
        let root = test_dir("path-suggestions");
        fs::create_dir_all(root.join("zulu")).unwrap();
        fs::create_dir_all(root.join("Alpha")).unwrap();
        fs::write(root.join("aardvark.txt"), b"x").unwrap();

        let suggestions = super::suggest_stack_paths_blocking(
            root.to_string_lossy().into_owned(),
            "".into(),
            Some(1),
        )
        .unwrap();

        assert_eq!(suggestions.len(), 1);
        assert_eq!(suggestions[0].name, "Alpha");
        assert!(suggestions[0].path.ends_with("Alpha"));
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn suggests_stack_paths_returns_structured_errors_for_invalid_parent() {
        let root = test_dir("path-suggestions-file-parent");
        fs::create_dir_all(&root).unwrap();
        let file = root.join("file.txt");
        fs::write(&file, b"x").unwrap();

        let error = super::suggest_stack_paths_blocking(
            file.to_string_lossy().into_owned(),
            "".into(),
            Some(20),
        )
        .unwrap_err();

        assert!(error.contains("Folder unavailable"));
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn chooses_copy_destination_when_name_exists() {
        let root = test_dir("copy-destination");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("plan.txt"), b"one").unwrap();
        let next = available_destination_path(&root, Path::new("plan.txt")).unwrap();

        assert!(next.ends_with("plan - Copy (1).txt"));
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn rejects_copying_folder_into_itself_or_descendant() {
        let root = test_dir("self-copy");
        let source = root.join("A");
        fs::create_dir_all(source.join("child")).unwrap();

        let result = copy_dir(&source, &source.join("A"));

        assert!(result.is_err());
        assert!(!source.join("A").exists());
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn refuses_to_copy_symlink_directories_when_supported() {
        let root = test_dir("symlink-copy");
        let target = root.join("target");
        let link = root.join("link");
        let destination = root.join("destination");
        fs::create_dir_all(&target).unwrap();
        fs::write(target.join("child.txt"), b"x").unwrap();

        if create_dir_symlink(&target, &link).is_err() {
            fs::remove_dir_all(root).ok();
            return;
        }

        let item = stack_item_from_path(link.clone()).unwrap();
        assert!(item.is_symlink || item.is_reparse_point);
        let result = super::copy_path(&link, &destination);

        assert!(result.is_err());
        assert!(!destination.exists());
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn clipboard_mode_debug_labels_remain_stable() {
        assert_eq!(format!("{:?}", ClipboardMode::Copy), "Copy");
        assert_eq!(format!("{:?}", ClipboardMode::Cut), "Cut");
    }

    #[test]
    fn maps_preferred_drop_effect_to_clipboard_mode() {
        assert_eq!(clipboard_mode_from_drop_effect(0), ClipboardMode::Copy);
        assert_eq!(clipboard_mode_from_drop_effect(1), ClipboardMode::Copy);
        assert_eq!(clipboard_mode_from_drop_effect(2), ClipboardMode::Cut);
        assert_eq!(clipboard_mode_from_drop_effect(3), ClipboardMode::Cut);
    }

    #[test]
    fn move_fallback_copies_then_deletes_source() {
        let root = test_dir("move-fallback");
        let source = root.join("source.txt");
        let destination = root.join("destination.txt");
        fs::create_dir_all(&root).unwrap();
        fs::write(&source, b"moved").unwrap();

        move_path_with_rename(&source, &destination, |_source, _destination| {
            Err(io::Error::new(
                io::ErrorKind::Other,
                "forced rename failure",
            ))
        })
        .unwrap();

        assert!(!source.exists());
        assert_eq!(fs::read(&destination).unwrap(), b"moved");
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn paste_result_preserves_successes_and_reports_failures() {
        let root = test_dir("partial-paste");
        let source_dir = root.join("source");
        let destination = root.join("destination");
        let journal_dir = root.join("journal");
        fs::create_dir_all(&source_dir).unwrap();
        fs::create_dir_all(&destination).unwrap();
        fs::create_dir_all(&journal_dir).unwrap();
        let good = source_dir.join("good.txt");
        let missing = source_dir.join("missing.txt");
        fs::write(&good, b"ok").unwrap();

        let clipboard = StackClipboard {
            mode: ClipboardMode::Copy,
            paths: vec![good, missing.clone()],
        };
        let result = paste_clipboard_items(&clipboard, &destination, Some(&journal_dir));

        assert_eq!(result.pasted.len(), 1);
        assert_eq!(result.failures.len(), 1);
        assert_eq!(result.failures[0].path, missing.to_string_lossy());
        assert!(destination.join("good.txt").exists());
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn resolves_supported_shell_aliases_for_pinning() {
        let profile = Path::new(r"C:\Users\tester");
        assert_eq!(
            resolve_stack_alias_with_profile("shell:Profile", profile).unwrap(),
            PathBuf::from(r"C:\Users\tester")
        );
        assert_eq!(
            resolve_stack_alias_with_profile("shell:Desktop", profile).unwrap(),
            PathBuf::from(r"C:\Users\tester\Desktop")
        );
        assert_eq!(
            resolve_stack_alias_with_profile("shell:Personal", profile).unwrap(),
            PathBuf::from(r"C:\Users\tester\Documents")
        );
        assert_eq!(
            resolve_stack_alias_with_profile("shell:Downloads", profile).unwrap(),
            PathBuf::from(r"C:\Users\tester\Downloads")
        );
        assert!(resolve_stack_alias_with_profile("shell:Unknown", profile).is_none());
    }

    #[test]
    fn maps_windows_file_attribute_bits() {
        assert_eq!(stack_file_attributes_from_bits(0), (false, false, false));
        assert_eq!(stack_file_attributes_from_bits(0x2), (true, false, false));
        assert_eq!(
            stack_file_attributes_from_bits(0x1 | 0x4),
            (false, true, true)
        );
    }

    #[test]
    fn stack_item_reports_readonly_metadata() {
        let root = test_dir("readonly-metadata");
        fs::create_dir_all(&root).unwrap();
        let file = root.join("locked.txt");
        fs::write(&file, b"locked").unwrap();
        let mut permissions = fs::metadata(&file).unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&file, permissions).unwrap();

        let item = stack_item_from_path(file.clone()).unwrap();

        assert!(item.is_readonly);
        let mut permissions = fs::metadata(&file).unwrap().permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        // Windows-only test: clears the readonly attribute
        permissions.set_readonly(false);
        fs::set_permissions(&file, permissions).ok();
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn reorders_pins_by_requested_paths_and_keeps_unspecified_tail() {
        let pins = vec![
            test_pin("One", r"C:\Pins\One"),
            test_pin("Two", r"C:\Pins\Two"),
            test_pin("Three", r"C:\Pins\Three"),
        ];

        let reordered = reorder_pins_by_paths(
            pins,
            &[r"C:\Pins\Three".to_string(), r"C:\Pins\One".to_string()],
        );

        assert_eq!(
            reordered
                .iter()
                .map(|pin| pin.name.as_str())
                .collect::<Vec<_>>(),
            vec!["Three", "One", "Two"]
        );
    }

    #[test]
    fn backs_up_corrupt_pin_store_file() {
        let root = test_dir("corrupt-pins");
        fs::create_dir_all(&root).unwrap();
        let path = root.join("stack-folders-v1.json");
        fs::write(&path, b"not json").unwrap();

        backup_corrupt_pin_store(&path).unwrap();

        assert!(!path.exists());
        let backups = fs::read_dir(&root)
            .unwrap()
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| {
                path.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("stack-folders-v1.json.corrupt-")
            })
            .collect::<Vec<_>>();
        assert_eq!(backups.len(), 1);
        fs::remove_dir_all(root).ok();
    }

    fn test_dir(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "jasonshell-stack-popup-{name}-{}",
            std::process::id()
        ))
    }

    fn test_pin(name: &str, path: &str) -> PinnedStackFolder {
        PinnedStackFolder {
            id: path.to_string(),
            name: name.to_string(),
            path: path.to_string(),
        }
    }

    #[cfg(windows)]
    fn platform_path(path: &str) -> String {
        path.to_string()
    }

    #[cfg(not(windows))]
    fn platform_path(path: &str) -> String {
        path.replace('\\', "/")
    }

    #[cfg(unix)]
    fn create_dir_symlink(target: &Path, link: &Path) -> std::io::Result<()> {
        std::os::unix::fs::symlink(target, link)
    }

    #[cfg(windows)]
    fn create_dir_symlink(target: &Path, link: &Path) -> std::io::Result<()> {
        std::os::windows::fs::symlink_dir(target, link)
    }

    #[test]
    fn normalize_file_uri_paths() {
        let file = test_dir("file-uri").join("example.txt");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, b"ok").unwrap();
        let canonical = fs::canonicalize(&file).unwrap();
        let uri = format!("file:///{}", canonical.to_string_lossy().replace('\\', "/"));
        let resolved = super::normalize_existing_path(&uri).unwrap();
        assert_eq!(fs::canonicalize(resolved).unwrap(), canonical);
        fs::remove_file(&file).ok();
    }

    #[test]
    fn normalizes_file_uri_candidate_forms() {
        assert_eq!(
            super::normalize_stack_path_candidate("file:///C:/Dev/My%20Repo"),
            platform_path(r"C:\Dev\My Repo")
        );
        assert_eq!(
            super::normalize_stack_path_candidate("file://localhost/C:/Dev/Repo"),
            platform_path(r"C:\Dev\Repo")
        );
        assert_eq!(
            super::normalize_stack_path_candidate("file://server/share/My%20Repo"),
            r"\\server\share\My Repo"
        );
    }

    #[test]
    fn strips_extended_windows_prefixes_from_stack_paths() {
        assert_eq!(
            super::stack_display_path_string(r"\\?\C:\Dev\Repo"),
            platform_path(r"C:\Dev\Repo")
        );
        assert_eq!(
            super::stack_display_path_string(r"\\?\UNC\server\share\Repo"),
            r"\\server\share\Repo"
        );
        assert_eq!(
            super::normalize_stack_path_candidate(r"\\?\C:\Dev\Repo"),
            platform_path(r"C:\Dev\Repo")
        );
    }

    #[test]
    fn matches_stale_pins_by_raw_normalized_path() {
        assert!(paths_match_for_unpin(
            r"C:\Offline\Stack",
            r"file:///C:/Offline/Stack"
        ));
        assert!(paths_match_for_unpin(
            r"\\server\share\Stack",
            r"file://server/share/Stack"
        ));
        assert!(!paths_match_for_unpin(
            r"C:\Offline\Stack",
            r"C:\Offline\Other"
        ));
    }

    #[test]
    fn creates_new_folder() {
        let root = test_dir("new-folder");
        fs::create_dir_all(&root).unwrap();
        let folder_name = "SubFolder";
        let item = super::file_ops::new_stack_folder_path(
            root.to_str().unwrap().to_string(),
            folder_name.to_string(),
        )
        .unwrap();
        assert_eq!(item.name, folder_name);
        assert!(Path::new(&item.path).exists());
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn deletes_file_and_folder() {
        let root = test_dir("delete-test");
        fs::create_dir_all(root.join("Folder")).unwrap();
        fs::write(root.join("File.txt"), b"x").unwrap();
        tauri::async_runtime::block_on(super::file_ops::delete_stack_item_path_async(
            root.join("File.txt").to_str().unwrap().to_string(),
        ))
        .unwrap();
        assert!(!root.join("File.txt").exists());
        tauri::async_runtime::block_on(super::file_ops::delete_stack_item_path_async(
            root.join("Folder").to_str().unwrap().to_string(),
        ))
        .unwrap();
        assert!(!root.join("Folder").exists());
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn async_delete_deletes_nested_folder_and_preserves_missing_error() {
        let root = test_dir("async-delete-test");
        fs::create_dir_all(root.join("Folder").join("Nested")).unwrap();
        fs::write(root.join("Folder").join("Nested").join("File.txt"), b"x").unwrap();

        tauri::async_runtime::block_on(super::file_ops::delete_stack_item_path_async(
            root.join("Folder").to_string_lossy().to_string(),
        ))
        .unwrap();

        assert!(!root.join("Folder").exists());
        let missing =
            tauri::async_runtime::block_on(super::file_ops::delete_stack_item_path_async(
                root.join("Missing").to_string_lossy().to_string(),
            ))
            .unwrap_err();
        assert!(missing.contains("Failed to resolve stack path"));
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn archive_extraction_runner_preserves_process_error_contract() {
        let root = test_dir("archive-runner-error");
        fs::create_dir_all(&root).unwrap();
        let plan = super::ArchiveExtractionPlan {
            executable: root.join("missing-extractor.exe"),
            args: Vec::new(),
            destination_path: root.clone(),
            expected_created_folder: None,
        };

        let error = super::run_archive_extraction_plan(plan).unwrap_err();

        assert!(error.starts_with("Failed to extract archive:"));
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn archive_extraction_timeout_is_clamped_and_source_avoids_raw_status() {
        std::env::set_var("JASONSHELL_ARCHIVE_EXTRACTION_TIMEOUT_SECS", "5");
        assert_eq!(super::archive_extraction_timeout(), Duration::from_secs(30));
        std::env::set_var("JASONSHELL_ARCHIVE_EXTRACTION_TIMEOUT_SECS", "7200");
        assert_eq!(
            super::archive_extraction_timeout(),
            Duration::from_secs(3600)
        );
        std::env::remove_var("JASONSHELL_ARCHIVE_EXTRACTION_TIMEOUT_SECS");

        let stack_source = include_str!("stack_popup.rs");
        let archive_body = stack_source
            .split("pub async fn extract_stack_archive(")
            .nth(1)
            .and_then(|value| value.split("fn run_archive_extraction_plan").next())
            .expect("archive extraction body present");
        assert!(archive_body.contains(
            "tauri::async_runtime::spawn_blocking(move || run_archive_extraction_plan(plan))"
        ));
        assert!(!archive_body.contains(".status()"));

        let runner_body = stack_source
            .split("fn run_archive_extraction_plan(plan: ArchiveExtractionPlan) -> Result<(), String> {")
            .nth(1)
            .and_then(|value| value.split("#[cfg(test)]").next())
            .expect("archive runner body present");
        assert!(runner_body.contains("process_runner::ProcessRunSpec"));
        assert!(!runner_body.contains("Command::new"));
    }

    #[test]
    fn stack_long_running_file_op_commands_use_spawn_blocking_boundaries() {
        let stack_source = include_str!("stack_popup.rs");
        let file_ops_source = include_str!("stack_popup/file_ops.rs");
        let clipboard_source = include_str!("stack_popup/clipboard.rs");

        assert!(stack_source.contains("pub async fn paste_stack_items("));
        assert!(stack_source
            .contains("clipboard::paste_stack_clipboard_items_async(&state, destination).await"));
        assert!(stack_source.contains("pub async fn extract_stack_archive("));
        assert!(stack_source.contains(
            "tauri::async_runtime::spawn_blocking(move || run_archive_extraction_plan(plan))"
        ));

        assert!(file_ops_source.contains("pub(crate) async fn delete_stack_item_path_async("));
        assert!(file_ops_source
            .contains("tauri::async_runtime::spawn_blocking(move || delete_path(&target))"));
        assert!(clipboard_source.contains("pub(crate) async fn paste_stack_clipboard_items_async("));
        let paste_body = clipboard_source
            .split("pub(crate) async fn paste_stack_clipboard_items_async(")
            .nth(1)
            .and_then(|value| value.split("fn update_cut_clipboard_after_paste").next())
            .expect("paste body present");
        assert!(paste_body.contains("tauri::async_runtime::spawn_blocking(move || {"));
        // Whitespace/CRLF-insensitive: the call may carry trailing cfg-gated
        // args (undo tracking), but the leading args must stay in order and
        // the call must live inside the spawn_blocking closure.
        let squashed: String = paste_body.chars().filter(|c| !c.is_whitespace()).collect();
        let spawn_at = squashed
            .find("tauri::async_runtime::spawn_blocking(move||{")
            .expect("spawn_blocking closure present");
        let call_at = squashed
            .find("paste_clipboard_items_progress(&clipboard,&destination,journal_dir.as_deref(),&worker_window,&mutprogress")
            .expect("progress paste call with ordered leading args present");
        let join_at = squashed[spawn_at..]
            .find(".await")
            .map(|offset| spawn_at + offset)
            .expect("spawn_blocking is awaited");
        assert!(
            spawn_at < call_at && call_at < join_at,
            "paste call must sit inside the spawn_blocking closure"
        );
        assert!(paste_body.contains("let worker_window = window.clone();"));
        assert!(paste_body.contains("recovery_journal_dir(app_handle)?"));
        assert!(paste_body.contains("journal_dir.as_deref()"));
    }
    #[test]
    fn stack_popup_setwindowpos_uses_noactivate_for_z_order_changes() {
        let stack_source = include_str!("stack_popup.rs");

        assert!(stack_source.contains("SWP_NOACTIVATE"));
        assert!(stack_source.contains("SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE"));
    }

    #[test]
    fn stack_icon_resolution_cache_reuses_cached_path_icons() {
        let root = test_dir("icon-cache");
        fs::create_dir_all(&root).unwrap();
        let file = root.join("alpha.txt");
        fs::write(&file, b"x").unwrap();
        let path = file.to_string_lossy().to_string();

        let first = resolve_stack_item_icons_for_paths(vec![path.clone()]).unwrap();
        let second = resolve_stack_item_icons_for_paths(vec![path.clone()]).unwrap();

        assert_eq!(first.items.len(), 1);
        assert_eq!(second.items.len(), 1);
        assert!(!first.items[0].cache_hit);
        assert!(second.items[0].cache_hit);
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn stack_icon_resolution_returns_none_for_missing_paths_without_failing_batch() {
        let missing = test_dir("missing-icon")
            .join("does-not-exist.bin")
            .to_string_lossy()
            .to_string();

        let batch = resolve_stack_item_icons_for_paths(vec![missing.clone()]).unwrap();
        assert_eq!(batch.items.len(), 1);
        assert_eq!(batch.items[0].path, missing);
        assert_eq!(batch.items[0].icon_url, None);
    }

    #[test]
    fn stack_icon_resolution_batch_limit_stays_bounded() {
        let roots = (0..200usize)
            .map(|index| format!(r"C:\temp\path-{index:03}.txt"))
            .collect::<Vec<_>>();
        let bounded = resolve_stack_item_icons_batch(roots, 24);

        assert!(bounded.len() <= 24);
    }

    #[test]
    fn async_stack_icon_resolution_preserves_batch_contract() {
        let roots = (0..64usize)
            .map(|index| format!(r"C:\temp\async-path-{index:03}.txt"))
            .collect::<Vec<_>>();

        let batch = tauri::async_runtime::block_on(resolve_stack_item_icons_for_paths_async(roots))
            .unwrap();

        assert_eq!(batch.requested_count, 64);
        assert_eq!(batch.max_batch_size, 24);
        assert!(batch.truncated);
        assert!(batch.items.len() <= 24);
        assert_eq!(batch.resolved_count, batch.items.len());
        assert_eq!(batch.cache_hits + batch.cache_misses, batch.items.len());
    }

    #[test]
    fn archive_kind_from_path_accepts_zip_rar_files_only() {
        let root = test_dir("archive-kind");
        fs::create_dir_all(root.join("folder.zip")).unwrap();
        fs::write(root.join("bundle.zip"), b"zip").unwrap();
        fs::write(root.join("BUNDLE.ZIP"), b"zip").unwrap();
        fs::write(root.join("bundle.rar"), b"rar").unwrap();
        fs::write(root.join("bundle.7z"), b"7z").unwrap();
        fs::write(root.join("bundle"), b"none").unwrap();

        assert_eq!(
            super::ArchiveKind::from_path(&root.join("bundle.zip")),
            Some(super::ArchiveKind::Zip)
        );
        assert_eq!(
            super::ArchiveKind::from_path(&root.join("BUNDLE.ZIP")),
            Some(super::ArchiveKind::Zip)
        );
        assert_eq!(
            super::ArchiveKind::from_path(&root.join("bundle.rar")),
            Some(super::ArchiveKind::Rar)
        );
        assert_eq!(super::ArchiveKind::from_path(&root.join("bundle.7z")), None);
        assert_eq!(super::ArchiveKind::from_path(&root.join("bundle")), None);
        assert_eq!(
            super::ArchiveKind::from_path(&root.join("folder.zip")),
            None
        );

        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn archive_7zip_candidates_include_program_files_and_path_fallback() {
        let candidates = super::seven_zip_discovery_candidates();
        assert!(candidates
            .iter()
            .any(|candidate| candidate.ends_with(r"7-Zip\7z.exe")));
        assert!(!candidates
            .iter()
            .any(|candidate| candidate == Path::new("7z.exe")));
    }

    #[test]
    fn archive_extraction_plan_vectorizes_paths_with_spaces() {
        let root = test_dir("archive-plan spaces");
        fs::create_dir_all(&root).unwrap();
        let archive = root.join("release build.rar");
        fs::write(&archive, b"rar").unwrap();

        let plan = super::build_archive_extraction_plan(
            &archive,
            super::ArchiveDestinationMode::Folder,
            super::ArchiveExtractor::SevenZip,
            Some(root.join("Tools Dir").join("7z.exe")),
        )
        .unwrap();

        assert_eq!(plan.executable, root.join("Tools Dir").join("7z.exe"));
        assert!(plan
            .args
            .iter()
            .any(|arg| arg == &archive.to_string_lossy().to_string()));
        assert!(plan
            .args
            .iter()
            .any(|arg| arg == &format!("-o{}", root.join("release build").to_string_lossy())));
        assert!(!plan.args.join(" ").contains('"'));

        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn archive_extraction_plan_keeps_builtin_and_7zip_zip_modes_distinct() {
        let root = test_dir("archive-plan-modes");
        fs::create_dir_all(&root).unwrap();
        let archive = root.join("bundle.zip");
        fs::write(&archive, b"zip").unwrap();

        let builtin = super::build_archive_extraction_plan(
            &archive,
            super::ArchiveDestinationMode::Folder,
            super::ArchiveExtractor::Builtin,
            None,
        )
        .unwrap();
        assert_eq!(builtin.executable, Path::new("powershell.exe"));
        assert!(builtin
            .args
            .iter()
            .any(|arg| arg.contains("Expand-Archive")));

        let seven_zip_path = root.join("7z.exe");
        let seven_zip = super::build_archive_extraction_plan(
            &archive,
            super::ArchiveDestinationMode::Folder,
            super::ArchiveExtractor::SevenZip,
            Some(seven_zip_path.clone()),
        )
        .unwrap();
        assert_eq!(seven_zip.executable, seven_zip_path);
        assert!(seven_zip.args.iter().any(|arg| arg == "x"));

        let missing_seven_zip = super::build_archive_extraction_plan(
            &archive,
            super::ArchiveDestinationMode::Folder,
            super::ArchiveExtractor::SevenZip,
            None,
        )
        .unwrap_err();
        assert_eq!(
            missing_seven_zip,
            "7-Zip is required to use 7-Zip extraction"
        );

        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn read_stack_folder_page_lists_zip_contents_as_stack_rows() {
        let root = test_dir("zip-browser");
        fs::create_dir_all(&root).unwrap();
        let archive = root.join("bundle.zip");
        let file = fs::File::create(&archive).unwrap();
        let mut writer = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default();
        writer.add_directory("docs/", options).unwrap();
        writer.start_file("docs/readme.md", options).unwrap();
        use std::io::Write;
        writer.write_all(b"hello").unwrap();
        writer.start_file("app.exe", options).unwrap();
        writer.write_all(b"exe").unwrap();
        writer.finish().unwrap();

        let page = super::read_stack_folder_page(archive.to_str().unwrap(), 0, 20).unwrap();
        assert_eq!(page.path, archive.to_string_lossy());
        assert_eq!(
            page.items
                .iter()
                .map(|item| (&item.name, &item.kind))
                .collect::<Vec<_>>(),
            vec![
                (&"docs".to_string(), &"folder".to_string()),
                (&"app.exe".to_string(), &"file".to_string())
            ]
        );
        assert!(page
            .items
            .iter()
            .any(|item| item.path.ends_with(r"bundle.zip\docs")));

        let nested_path = format!(r"{}\docs", archive.to_string_lossy());
        let nested = super::read_stack_folder_page(&nested_path, 0, 20).unwrap();
        assert_eq!(
            nested
                .items
                .iter()
                .map(|item| item.name.as_str())
                .collect::<Vec<_>>(),
            vec!["readme.md"]
        );

        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn read_stack_folder_command_accepts_zip_paths() {
        let root = test_dir("zip-browser-command");
        fs::create_dir_all(&root).unwrap();
        let archive = root.join("bundle.zip");
        let file = fs::File::create(&archive).unwrap();
        let mut writer = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default();
        writer.start_file("app.exe", options).unwrap();
        use std::io::Write;
        writer.write_all(b"exe").unwrap();
        writer.finish().unwrap();

        let page = super::read_stack_folder_blocking(
            archive.to_string_lossy().to_string(),
            0,
            Some(20),
            None,
        )
        .unwrap();
        assert_eq!(
            page.items
                .iter()
                .map(|item| item.name.as_str())
                .collect::<Vec<_>>(),
            vec!["app.exe"]
        );

        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn stack_item_properties_plan_validates_existing_paths() {
        let root = test_dir("properties-plan");
        fs::create_dir_all(&root).unwrap();
        let file = root.join("server file.ts");
        fs::write(&file, b"ts").unwrap();

        let plan = super::build_stack_item_properties_plan(&file).unwrap();
        assert_eq!(plan.path, file);
        assert_eq!(plan.verb, "properties");
        assert!(plan.invoke_id_list);

        assert!(super::build_stack_item_properties_plan(&root.join("missing.ts")).is_err());
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn windows_explorer_reveal_select_arg_requests_new_window_and_keeps_select_path_together() {
        let path = PathBuf::from(r"C:\Users\Jason\server file.ts");

        assert_eq!(
            windows_explorer_reveal_select_arg(&path),
            r"/n,/select,C:\Users\Jason\server file.ts"
        );
    }

    #[test]
    fn windows_explorer_reveal_show_mode_maximizes_only_hidden_directories() {
        assert_eq!(
            windows_explorer_reveal_show_mode(true, true),
            WindowsExplorerRevealShowMode::Maximized
        );
        assert_eq!(
            windows_explorer_reveal_show_mode(true, false),
            WindowsExplorerRevealShowMode::Restored
        );
        assert_eq!(
            windows_explorer_reveal_show_mode(false, true),
            WindowsExplorerRevealShowMode::Restored
        );
    }

    #[test]
    fn windows_explorer_reveal_launch_plan_preserves_fixed_executable_and_single_parameter() {
        let root = test_dir("reveal-launch-plan");
        fs::create_dir_all(&root).unwrap();
        let file = root.join("server file.ts");
        fs::write(&file, b"ts").unwrap();

        let plan = windows_explorer_reveal_launch_plan(&file).unwrap();

        assert_eq!(plan.executable, "explorer.exe");
        assert_eq!(
            plan.parameters,
            format!("/n,/select,{}", file.to_string_lossy())
        );
        assert_eq!(plan.show_mode, WindowsExplorerRevealShowMode::Restored);
        fs::remove_dir_all(root).ok();
    }
}

#[cfg(all(test, windows))]
mod poison_recovery_tests {
    use super::*;
    use std::sync::Arc;

    fn poison<T: Send + 'static>(mutex: &Arc<Mutex<T>>) {
        let worker = Arc::clone(mutex);
        let _ = std::thread::spawn(move || {
            let _guard = worker.lock().unwrap();
            panic!("poison on purpose");
        })
        .join();
        assert!(mutex.is_poisoned());
    }

    #[test]
    fn a_poisoned_transfer_lock_still_reserves_records_and_releases_the_undo_permit() {
        let transfer = Arc::new(Mutex::new(StackTransferState::default()));
        poison(&transfer);
        let permit = transfer
            .lock_or_recover()
            .move_undo
            .reserve()
            .expect("reserve after poison");
        // A second concurrent move is still refused while the permit is held (consistent busy flag).
        assert!(transfer.lock_or_recover().move_undo.reserve().is_err());
        // owner None: the move is recorded as not undoable, but the call completes (`Some`).
        assert_eq!(
            record_stack_move(&transfer, &permit, None, 1, Vec::new()),
            Some(None)
        );
        assert_eq!(
            record_stack_move(&transfer, &permit, None, 0, Vec::new()),
            None
        );
        drop(permit);
        assert!(transfer.lock_or_recover().move_undo.reserve().is_ok());
    }

    #[test]
    fn a_poisoned_window_lock_still_clears_the_native_drag_flag() {
        let window = Arc::new(Mutex::new(StackPopupWindowState::default()));
        window.lock_or_recover().native_drag_active = true;
        poison(&window);
        // The NativeDragHold::drop path.
        window.lock_or_recover().native_drag_active = false;
        assert!(!window.lock_or_recover().native_drag_active);
    }
}
