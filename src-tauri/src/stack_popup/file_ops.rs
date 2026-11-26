use crate::stack_popup::items::stack_item_from_path;
use crate::stack_popup::models::StackItem;
use crate::stack_popup::paths::{
    normalize_existing_dir, normalize_existing_path, validate_child_name,
};
use crate::stack_popup::recovery_journal::{
    new_recovery_operation_id, recovery_journal_path, write_recovery_journal_atomic,
    RecoveryJournalEntry, RecoveryJournalManifest, RecoveryJournalOperationKind,
    RecoveryJournalState,
};
use crate::stack_popup::reparse::reparse_kind_of_path;
use std::collections::HashSet;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WindowsExplorerRevealShowMode {
    Restored,
    Maximized,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct WindowsExplorerRevealLaunchPlan {
    pub(crate) executable: &'static str,
    pub(crate) parameters: String,
    pub(crate) show_mode: WindowsExplorerRevealShowMode,
}

pub(crate) fn rename_stack_item_path(path: String, new_name: String) -> Result<StackItem, String> {
    let source = PathBuf::from(normalize_existing_path(&path)?);
    let new_name = validate_child_name(&new_name)?;
    let parent = source
        .parent()
        .ok_or_else(|| "Cannot rename a root path".to_string())?;
    let destination = parent.join(new_name);
    if destination.exists() {
        return Err("A file or folder with that name already exists".to_string());
    }
    fs::rename(&source, &destination)
        .map_err(|error| format!("Failed to rename stack item: {error}"))?;
    stack_item_from_path(destination)
}

/// Async wrapper over `delete_path`, kept for the behavioural delete tests (the
/// single-item `delete_stack_item` command was removed; `delete_stack_items` is
/// the only delete entry point).
#[cfg(test)]
pub(crate) async fn delete_stack_item_path_async(path: String) -> Result<(), String> {
    let target = PathBuf::from(normalize_existing_path(&path)?);
    tauri::async_runtime::spawn_blocking(move || delete_path(&target))
        .await
        .map_err(|error| format!("Failed to join stack delete task: {error}"))?
}

pub(crate) fn new_stack_folder_path(parent: String, name: String) -> Result<StackItem, String> {
    let parent = PathBuf::from(normalize_existing_dir(&parent)?);
    let name = validate_child_name(&name)?;
    let destination = parent.join(name);
    if destination.exists() {
        return Err("A file or folder with that name already exists".to_string());
    }
    fs::create_dir(&destination).map_err(|error| format!("Failed to create folder: {error}"))?;
    stack_item_from_path(destination)
}

pub(crate) fn new_stack_text_file_path(parent: String) -> Result<StackItem, String> {
    let parent = PathBuf::from(normalize_existing_dir(&parent)?);
    let destination = next_new_text_document_path(&parent)?;
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&destination)
        .map_err(|error| format!("Failed to create text file: {error}"))?;
    stack_item_from_path(destination)
}

pub(crate) fn open_terminal_here_path(path: String) -> Result<(), String> {
    let directory = PathBuf::from(normalize_existing_dir(&path)?);
    launch_terminal_at_dir(&directory)
}

pub(crate) fn next_new_text_document_path(parent: &Path) -> Result<PathBuf, String> {
    let first = parent.join("New Text Document.txt");
    if !first.exists() {
        return Ok(first);
    }

    for index in 2..1000 {
        let candidate = parent.join(format!("New Text Document ({index}).txt"));
        if !candidate.exists() {
            return Ok(candidate);
        }
    }

    Err("Could not choose a New Text Document name".to_string())
}

/// One terminal launch attempt. The directory is only ever passed through the
/// process working directory (and, for Windows Terminal, a single `-d` argv
/// entry with `;` escaped); it is never embedded in shell script text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TerminalLaunchPlan {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    pub current_dir: PathBuf,
}

/// Plans in preference order: Windows Terminal (when resolved), PowerShell, cmd.
pub(crate) fn terminal_launch_plans(
    directory: &Path,
    system32: &Path,
    wt: Option<PathBuf>,
) -> Vec<TerminalLaunchPlan> {
    let mut plans = Vec::new();
    if let Some(wt) = wt {
        // wt treats a bare `;` as a subcommand separator.
        let lossy = directory.as_os_str().to_string_lossy();
        let start_dir = if lossy.contains(';') {
            OsString::from(lossy.replace(';', r"\;"))
        } else {
            directory.as_os_str().to_os_string()
        };
        plans.push(TerminalLaunchPlan {
            program: wt,
            args: vec![OsString::from("-d"), start_dir],
            current_dir: directory.to_path_buf(),
        });
    }
    plans.push(TerminalLaunchPlan {
        program: system32
            .join("WindowsPowerShell")
            .join("v1.0")
            .join("powershell.exe"),
        args: vec![OsString::from("-NoExit"), OsString::from("-NoLogo")],
        current_dir: directory.to_path_buf(),
    });
    // cmd.exe cannot use a UNC working directory (it falls back to %SystemRoot%
    // and the folder would silently be wrong), so it is not offered for UNC paths.
    if !directory.as_os_str().to_string_lossy().starts_with(r"\\") {
        plans.push(TerminalLaunchPlan {
            program: system32.join("cmd.exe"),
            args: vec![OsString::from("/K")],
            current_dir: directory.to_path_buf(),
        });
    }
    plans
}

#[cfg(target_os = "windows")]
fn launch_terminal_at_dir(directory: &Path) -> Result<(), String> {
    use std::process::Command;

    let system_root =
        std::env::var_os("SystemRoot").ok_or_else(|| "SystemRoot is unavailable".to_string())?;
    let system32 = PathBuf::from(system_root).join("System32");
    // The Windows Terminal app-execution alias lives under WindowsApps, not System32.
    let wt = std::env::var_os("LOCALAPPDATA")
        .map(|local| {
            PathBuf::from(local)
                .join("Microsoft")
                .join("WindowsApps")
                .join("wt.exe")
        })
        .filter(|path| path.is_absolute() && path.exists());

    let mut last_error = None;
    for plan in terminal_launch_plans(directory, &system32, wt) {
        match Command::new(&plan.program)
            .args(&plan.args)
            .current_dir(&plan.current_dir)
            .spawn()
        {
            Ok(_) => return Ok(()),
            Err(error) => last_error = Some(error),
        }
    }
    Err(match last_error {
        Some(error) => format!("Failed to open terminal here: {error}"),
        None => "Failed to open terminal here".to_string(),
    })
}

#[cfg(not(target_os = "windows"))]
fn launch_terminal_at_dir(_directory: &Path) -> Result<(), String> {
    Err("Open Terminal Here is only available on Windows".to_string())
}

pub(crate) fn reveal_stack_item_path(path: String) -> Result<(), String> {
    let path = normalize_existing_path(&path)?;
    #[cfg(target_os = "windows")]
    {
        let path = PathBuf::from(path);
        let plan = windows_explorer_reveal_launch_plan(&path)?;
        launch_windows_explorer_reveal(&plan)
    }
    #[cfg(not(target_os = "windows"))]
    {
        crate::shell_paths::open_shell_path_blocking(path)
    }
}

pub(crate) fn windows_explorer_reveal_select_arg(path: &Path) -> String {
    format!("/n,/select,{}", path.to_string_lossy())
}

pub(crate) fn windows_explorer_reveal_launch_plan(
    path: &Path,
) -> Result<WindowsExplorerRevealLaunchPlan, String> {
    let metadata = fs::metadata(path)
        .map_err(|error| format!("Failed to inspect stack item before reveal: {error}"))?;
    Ok(WindowsExplorerRevealLaunchPlan {
        executable: "explorer.exe",
        parameters: windows_explorer_reveal_select_arg(path),
        show_mode: windows_explorer_reveal_show_mode(
            metadata.is_dir(),
            windows_file_metadata_is_hidden(&metadata),
        ),
    })
}

pub(crate) fn windows_explorer_reveal_show_mode(
    is_directory: bool,
    is_hidden: bool,
) -> WindowsExplorerRevealShowMode {
    if is_directory && is_hidden {
        WindowsExplorerRevealShowMode::Maximized
    } else {
        WindowsExplorerRevealShowMode::Restored
    }
}

#[cfg(target_os = "windows")]
fn windows_file_metadata_is_hidden(metadata: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_HIDDEN;

    metadata.file_attributes() & FILE_ATTRIBUTE_HIDDEN.0 != 0
}

#[cfg(not(target_os = "windows"))]
fn windows_file_metadata_is_hidden(_metadata: &fs::Metadata) -> bool {
    false
}

#[cfg(target_os = "windows")]
fn launch_windows_explorer_reveal(plan: &WindowsExplorerRevealLaunchPlan) -> Result<(), String> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::UI::Shell::{ShellExecuteExW, SHELLEXECUTEINFOW};
    use windows::Win32::UI::WindowsAndMessaging::{SW_RESTORE, SW_SHOWMAXIMIZED};

    fn to_wide(value: &OsStr) -> Vec<u16> {
        value.encode_wide().chain(std::iter::once(0)).collect()
    }

    let executable = plan.executable;
    let parameters = plan.parameters.clone();
    let show_mode = plan.show_mode;
    // Interactive shell call: bounded per-call STA thread, not an unmanaged pool thread.
    crate::ipc::workers::run_interactive_blocking("launch_windows_explorer_reveal", move || {
        let executable_wide = to_wide(OsStr::new(executable));
        let parameters_wide = to_wide(OsStr::new(&parameters));
        let mut execute_info = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            lpFile: PCWSTR(executable_wide.as_ptr()),
            lpParameters: PCWSTR(parameters_wide.as_ptr()),
            nShow: match show_mode {
                WindowsExplorerRevealShowMode::Restored => SW_RESTORE.0,
                WindowsExplorerRevealShowMode::Maximized => SW_SHOWMAXIMIZED.0,
            },
            ..Default::default()
        };
        unsafe { ShellExecuteExW(&mut execute_info) }
            .map_err(|error| format!("Failed to reveal stack item: {error}"))
    })
}

pub(crate) fn available_destination_path(
    destination: &Path,
    source: &Path,
) -> Result<PathBuf, String> {
    let file_name = source
        .file_name()
        .ok_or_else(|| "Stack item name is unavailable".to_string())?;
    let candidate = destination.join(file_name);
    if !candidate.exists() {
        return Ok(candidate);
    }
    let stem = source
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or("Copy");
    let extension = source.extension().and_then(|value| value.to_str());
    for index in 1..1000 {
        let copy_name = match extension {
            Some(extension) => format!("{stem} - Copy ({index}).{extension}"),
            None => format!("{stem} - Copy ({index})"),
        };
        let candidate = destination.join(copy_name);
        if !candidate.exists() {
            return Ok(candidate);
        }
    }
    Err("Could not choose a paste destination name".to_string())
}

#[cfg(test)]
pub(crate) fn copy_path(source: &Path, destination: &Path) -> Result<(), String> {
    let mut visited = HashSet::new();
    copy_path_inner(source, destination, &mut visited)
}

#[cfg(test)]
pub(crate) fn copy_path_with_journal(
    source: &Path,
    destination: &Path,
    journal_dir: Option<&Path>,
) -> Result<(), String> {
    copy_path_with_journal_progress(source, destination, journal_dir, &mut |_, _| {})
}

pub(crate) fn copy_path_with_journal_progress(
    source: &Path,
    destination: &Path,
    journal_dir: Option<&Path>,
    progress: &mut impl FnMut(&Path, u64),
) -> Result<(), String> {
    let operation_id = new_recovery_operation_id();
    let Some(journal_dir) = journal_dir else {
        return copy_path_progress(source, destination, progress);
    };
    let mut journal = journal_entry_for(
        source,
        destination,
        &operation_id,
        RecoveryJournalOperationKind::Copy,
        Some(journal_dir),
    )?;
    journal.transition_to(RecoveryJournalState::CopyStarted, now_ms());
    write_journal(Some(journal_dir), &operation_id, &journal)?;
    let res = copy_path_with_manifest_progress(source, destination, &mut journal, progress, false);
    match res {
        Ok(()) => {
            journal.transition_to(RecoveryJournalState::CopiedVerified, now_ms());
            journal.transition_to(RecoveryJournalState::Completed, now_ms());
            write_journal(Some(journal_dir), &operation_id, &journal)?;
            Ok(())
        }
        Err(message) => {
            journal.mark_failed(message.clone(), now_ms());
            write_journal(Some(journal_dir), &operation_id, &journal).ok();
            Err(message)
        }
    }
}

#[cfg(test)]
pub(crate) fn move_path_with_fallback(source: &Path, destination: &Path) -> Result<(), String> {
    move_path_with_rename(source, destination, |source, destination| {
        fs::rename(source, destination)
    })
}

#[cfg(test)]
pub(crate) fn move_path_with_fallback_journal(
    source: &Path,
    destination: &Path,
    journal_dir: Option<&Path>,
) -> Result<(), String> {
    move_path_with_fallback_journal_progress(
        source,
        destination,
        journal_dir,
        &mut |_, _| {},
        &mut || Ok(()),
        &mut || {},
        &mut |_| {},
    )
}

// The move routing policy (`plan_move_method`, `MoveMethod`) lives with the reparse
// classification it is built on, so the local-drop module can reuse it standalone.
pub(super) use crate::stack_popup::reparse::{plan_move_method, MoveMethod};

/// Message when a copy-then-delete move's copy step fails. `rename_error` is the cross-volume
/// rename failure that triggered the fallback, or `None` for a planned copy out of a sync root.
fn move_copy_failure(rename_error: &Option<io::Error>, copy_error: &str) -> String {
    match rename_error {
        Some(rename_error) => {
            format!("Failed to move stack item: {rename_error}; fallback copy failed: {copy_error}")
        }
        None => format!(
            "Failed to move stack item out of its OneDrive sync folder: copy failed: {copy_error}"
        ),
    }
}

/// A copy made from cloud content is complete only when every copied file is fully present on
/// disk: a destination still flagged recall-on-data-access or offline holds a stub, not data, and
/// the source must not be deleted on its strength.
fn ensure_copy_fully_present(path: &Path) -> Result<(), String> {
    let metadata = fs::symlink_metadata(path)
        .map_err(|error| format!("Failed to verify copied stack item: {error}"))?;
    if metadata_is_not_fully_present(&metadata) {
        return Err(format!(
            "Failed to verify copied stack item: {} is not fully present on disk",
            path.display()
        ));
    }
    if metadata.is_dir() {
        for entry in fs::read_dir(path)
            .map_err(|error| format!("Failed to verify copied stack folder: {error}"))?
        {
            let entry = entry
                .map_err(|error| format!("Failed to verify copied stack folder entry: {error}"))?;
            ensure_copy_fully_present(&entry.path())?;
        }
    }
    Ok(())
}

#[cfg(windows)]
fn metadata_is_not_fully_present(metadata: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;

    const FILE_ATTRIBUTE_OFFLINE: u32 = 0x0000_1000;
    const FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS: u32 = 0x0040_0000;
    metadata.file_attributes() & (FILE_ATTRIBUTE_OFFLINE | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS)
        != 0
}

#[cfg(not(windows))]
fn metadata_is_not_fully_present(_metadata: &fs::Metadata) -> bool {
    false
}

#[cfg(windows)]
fn wide_move_path(path: &Path) -> io::Result<Vec<u16>> {
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Component, Prefix};

    let mut units: Vec<_> = path.as_os_str().encode_wide().collect();
    if units.contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Move path contains a NUL",
        ));
    }
    // Keep ordinary short path semantics and existing verbatim/device paths.
    // Normalize long DOS paths before adding a prefix: verbatim syntax would
    // otherwise change how slashes and dot components are interpreted.
    let device_path = matches!(path.components().next(), Some(Component::Prefix(prefix))
        if prefix.kind().is_verbatim() || matches!(prefix.kind(), Prefix::DeviceNS(_)));
    if units.len() >= 248 && !device_path {
        let absolute = std::path::absolute(path)?;
        let normalized: Vec<_> = absolute.as_os_str().encode_wide().collect();
        match absolute.components().next() {
            Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::Disk(_)) => {
                units = r"\\?\".encode_utf16().chain(normalized).collect();
            }
            Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::UNC(_, _)) => {
                units = r"\\?\UNC\"
                    .encode_utf16()
                    .chain(normalized.into_iter().skip(2))
                    .collect();
            }
            _ => units = normalized,
        }
    }
    units.push(0);
    Ok(units)
}

#[cfg(windows)]
fn rename_no_replace(source: &Path, destination: &Path) -> io::Result<()> {
    use windows::{
        core::PCWSTR,
        Win32::Storage::FileSystem::{MoveFileExW, MOVE_FILE_FLAGS},
    };

    let source = wide_move_path(source)?;
    let destination = wide_move_path(destination)?;
    // SAFETY: Both paths are NUL-terminated and valid through the call. Zero
    // flags disallow both replacement and the API's implicit copy/delete.
    unsafe {
        MoveFileExW(
            PCWSTR(source.as_ptr()),
            PCWSTR(destination.as_ptr()),
            MOVE_FILE_FLAGS(0),
        )
    }
    .map_err(|error| {
        let code = error.code().0 as u32;
        // Only Win32 facility errors may trigger the cross-volume path.
        if code >> 16 == 0x8007 {
            io::Error::from_raw_os_error((code & 0xffff) as i32)
        } else {
            io::Error::other(error)
        }
    })
}

#[cfg(not(windows))]
fn rename_no_replace(_source: &Path, _destination: &Path) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "Non-replacing Stack move requires Windows",
    ))
}

fn is_cross_volume(error: &io::Error) -> bool {
    #[cfg(windows)]
    {
        error.raw_os_error() == Some(windows::Win32::Foundation::ERROR_NOT_SAME_DEVICE.0 as i32)
    }
    #[cfg(not(windows))]
    {
        let _ = error;
        false
    }
}

pub(crate) fn move_path_with_fallback_journal_progress(
    source: &Path,
    destination: &Path,
    journal_dir: Option<&Path>,
    progress: &mut impl FnMut(&Path, u64),
    fallback: &mut impl FnMut() -> Result<(), String>,
    deleting: &mut impl FnMut(),
    moved: &mut impl FnMut(MoveMethod),
) -> Result<(), String> {
    // Routing comes first: a cloud placeholder is never renamed out of its sync root (it would be
    // stranded as a dangling stub) and a sync root folder is never moved. Failing here leaves the
    // source untouched and writes no journal.
    let destination_parent = destination
        .parent()
        .ok_or_else(|| "Failed to move stack item: destination has no parent folder".to_string())?;
    let method = plan_move_method(source, destination_parent, reparse_kind_of_path)?;
    let operation_id = new_recovery_operation_id();
    let Some(journal_dir) = journal_dir else {
        // `rename_error` is the cross-volume failure that selected the copy fallback; it stays
        // `None` for a planned copy out of a sync root.
        let rename_error = match method {
            MoveMethod::Rename => match rename_no_replace(source, destination) {
                Ok(()) => {
                    moved(MoveMethod::Rename);
                    return Ok(());
                }
                Err(rename_error) if is_cross_volume(&rename_error) => Some(rename_error),
                Err(error) => return Err(format!("Failed to move stack item: {error}")),
            },
            MoveMethod::CopyDelete => None,
        };
        fallback()?;
        let before = stamp_source_for_move(source)?;
        copy_path_inner_progress(source, destination, &mut HashSet::new(), progress, true)
            .map_err(|copy_error| move_copy_failure(&rename_error, &copy_error))?;
        if method == MoveMethod::CopyDelete {
            ensure_copy_fully_present(destination)?;
        }
        verify_move_copy(source, destination, &before)?;
        deleting();
        remove_after_move_copy(source)
            .map_err(|error| format!("Failed to move stack item after fallback copy: {error}"))?;
        moved(MoveMethod::CopyDelete);
        return Ok(());
    };
    let mut journal = journal_entry_for(
        source,
        destination,
        &operation_id,
        RecoveryJournalOperationKind::Cut,
        Some(journal_dir),
    )?;
    journal.transition_to(RecoveryJournalState::CopyStarted, now_ms());
    write_journal(Some(journal_dir), &operation_id, &journal)?;
    let rename_error = match method {
        MoveMethod::Rename => match rename_no_replace(source, destination) {
            Ok(()) => {
                moved(MoveMethod::Rename);
                journal.transition_to(RecoveryJournalState::Completed, now_ms());
                write_journal(Some(journal_dir), &operation_id, &journal)?;
                return Ok(());
            }
            Err(rename_error) if is_cross_volume(&rename_error) => Some(rename_error),
            Err(error) => {
                let message = format!("Failed to move stack item: {error}");
                journal.mark_failed(message.clone(), now_ms());
                write_journal(Some(journal_dir), &operation_id, &journal).ok();
                return Err(message);
            }
        },
        MoveMethod::CopyDelete => None,
    };
    fallback()?;
    let copy_res = stamp_source_for_move(source).and_then(|before| {
        copy_path_with_manifest_progress(source, destination, &mut journal, progress, true)
            .map_err(|message| move_copy_failure(&rename_error, &message))
            .and_then(|()| {
                if method == MoveMethod::CopyDelete {
                    ensure_copy_fully_present(destination)
                } else {
                    Ok(())
                }
            })
            .and_then(|()| verify_move_copy(source, destination, &before))
    });
    if let Err(message) = copy_res {
        journal.mark_failed(message.clone(), now_ms());
        write_journal(Some(journal_dir), &operation_id, &journal).ok();
        return Err(message);
    }
    journal.transition_to(RecoveryJournalState::DeleteStarted, now_ms());
    write_journal(Some(journal_dir), &operation_id, &journal)?;
    deleting();
    match remove_after_move_copy(source) {
        Ok(()) => {
            moved(MoveMethod::CopyDelete);
            journal.transition_to(RecoveryJournalState::SourceRemoved, now_ms());
            write_journal(Some(journal_dir), &operation_id, &journal)?;
            journal.transition_to(RecoveryJournalState::Completed, now_ms());
            write_journal(Some(journal_dir), &operation_id, &journal)?;
            Ok(())
        }
        Err(delete_error) => {
            let message = format!("Failed to move stack item after fallback copy: {delete_error}");
            journal.mark_failed(message.clone(), now_ms());
            write_journal(Some(journal_dir), &operation_id, &journal).ok();
            Err(message)
        }
    }
}

fn write_journal(
    journal_dir: Option<&Path>,
    operation_id: &str,
    journal: &RecoveryJournalEntry,
) -> Result<(), String> {
    let dir = journal_dir.ok_or_else(|| "Recovery journal unavailable".to_string())?;
    write_recovery_journal_atomic(&recovery_journal_path(dir, operation_id), journal)
}

fn journal_entry_for(
    source: &Path,
    destination: &Path,
    operation_id: &str,
    kind: RecoveryJournalOperationKind,
    journal_dir: Option<&Path>,
) -> Result<RecoveryJournalEntry, String> {
    journal_dir.ok_or_else(|| "Recovery journal unavailable".to_string())?;
    let mut entry = RecoveryJournalEntry::new(
        operation_id.to_string(),
        destination.to_string_lossy().into_owned(),
        vec![source.to_string_lossy().into_owned()],
        now_ms(),
    );
    entry.mode = match kind {
        RecoveryJournalOperationKind::Copy => "copy".into(),
        RecoveryJournalOperationKind::Cut => "cut".into(),
    };
    entry.source = source.to_string_lossy().into_owned();
    entry.destination = destination.to_string_lossy().into_owned();
    entry.source_path = entry.source.clone();
    entry.destination_path = entry.destination.clone();
    Ok(entry)
}

fn copy_path_with_manifest_progress(
    source: &Path,
    destination: &Path,
    journal: &mut RecoveryJournalEntry,
    progress: &mut impl FnMut(&Path, u64),
    exclusive: bool,
) -> Result<(), String> {
    let manifest = build_manifest(source)?;
    journal.source_manifest = Some(manifest.clone());
    copy_path_inner_progress(
        source,
        destination,
        &mut HashSet::new(),
        progress,
        exclusive,
    )?;
    journal.copied_manifest = Some(build_manifest(destination)?);
    if journal.source_manifest != journal.copied_manifest {
        return Err("Failed to copy stack item: manifest mismatch".to_string());
    }
    if source.is_file() {
        let expected = fs::metadata(source)
            .map_err(|error| format!("Failed to inspect source after copy: {error}"))?
            .len();
        let copied = fs::metadata(destination)
            .map_err(|error| format!("Failed to inspect destination after copy: {error}"))?
            .len();
        if expected != copied {
            return Err("Failed to copy stack item: byte count mismatch".to_string());
        }
    }
    Ok(())
}

fn build_manifest(path: &Path) -> Result<RecoveryJournalManifest, String> {
    let metadata = fs::symlink_metadata(path)
        .map_err(|error| format!("Failed to inspect stack item for manifest: {error}"))?;
    if metadata.is_dir() {
        let mut file_count = 0;
        let mut dir_count = 0;
        let mut total_bytes = 0;
        for entry in fs::read_dir(path)
            .map_err(|error| format!("Failed to read stack folder for manifest: {error}"))?
        {
            let entry =
                entry.map_err(|error| format!("Failed to inspect stack folder entry: {error}"))?;
            let child = entry.path();
            let child_meta = fs::symlink_metadata(&child)
                .map_err(|error| format!("Failed to inspect stack folder child: {error}"))?;
            if child_meta.is_dir() {
                dir_count += 1;
            } else {
                file_count += 1;
                total_bytes += child_meta.len();
            }
        }
        Ok(RecoveryJournalManifest {
            file_count,
            dir_count,
            total_bytes,
            skipped_unsupported_count: 0,
        })
    } else {
        Ok(RecoveryJournalManifest {
            file_count: 1,
            dir_count: 0,
            total_bytes: metadata.len(),
            skipped_unsupported_count: 0,
        })
    }
}

pub(super) fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}

#[cfg(test)]
pub(crate) fn move_path_with_rename<F>(
    source: &Path,
    destination: &Path,
    rename: F,
) -> Result<(), String>
where
    F: FnOnce(&Path, &Path) -> io::Result<()>,
{
    match rename(source, destination) {
        Ok(()) => Ok(()),
        Err(rename_error) => {
            let before = stamp_source_for_move(source)?;
            copy_path(source, destination).map_err(|copy_error| {
                format!(
                    "Failed to move stack item: {rename_error}; fallback copy failed: {copy_error}"
                )
            })?;
            verify_move_copy(source, destination, &before)?;
            remove_after_move_copy(source).map_err(|delete_error| {
                format!("Failed to move stack item after fallback copy: {delete_error}")
            })
        }
    }
}

/// Deletes the source of a verified copy-then-delete move without following links: a source that
/// was swapped for a link is refused instead of having its target removed.
fn remove_after_move_copy(source: &Path) -> io::Result<()> {
    let file_type = fs::symlink_metadata(source)?.file_type();
    if file_type.is_symlink() {
        Err(io::Error::other(
            "source became a link after it was copied; it was not deleted",
        ))
    } else if file_type.is_dir() {
        fs::remove_dir_all(source)
    } else {
        fs::remove_file(source)
    }
}

/// What the move-copy verification remembers about one source entry.
#[derive(Debug, Clone, PartialEq, Eq)]
struct EntryStamp {
    is_dir: bool,
    /// A name-surrogate link: never copied, so it can only appear if the tree changed.
    is_link: bool,
    /// Size and modified time of a file (always zero/`None` for a folder, whose own timestamps
    /// legitimately change).
    len: u64,
    modified: Option<std::time::SystemTime>,
}

type TreeStamp = std::collections::BTreeMap<PathBuf, EntryStamp>;

/// Walks `root` (never following links) recording type, and for files size and modified time,
/// keyed by path relative to `root`. A link anywhere is an error: it is neither copied nor deleted.
fn stamp_tree(root: &Path) -> Result<TreeStamp, String> {
    fn walk(root: &Path, path: &Path, stamps: &mut TreeStamp) -> Result<(), String> {
        let metadata = fs::symlink_metadata(path)
            .map_err(|error| format!("Failed to verify stack item copy: {error}"))?;
        let relative = path.strip_prefix(root).unwrap_or(path).to_path_buf();
        if metadata.file_type().is_symlink() {
            stamps.insert(
                relative,
                EntryStamp {
                    is_dir: false,
                    is_link: true,
                    len: 0,
                    modified: None,
                },
            );
        } else if metadata.is_dir() {
            stamps.insert(
                relative,
                EntryStamp {
                    is_dir: true,
                    is_link: false,
                    len: 0,
                    modified: None,
                },
            );
            for entry in fs::read_dir(path)
                .map_err(|error| format!("Failed to verify stack folder copy: {error}"))?
            {
                let entry = entry
                    .map_err(|error| format!("Failed to verify stack folder entry: {error}"))?;
                walk(root, &entry.path(), stamps)?;
            }
        } else {
            stamps.insert(
                relative,
                EntryStamp {
                    is_dir: false,
                    is_link: false,
                    len: metadata.len(),
                    modified: metadata.modified().ok(),
                },
            );
        }
        Ok(())
    }
    let mut stamps = TreeStamp::new();
    walk(root, root, &mut stamps)?;
    Ok(stamps)
}

/// Taken immediately before a move's copy starts; handed to `verify_move_copy` afterwards.
fn stamp_source_for_move(source: &Path) -> Result<TreeStamp, String> {
    stamp_tree(source)
}

/// Last gate before a copy-then-delete move removes its source. Requires that the source is
/// byte-for-byte what was stamped before the copy (no entry added, removed, retyped, resized or
/// re-timed, so nothing was modified during or after its copy) and that the destination holds every
/// entry with the same type and file size. Any difference is an error and the source is kept.
/// The check cannot close the final window between this walk and the delete; it keeps that
/// window to one directory walk.
fn verify_move_copy(source: &Path, destination: &Path, before: &TreeStamp) -> Result<(), String> {
    let after = stamp_tree(source)?;
    if &after != before || after.values().any(|stamp| stamp.is_link) {
        return Err(
            "Failed to verify stack item copy: the source changed while it was being copied; it was kept"
                .to_string(),
        );
    }
    let copied = stamp_tree(destination)?;
    if copied.len() != before.len() {
        return Err(
            "Failed to verify stack item copy: the copy does not match the source; the source was kept"
                .to_string(),
        );
    }
    for (relative, stamp) in before {
        match copied.get(relative) {
            Some(found) if found.is_dir == stamp.is_dir && found.len == stamp.len => {}
            _ => {
                return Err(format!(
                    "Failed to verify stack item copy: {} is missing or differs in the copy; the source was kept",
                    relative.display()
                ))
            }
        }
    }
    Ok(())
}

#[cfg(test)]
pub(crate) fn copy_dir(source: &Path, destination: &Path) -> Result<(), String> {
    let mut visited = HashSet::new();
    copy_dir_inner(source, destination, &mut visited)
}

#[cfg(test)]
fn copy_path_inner(
    source: &Path,
    destination: &Path,
    visited: &mut HashSet<PathBuf>,
) -> Result<(), String> {
    copy_path_inner_progress(source, destination, visited, &mut |_, _| {}, false)
}

fn copy_path_progress(
    source: &Path,
    destination: &Path,
    progress: &mut impl FnMut(&Path, u64),
) -> Result<(), String> {
    let mut visited = HashSet::new();
    copy_path_inner_progress(source, destination, &mut visited, progress, false)
}

fn copy_path_inner_progress(
    source: &Path,
    destination: &Path,
    visited: &mut HashSet<PathBuf>,
    progress: &mut impl FnMut(&Path, u64),
    exclusive: bool,
) -> Result<(), String> {
    ensure_paste_destination_allowed(source, destination)?;
    let metadata = fs::symlink_metadata(source)
        .map_err(|error| format!("Failed to inspect stack item before copy: {error}"))?;
    // `is_symlink` is true exactly for name-surrogate reparse points (junctions, symlinks).
    // Cloud placeholders and other data reparse points are copied by content.
    if metadata.file_type().is_symlink() {
        return Err(
            "Copying symbolic links or reparse points is not supported by Stack Browser yet"
                .to_string(),
        );
    }
    if metadata.is_dir() {
        copy_dir_inner_progress(source, destination, visited, progress, exclusive)
    } else {
        let expected = metadata.len();
        let copied = if exclusive {
            copy_new_file(source, destination)
        } else {
            fs::copy(source, destination)
        }
        .map_err(|error| format!("Failed to copy stack item: {error}"))?;
        if copied != expected {
            return Err("Failed to copy stack item: byte count mismatch".to_string());
        }
        progress(source, copied);
        Ok(())
    }
}

#[cfg(windows)]
fn copy_new_file(source: &Path, destination: &Path) -> io::Result<u64> {
    use windows::{core::PCWSTR, Win32::Storage::FileSystem::CopyFileW};
    let from = wide_move_path(source)?;
    let to = wide_move_path(destination)?;
    // SAFETY: Both paths are NUL-terminated. bFailIfExists makes publication
    // exclusive while retaining CopyFile's Windows metadata and stream handling.
    unsafe { CopyFileW(PCWSTR(from.as_ptr()), PCWSTR(to.as_ptr()), true) }
        .map_err(io::Error::other)?;
    Ok(fs::metadata(destination)?.len())
}

#[cfg(not(windows))]
fn copy_new_file(source: &Path, destination: &Path) -> io::Result<u64> {
    let mut source = fs::File::open(source)?;
    let mut target = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(destination)?;
    let bytes = io::copy(&mut source, &mut target)?;
    target.set_permissions(source.metadata()?.permissions())?;
    Ok(bytes)
}

#[cfg(test)]
fn copy_dir_inner(
    source: &Path,
    destination: &Path,
    visited: &mut HashSet<PathBuf>,
) -> Result<(), String> {
    copy_dir_inner_progress(source, destination, visited, &mut |_, _| {}, false)
}

fn copy_dir_inner_progress(
    source: &Path,
    destination: &Path,
    visited: &mut HashSet<PathBuf>,
    progress: &mut impl FnMut(&Path, u64),
    exclusive: bool,
) -> Result<(), String> {
    ensure_paste_destination_allowed(source, destination)?;
    let canonical_source = fs::canonicalize(source)
        .map_err(|error| format!("Failed to resolve source folder before copy: {error}"))?;
    if !visited.insert(canonical_source) {
        return Err("Cannot copy a folder cycle from Stack Browser".to_string());
    }
    (if exclusive {
        fs::create_dir(destination)
    } else {
        fs::create_dir_all(destination)
    })
    .map_err(|error| format!("Failed to create pasted folder: {error}"))?;
    for entry in fs::read_dir(source).map_err(|error| format!("Failed to copy folder: {error}"))? {
        let entry = entry.map_err(|error| format!("Failed to copy folder entry: {error}"))?;
        copy_path_inner_progress(
            &entry.path(),
            &destination.join(entry.file_name()),
            visited,
            progress,
            exclusive,
        )?;
    }
    Ok(())
}

// Pre-scan uses the same reparse, symlink and canonical-directory cycle checks as the copy walk.
pub(crate) fn scan_copy_totals(source: &Path) -> Result<(u64, u64), String> {
    fn walk(source: &Path, visited: &mut HashSet<PathBuf>) -> Result<(u64, u64), String> {
        let metadata = fs::symlink_metadata(source)
            .map_err(|error| format!("Failed to inspect stack item before copy: {error}"))?;
        if metadata.file_type().is_symlink() {
            return Err(
                "Copying symbolic links or reparse points is not supported by Stack Browser yet"
                    .to_string(),
            );
        }
        if !metadata.is_dir() {
            return Ok((1, metadata.len()));
        }
        let canonical = fs::canonicalize(source)
            .map_err(|error| format!("Failed to resolve source folder before copy: {error}"))?;
        if !visited.insert(canonical) {
            return Err("Cannot copy a folder cycle from Stack Browser".to_string());
        }
        let mut totals = (0u64, 0u64);
        for entry in
            fs::read_dir(source).map_err(|error| format!("Failed to copy folder: {error}"))?
        {
            let entry = entry.map_err(|error| format!("Failed to copy folder entry: {error}"))?;
            let (files, bytes) = walk(&entry.path(), visited)?;
            totals.0 = totals.0.saturating_add(files);
            totals.1 = totals.1.saturating_add(bytes);
        }
        Ok(totals)
    }
    walk(source, &mut HashSet::new())
}

pub(crate) fn ensure_paste_destination_allowed(
    source: &Path,
    destination: &Path,
) -> Result<(), String> {
    if is_real_directory(source) && path_starts_with(destination, source) {
        return Err("Cannot paste a folder into itself or one of its subfolders".to_string());
    }
    Ok(())
}

fn is_real_directory(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .map(|metadata| metadata.is_dir() && !metadata.file_type().is_symlink())
        .unwrap_or(false)
}

fn path_starts_with(path: &Path, parent: &Path) -> bool {
    if path.starts_with(parent) {
        return true;
    }

    let parent = match fs::canonicalize(parent) {
        Ok(parent) => parent,
        Err(_) => return false,
    };
    let path = if path.exists() {
        fs::canonicalize(path).ok()
    } else {
        path.parent()
            .and_then(|parent| fs::canonicalize(parent).ok())
            .and_then(|parent| path.file_name().map(|name| parent.join(name)))
    };
    path.is_some_and(|path| path.starts_with(parent))
}

/// Test-only permanent delete used by the behavioural delete tests. No production path deletes a
/// user item permanently: the only user-facing delete stages recoverable items instead.
#[cfg(test)]
fn delete_path(path: &Path) -> Result<(), String> {
    permanent_delete_path(path)
}

#[cfg(test)]
fn permanent_delete_path(path: &Path) -> Result<(), String> {
    if path.is_dir() {
        fs::remove_dir_all(path).map_err(|error| format!("Failed to delete folder: {error}"))
    } else {
        fs::remove_file(path).map_err(|error| format!("Failed to delete file: {error}"))
    }
}

#[cfg(test)]
#[path = "file_ops_tier0_tests.rs"]
mod tier0_tests;
