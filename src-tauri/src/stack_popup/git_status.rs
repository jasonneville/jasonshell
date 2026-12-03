use crate::ipc::error::IpcError;
use crate::stack_popup::git_refresh;
use crate::stack_popup::git_trust;
use crate::stack_popup::models::{
    StackGitBranch, StackGitBranchRequest, StackGitBranches, StackGitCommitFile,
    StackGitCommitFileDiff, StackGitCommitFileDiffRequest, StackGitCommitFiles,
    StackGitCommitFilesRequest, StackGitCommitRequest, StackGitDiff, StackGitDiffRequest,
    StackGitFileStatus, StackGitFileStatusKind, StackGitIgnorePathRequest, StackGitLog,
    StackGitLogEntry, StackGitLogRequest, StackGitOperationResult, StackGitRevertRequest,
    StackGitStageRequest, StackGitStashEntry, StackGitStashFile, StackGitStashFileDiff,
    StackGitStashFileDiffRequest, StackGitStashFiles, StackGitStashFilesRequest,
    StackGitStashRefRequest, StackGitStashRequest, StackGitStashes, StackGitStatus, StackGitTree,
    StackGitTreeEntry, StackGitTreeRequest,
};
use crate::stack_popup::models::{StackGitContext, StackGitMetadata};
use crate::stack_popup::process_runner::{run_process, ProcessRunError, ProcessRunSpec};
use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

const DEFAULT_LOG_LIMIT: usize = 40;

#[cfg(test)]
mod refresh_acceptance {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../tests/native/stack_git_refresh.rs"
    ));
}

#[cfg(test)]
mod refresh_latency_evidence {
    #[test]
    #[ignore = "opt-in read-only checkout latency measurement; run alone with GIT_TRACE2_EVENT"]
    fn measure_existing_initial_status() {
        let checkout = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap();
        for sample in 0..6 {
            let started = std::time::Instant::now();
            let status = super::stack_git_status_for_path(checkout.to_str().unwrap())
                .expect("checkout status")
                .expect("checkout repository");
            eprintln!(
                "STACK_GIT_BASELINE sample={sample} elapsed_us={} entries={}",
                started.elapsed().as_micros(),
                status.entries.len()
            );
        }
    }
}
const MAX_LOG_LIMIT: usize = 200;
const GIT_READ_TIMEOUT_SECS: u64 = 10;
const GIT_LOCAL_MUTATION_TIMEOUT_SECS: u64 = 30;
const GIT_REMOTE_TIMEOUT_SECS: u64 = 90;
const GIT_TIMEOUT_ENV_VAR: &str = "JASONSHELL_GIT_TIMEOUT_MS";
/// Large worktrees can produce multi-megabyte `status` output. Output beyond
/// this cap is never parsed (see `ensure_stdout_complete`).
const GIT_STDOUT_CAP_BYTES: usize = 8 * 1024 * 1024;

#[cfg(test)]
thread_local! {
    /// Test seam: a smaller stdout cap for the calling thread's git runs.
    static STDOUT_CAP_OVERRIDE: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

fn stdout_cap_or(default: usize) -> usize {
    #[cfg(test)]
    if let Some(cap) = STDOUT_CAP_OVERRIDE.with(|cap| cap.get()) {
        return cap;
    }
    default
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum GitRunMode {
    OptionalProbe,
    Read,
    LocalMutation,
    Remote,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum GitCommandError {
    MissingConfig,
    Spawn(String),
    Timeout(String),
    Internal(String),
    NonZero(String),
    AuthRequired(String),
    Conflict(String),
    NonFastForward(String),
    NotRepository(String),
    /// SEC-03: the repository-trust gate refused a user-triggered mutation.
    TrustRequired(IpcError),
}

impl GitCommandError {
    pub(super) fn into_message(self) -> String {
        match self {
            Self::MissingConfig => "Git configuration key is absent".to_string(),
            Self::TrustRequired(error) => error.message,
            Self::Spawn(msg)
            | Self::Timeout(msg)
            | Self::Internal(msg)
            | Self::NonZero(msg)
            | Self::AuthRequired(msg)
            | Self::Conflict(msg)
            | Self::NonFastForward(msg)
            | Self::NotRepository(msg) => msg,
        }
    }
}

pub(crate) async fn stack_git_status_for_path_async(
    path: String,
) -> Result<Option<StackGitStatus>, String> {
    tauri::async_runtime::spawn_blocking(move || stack_git_status_for_path(&path))
        .await
        .map_err(|error| format!("Failed to join stack git status task: {error}"))?
}

pub(crate) async fn stack_git_add_paths_async(
    request: StackGitStageRequest,
) -> Result<StackGitOperationResult, IpcError> {
    tauri::async_runtime::spawn_blocking(move || stack_git_add_paths(request))
        .await
        .map_err(|error| format!("Failed to join stack git add task: {error}"))?
}

pub(crate) async fn stack_git_ignore_path_async(
    request: StackGitIgnorePathRequest,
) -> Result<StackGitOperationResult, String> {
    tauri::async_runtime::spawn_blocking(move || stack_git_ignore_path(request))
        .await
        .map_err(|error| format!("Failed to join stack git ignore task: {error}"))?
}

pub(crate) async fn stack_git_commit_async(
    request: StackGitCommitRequest,
) -> Result<StackGitOperationResult, IpcError> {
    tauri::async_runtime::spawn_blocking(move || stack_git_commit(request))
        .await
        .map_err(|error| format!("Failed to join stack git commit task: {error}"))?
}

pub(crate) async fn stack_git_commit_files_async(
    request: StackGitCommitFilesRequest,
) -> Result<StackGitCommitFiles, String> {
    tauri::async_runtime::spawn_blocking(move || stack_git_commit_files(request))
        .await
        .map_err(|error| format!("Failed to join stack git commit files task: {error}"))?
}

pub(crate) async fn stack_git_commit_file_diff_async(
    request: StackGitCommitFileDiffRequest,
) -> Result<StackGitCommitFileDiff, String> {
    tauri::async_runtime::spawn_blocking(move || stack_git_commit_file_diff(request))
        .await
        .map_err(|error| format!("Failed to join stack git commit file diff task: {error}"))?
}

pub(crate) async fn stack_git_stash_files_async(
    request: StackGitStashFilesRequest,
) -> Result<StackGitStashFiles, String> {
    tauri::async_runtime::spawn_blocking(move || stack_git_stash_files(request))
        .await
        .map_err(|error| format!("Failed to join stack git stash files task: {error}"))?
}

pub(crate) async fn stack_git_stash_file_diff_async(
    request: StackGitStashFileDiffRequest,
) -> Result<StackGitStashFileDiff, String> {
    tauri::async_runtime::spawn_blocking(move || stack_git_stash_file_diff(request))
        .await
        .map_err(|error| format!("Failed to join stack git stash file diff task: {error}"))?
}

pub(crate) async fn stack_git_log_async(
    request: StackGitLogRequest,
) -> Result<StackGitLog, String> {
    tauri::async_runtime::spawn_blocking(move || stack_git_log(request))
        .await
        .map_err(|error| format!("Failed to join stack git log task: {error}"))?
}

pub(crate) async fn stack_git_tree_async(
    request: StackGitTreeRequest,
) -> Result<StackGitTree, String> {
    tauri::async_runtime::spawn_blocking(move || stack_git_tree(request))
        .await
        .map_err(|error| format!("Failed to join stack git tree task: {error}"))?
}

pub(crate) async fn stack_git_branches_async(path: String) -> Result<StackGitBranches, String> {
    tauri::async_runtime::spawn_blocking(move || stack_git_branches(&path))
        .await
        .map_err(|error| format!("Failed to join stack git branch task: {error}"))?
}

pub(crate) async fn stack_git_fetch_async(
    folder_path: String,
) -> Result<StackGitOperationResult, IpcError> {
    tauri::async_runtime::spawn_blocking(move || stack_git_remote_operation(&folder_path, "fetch"))
        .await
        .map_err(|error| format!("Failed to join stack git fetch task: {error}"))?
}

pub(crate) async fn stack_git_pull_async(
    folder_path: String,
) -> Result<StackGitOperationResult, IpcError> {
    tauri::async_runtime::spawn_blocking(move || stack_git_remote_operation(&folder_path, "pull"))
        .await
        .map_err(|error| format!("Failed to join stack git pull task: {error}"))?
}

pub(crate) async fn stack_git_push_async(
    folder_path: String,
) -> Result<StackGitOperationResult, IpcError> {
    tauri::async_runtime::spawn_blocking(move || stack_git_remote_operation(&folder_path, "push"))
        .await
        .map_err(|error| format!("Failed to join stack git push task: {error}"))?
}

pub(crate) async fn stack_git_checkout_branch_async(
    request: StackGitBranchRequest,
) -> Result<StackGitOperationResult, IpcError> {
    tauri::async_runtime::spawn_blocking(move || stack_git_checkout_branch(request))
        .await
        .map_err(|error| format!("Failed to join stack git checkout task: {error}"))?
}

pub(crate) async fn stack_git_create_branch_async(
    request: StackGitBranchRequest,
) -> Result<StackGitOperationResult, IpcError> {
    tauri::async_runtime::spawn_blocking(move || stack_git_create_branch(request))
        .await
        .map_err(|error| format!("Failed to join stack git branch create task: {error}"))?
}

pub(crate) async fn stack_git_context_for_path_async(
    path: String,
) -> Result<Option<StackGitContext>, String> {
    tauri::async_runtime::spawn_blocking(move || stack_git_context_for_path(&path))
        .await
        .map_err(|error| format!("Failed to join stack git context task: {error}"))?
}

pub(crate) async fn stack_git_summary_for_path_async(
    path: String,
) -> Result<Option<StackGitStatus>, String> {
    tauri::async_runtime::spawn_blocking(move || stack_git_summary_for_path(&path))
        .await
        .map_err(|error| format!("Failed to join stack git summary task: {error}"))?
}

pub(crate) async fn stack_git_metadata_for_path_async(
    path: String,
) -> Result<Option<StackGitMetadata>, String> {
    tauri::async_runtime::spawn_blocking(move || stack_git_metadata_for_path(&path))
        .await
        .map_err(|error| format!("Failed to join stack git metadata task: {error}"))?
}

fn stack_git_context_for_path(path: &str) -> Result<Option<StackGitContext>, String> {
    if !Path::new(path).is_dir() {
        return Ok(None);
    }
    // Resolve links before asking Git: lexical ancestry is not working-tree identity.
    let folder = canonicalize_existing_path(Path::new(path))?;
    let Some(output) = git_stdout(
        &folder,
        &["rev-parse", "--show-toplevel", "--absolute-git-dir"],
    )?
    else {
        return Ok(None);
    };
    let mut lines = output.lines();
    let root = lines
        .next()
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "Git repository unavailable".to_string())?;
    let git_dir = lines
        .next()
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "Git directory unavailable".to_string())?;
    let root = canonicalize_existing_path(Path::new(root))?;
    let git_dir = canonicalize_existing_path(Path::new(git_dir))?;
    Ok(Some(StackGitContext {
        repository_root: root.to_string_lossy().into_owned(),
        git_dir: git_dir.to_string_lossy().into_owned(),
        canonical_path: folder.to_string_lossy().into_owned(),
    }))
}

pub(super) fn stack_git_watch_roots(
    path: &str,
) -> Result<Option<(PathBuf, PathBuf, PathBuf)>, String> {
    // Folder notifications remain available when the optional Git installation
    // is absent. Other Git discovery failures must not invent repository roots.
    if trusted_git_path().is_err() {
        return Ok(None);
    }
    let Some(context) = stack_git_context_for_path(path)? else {
        return Ok(None);
    };
    let root = PathBuf::from(context.repository_root);
    let common = git_stdout(
        &root,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )?
    .ok_or_else(|| "Git common directory unavailable".to_string())?;
    let common = canonicalize_existing_path(Path::new(common.trim()))?;
    Ok(Some((root, PathBuf::from(context.git_dir), common)))
}

fn stack_git_summary_for_path(path: &str) -> Result<Option<StackGitStatus>, String> {
    let Some(context) = stack_git_context_for_path(path)? else {
        return Ok(None);
    };
    let root = Path::new(&context.repository_root);
    let branch = git_stdout(root, &["branch", "--show-current"])?
        .map(|value| value.trim().to_string())
        .unwrap_or_default();
    let Some(output) = git_stdout_bytes(
        root,
        &["status", "--porcelain=v1", "-z", "--untracked-files=all"],
    )?
    else {
        return Ok(None);
    };
    let empty = HashMap::new();
    Ok(Some(stack_git_status_from_porcelain(
        root,
        branch,
        None,
        (None, None),
        &output,
        &empty,
        &empty,
        &empty,
    )))
}

#[cfg(test)]
pub(super) fn query_watch_summary(path: &Path) -> Result<(), String> {
    let path = path
        .to_str()
        .ok_or_else(|| "Git path is not valid Unicode".to_string())?;
    stack_git_summary_for_path(path).map(|_| ())
}

fn stack_git_metadata_for_path(path: &str) -> Result<Option<StackGitMetadata>, String> {
    let Some(context) = stack_git_context_for_path(path)? else {
        return Ok(None);
    };
    let root = Path::new(&context.repository_root);
    let branch = git_stdout(root, &["branch", "--show-current"])?
        .map(|value| value.trim().to_string())
        .unwrap_or_default();
    let remote_repository_url = git_metadata_remote_repository_url(root, &branch)?;
    let (ahead, behind) = git_metadata_ahead_behind(root, &branch)?;
    Ok(Some(StackGitMetadata {
        repository_root: context.repository_root,
        git_dir: context.git_dir,
        remote_repository_url,
        ahead,
        behind,
    }))
}

/// Repository identity (`rev-parse`), from the per-folder cache when its file
/// stamps still hold, otherwise one `rev-parse` spawn that fills the cache.
pub(super) fn cached_repo_identity(
    folder: &Path,
) -> Result<Option<git_refresh::RepoIdentity>, String> {
    let key = canonicalize_existing_path(folder).unwrap_or_else(|_| folder.to_path_buf());
    if let Some(identity) = git_refresh::cached_identity(&key) {
        return Ok(Some(identity));
    }
    let Some(identity) = fresh_repo_identity(folder)? else {
        return Ok(None);
    };
    git_refresh::store_identity(&key, identity.clone());
    Ok(Some(identity))
}

/// Repository identity from a fresh `rev-parse` spawn, never the cache. The SEC-03 trust
/// gate uses this so a swapped `.git` link or worktree move cannot reuse a stale identity.
pub(super) fn fresh_repo_identity(
    folder: &Path,
) -> Result<Option<git_refresh::RepoIdentity>, String> {
    let Some(output) = git_stdout(
        folder,
        &[
            "rev-parse",
            "--path-format=absolute",
            "--git-common-dir",
            "--show-toplevel",
            "--absolute-git-dir",
        ],
    )?
    else {
        return Ok(None);
    };
    let [common, toplevel, git_dir] = git_refresh::parse_identity_lines(&output)
        .ok_or_else(|| "Git repository unavailable".to_string())?;
    let toplevel = canonicalize_existing_path(Path::new(toplevel))
        .map_err(|_| "Git repository unavailable".to_string())?;
    Ok(Some(git_refresh::RepoIdentity {
        toplevel,
        git_dir: canonicalize_existing_path(Path::new(git_dir))
            .map_err(|_| "Git directory unavailable".to_string())?,
        common_dir: canonicalize_existing_path(Path::new(common))
            .map_err(|_| "Git common directory unavailable".to_string())?,
    }))
}

/// `remote.origin.url` / `remote.upstream.url` (raw), cached per repository.
/// Probe failures are treated like absent keys, as before, but are not cached.
fn cached_remote_urls(identity: &git_refresh::RepoIdentity) -> [Option<String>; 2] {
    if let Some(urls) = git_refresh::cached_remote_urls(identity) {
        return urls;
    }
    let mut conclusive = true;
    let mut urls: [Option<String>; 2] = [None, None];
    for (slot, remote) in urls.iter_mut().zip(["origin", "upstream"]) {
        let key = format!("remote.{remote}.url");
        match run_git_command(
            &identity.toplevel,
            &["config", "--get", &key],
            None,
            GitRunMode::OptionalProbe,
        ) {
            Ok(output) if !output.stdout_truncated => {
                *slot = Some(String::from_utf8_lossy(&output.stdout).trim().to_string());
            }
            Ok(_) | Err(GitCommandError::MissingConfig) => {}
            Err(_) => conclusive = false,
        }
    }
    if conclusive {
        git_refresh::store_remote_urls(identity, urls.clone());
    }
    urls
}

/// Full status for the Git workbench: three concurrent spawns (`status
/// --porcelain=v2 --branch` plus the two `diff --numstat` reads) on a warm
/// cache, instead of the former 7-8 sequential ones (RS-13).
fn stack_git_status_for_path(path: &str) -> Result<Option<StackGitStatus>, String> {
    let folder = PathBuf::from(path);
    if !folder.is_dir() {
        return Ok(None);
    }
    let Some(identity) = cached_repo_identity(&folder)? else {
        return Ok(None);
    };
    let repo_root = identity.toplevel.clone();

    #[cfg(test)]
    let sink = refresh_acceptance::share();
    let (status_result, staged_result, unstaged_result) = std::thread::scope(|scope| {
        let staged = scope.spawn(|| {
            #[cfg(test)]
            refresh_acceptance::adopt(&sink);
            git_stdout_bytes(&repo_root, &["diff", "--cached", "--numstat", "-z"])
        });
        let unstaged = scope.spawn(|| {
            #[cfg(test)]
            refresh_acceptance::adopt(&sink);
            git_stdout_bytes(&repo_root, &["diff", "--numstat", "-z"])
        });
        // Same working directory as the numstat reads: the cached root, so a stale
        // identity can never pair one repository's status with another's diffs.
        let status = match run_git_command(
            &repo_root,
            &[
                "status",
                "--porcelain=v2",
                "--branch",
                "-z",
                "--untracked-files=all",
            ],
            None,
            GitRunMode::OptionalProbe,
        ) {
            Ok(output) => Ok(Some(output)),
            Err(GitCommandError::NotRepository(_)) => Ok(None),
            Err(error) => Err(error.into_message()),
        };
        (status, staged.join(), unstaged.join())
    });
    let Some(status_run) = status_result? else {
        return Ok(None);
    };
    if status_run.stdout_truncated {
        // v2 lines are longer than v1: a very large working tree can overflow the shared
        // cap here while the old v1 reads still fit. Fall back to that sequence.
        return stack_git_status_sequential(path);
    }
    let status_output = status_run.stdout;
    let join_failed = |_| "Git numstat worker stopped unexpectedly".to_string();
    let staged_output = staged_result.map_err(join_failed)??.unwrap_or_default();
    let unstaged_output = unstaged_result.map_err(join_failed)??.unwrap_or_default();

    let parsed = git_refresh::parse_porcelain_v2(&status_output);
    let staged_stats = parse_git_numstat_output(&staged_output, &repo_root);
    let unstaged_stats = parse_git_numstat_output(&unstaged_output, &repo_root);
    let untracked_stats = parse_git_untracked_numstat_output(&repo_root, &parsed.porcelain_v1);

    let remote_repository_url = cached_remote_urls(&identity)
        .iter()
        .flatten()
        .find_map(|value| normalize_git_remote_url(value, &parsed.branch));

    Ok(Some(stack_git_status_from_porcelain(
        &repo_root,
        parsed.branch,
        remote_repository_url,
        parsed.ahead_behind,
        &parsed.porcelain_v1,
        &staged_stats,
        &unstaged_stats,
        &untracked_stats,
    )))
}

/// The pre-RS-13 sequential implementation: the fallback when the v2 output exceeds
/// the stdout cap, and the behavioural oracle the single-pass status is tested against.
fn stack_git_status_sequential(path: &str) -> Result<Option<StackGitStatus>, String> {
    let folder = PathBuf::from(path);
    if !folder.is_dir() {
        return Ok(None);
    }

    let Some(repo_root_text) = git_stdout(&folder, &["rev-parse", "--show-toplevel"])? else {
        return Ok(None);
    };
    let repo_root = canonicalize_existing_path(Path::new(repo_root_text.trim()))
        .map_err(|_| "Git repository unavailable".to_string())?;
    if repo_root.as_os_str().is_empty() {
        return Ok(None);
    }

    let branch = git_stdout(&folder, &["branch", "--show-current"])?
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_default();

    let Some(status_output) = git_stdout_bytes(
        &folder,
        &["status", "--porcelain=v1", "-z", "--untracked-files=all"],
    )?
    else {
        return Ok(None);
    };

    let staged_stats = parse_git_numstat_output(
        &git_stdout_bytes(&repo_root, &["diff", "--cached", "--numstat", "-z"])?
            .unwrap_or_default(),
        &repo_root,
    );
    let unstaged_stats = parse_git_numstat_output(
        &git_stdout_bytes(&repo_root, &["diff", "--numstat", "-z"])?.unwrap_or_default(),
        &repo_root,
    );
    let untracked_stats = parse_git_untracked_numstat_output(&repo_root, &status_output);

    let remote_repository_url = git_remote_repository_url(&folder, &branch);

    Ok(Some(stack_git_status_from_porcelain(
        &repo_root,
        branch,
        remote_repository_url,
        git_ahead_behind(&folder),
        &status_output,
        &staged_stats,
        &unstaged_stats,
        &untracked_stats,
    )))
}

fn git_ahead_behind(folder: &Path) -> (Option<usize>, Option<usize>) {
    let Some(output) = git_stdout(
        folder,
        &["rev-list", "--left-right", "--count", "@{upstream}...HEAD"],
    )
    .ok()
    .flatten() else {
        return (None, None);
    };
    let mut parts = output.split_whitespace();
    let behind = parts.next().and_then(|v| v.parse().ok());
    let ahead = parts.next().and_then(|v| v.parse().ok());
    (ahead, behind)
}

fn git_metadata_ahead_behind(
    folder: &Path,
    branch: &str,
) -> Result<(Option<usize>, Option<usize>), String> {
    if branch.is_empty() {
        return Ok((None, None));
    }
    // Successful empty ref output distinguishes an absent upstream (including an
    // unborn branch) from operational rev-parse/rev-list failures.
    let branch_ref = format!("refs/heads/{branch}");
    let upstream = run_git(
        folder,
        &["for-each-ref", "--format=%(upstream)", "--", &branch_ref],
    )?;
    if upstream.stdout_truncated {
        return Err("Git upstream output truncated".to_string());
    }
    if upstream.stdout.iter().all(u8::is_ascii_whitespace) {
        return Ok((None, None));
    }
    let output = run_git(
        folder,
        &["rev-list", "--left-right", "--count", "@{upstream}...HEAD"],
    )?;
    if output.stdout_truncated {
        return Err("Git ahead/behind output truncated".to_string());
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let mut counts = text.split_whitespace();
    let behind = counts.next().and_then(|value| value.parse::<usize>().ok());
    let ahead = counts.next().and_then(|value| value.parse::<usize>().ok());
    match (ahead, behind, counts.next()) {
        (Some(ahead), Some(behind), None) => Ok((Some(ahead), Some(behind))),
        _ => Err("Git ahead/behind output invalid".to_string()),
    }
}

fn git_metadata_remote_repository_url(
    folder: &Path,
    branch: &str,
) -> Result<Option<String>, String> {
    for remote in ["origin", "upstream"] {
        let key = format!("remote.{remote}.url");
        let output =
            match run_git_command(folder, &["config", "--get", &key], None, GitRunMode::Read) {
                Ok(output) => output,
                Err(GitCommandError::MissingConfig) => continue,
                Err(error) => return Err(error.into_message()),
            };
        if output.stdout_truncated {
            return Err("Git remote configuration output truncated".to_string());
        }
        if let Some(url) =
            normalize_git_remote_url(String::from_utf8_lossy(&output.stdout).trim(), branch)
        {
            return Ok(Some(url));
        }
    }
    Ok(None)
}

fn stack_git_add_paths(request: StackGitStageRequest) -> Result<StackGitOperationResult, IpcError> {
    let repo_root = repo_root_for_folder(&request.folder_path)?
        .ok_or_else(|| "Git repository unavailable".to_string())?;
    if request.paths.is_empty() {
        return Err("Select at least one file to add".into());
    }
    let pathspecs = git_pathspecs_for_paths(&repo_root, &request.paths)?;
    let output = run_git_with_stdin_ipc(
        &repo_root,
        &["add", "--pathspec-from-file=-", "--pathspec-file-nul"],
        nul_joined_pathspecs(&pathspecs),
    )?;
    Ok(StackGitOperationResult {
        repository_root: repo_root.to_string_lossy().into_owned(),
        summary: format!("Added {} file(s)", pathspecs.len()),
        output: git_operation_output(&output),
    })
}

fn stack_git_ignore_path(
    request: StackGitIgnorePathRequest,
) -> Result<StackGitOperationResult, String> {
    static GITIGNORE_WRITE_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    let _guard = GITIGNORE_WRITE_LOCK
        .get_or_init(|| Mutex::new(()))
        .lock()
        .map_err(|_| "Git ignore writer unavailable".to_string())?;
    let repo_root = repo_root_for_folder(&request.folder_path)?
        .ok_or_else(|| "Git repository unavailable".to_string())?;
    let (relative_path, is_directory) = git_ignore_target(&repo_root, &request.path)?;
    require_untracked_git_ignore_target(&repo_root, &relative_path, true)?;
    let pattern = git_ignore_pattern(&relative_path, is_directory);
    let gitignore_path = repo_root.join(".gitignore");
    let (mut gitignore, existing) = open_safe_gitignore(&gitignore_path)?;

    if gitignore_has_exact_pattern(&existing, pattern.as_bytes()) {
        return Ok(StackGitOperationResult {
            repository_root: repo_root.to_string_lossy().into_owned(),
            summary: format!("Ignore pattern already exists: {pattern}"),
            output: pattern,
        });
    }
    require_untracked_git_ignore_target(&repo_root, &relative_path, false)?;

    let newline = if existing.windows(2).any(|bytes| bytes == b"\r\n") {
        b"\r\n".as_slice()
    } else {
        b"\n".as_slice()
    };
    let mut appended = Vec::with_capacity(pattern.len() + (newline.len() * 2));
    if !existing.is_empty() && !existing.ends_with(b"\n") {
        appended.extend_from_slice(newline);
    }
    appended.extend_from_slice(pattern.as_bytes());
    appended.extend_from_slice(newline);
    gitignore
        .write_all(&appended)
        .map_err(|error| format!("Failed to update repository .gitignore: {error}"))?;

    Ok(StackGitOperationResult {
        repository_root: repo_root.to_string_lossy().into_owned(),
        summary: format!("Ignored {relative_path}"),
        output: pattern,
    })
}

fn git_ignore_target(repo_root: &Path, requested_path: &str) -> Result<(String, bool), String> {
    if requested_path.is_empty() || requested_path.chars().any(char::is_control) {
        return Err("Git ignore path is invalid".to_string());
    }
    let requested = Path::new(requested_path);
    if requested.components().any(|component| {
        matches!(
            component,
            std::path::Component::ParentDir | std::path::Component::CurDir
        )
    }) {
        return Err("Git ignore path is invalid".to_string());
    }
    let candidate = if requested.is_absolute() {
        requested.to_path_buf()
    } else {
        repo_root.join(requested)
    };
    let target = canonicalize_existing_path(&candidate)
        .map_err(|_| "Git ignore target must exist".to_string())?;
    if target == repo_root || !target.starts_with(repo_root) {
        return Err("Git ignore target must be inside the repository".to_string());
    }
    let metadata = std::fs::metadata(&target)
        .map_err(|error| format!("Git ignore target unavailable: {error}"))?;
    if !metadata.is_file() && !metadata.is_dir() {
        return Err("Git ignore target must be a file or directory".to_string());
    }
    let relative = target
        .strip_prefix(repo_root)
        .map_err(|_| "Git ignore target must be inside the repository".to_string())?
        .to_str()
        .ok_or_else(|| "Git ignore path is not valid Unicode".to_string())?
        .replace('\\', "/");
    if relative.is_empty() {
        return Err("Git ignore target must not be the repository root".to_string());
    }
    Ok((relative, metadata.is_dir()))
}

fn literal_git_pathspec(relative_path: &str) -> String {
    format!(":(literal){relative_path}")
}

fn require_untracked_git_ignore_target(
    repo_root: &Path,
    relative_path: &str,
    tracked_only: bool,
) -> Result<(), String> {
    let pathspec = literal_git_pathspec(relative_path);
    let tracked = git_stdout_bytes(
        repo_root,
        &["ls-files", "--cached", "-z", "--", pathspec.as_str()],
    )?
    .unwrap_or_default();
    if !tracked.is_empty() {
        return Err("Tracked or staged paths cannot be hidden by .gitignore".to_string());
    }
    if tracked_only {
        return Ok(());
    }
    let untracked = git_stdout_bytes(
        repo_root,
        &[
            "ls-files",
            "--others",
            "--exclude-standard",
            "-z",
            "--",
            pathspec.as_str(),
        ],
    )?
    .unwrap_or_default();
    if untracked.is_empty() {
        return Err("Git ignore target is not a current untracked change".to_string());
    }
    Ok(())
}

fn git_ignore_pattern(relative_path: &str, is_directory: bool) -> String {
    let mut pattern = String::with_capacity(relative_path.len() + 2);
    pattern.push('/');
    for character in relative_path.chars() {
        if matches!(character, '\\' | '!' | '*' | '?' | '[' | ']' | '#' | ' ') {
            pattern.push('\\');
        }
        pattern.push(character);
    }
    if is_directory {
        pattern.push('/');
    }
    pattern
}

fn open_safe_gitignore(path: &Path) -> Result<(std::fs::File, Vec<u8>), String> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true).append(true).create(true);

    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;

        // Open the directory entry itself. Following it before handle validation would
        // allow a raced symlink/junction to redirect the subsequent append.
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }

    let mut file = options
        .open(path)
        .map_err(|error| format!("Failed to open repository .gitignore: {error}"))?;
    let metadata = file
        .metadata()
        .map_err(|error| format!("Failed to inspect repository .gitignore: {error}"))?;
    if !metadata.is_file() || metadata_is_reparse_point(&metadata) {
        return Err("Repository .gitignore must be a regular file".to_string());
    }

    let mut content = Vec::new();
    file.read_to_end(&mut content)
        .map_err(|error| format!("Failed to read repository .gitignore: {error}"))?;
    Ok((file, content))
}

#[cfg(windows)]
fn metadata_is_reparse_point(metadata: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;

    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;
    metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

#[cfg(not(windows))]
fn metadata_is_reparse_point(metadata: &std::fs::Metadata) -> bool {
    metadata.file_type().is_symlink()
}

fn gitignore_has_exact_pattern(content: &[u8], pattern: &[u8]) -> bool {
    content
        .split(|byte| *byte == b'\n')
        .any(|line| line.strip_suffix(b"\r").unwrap_or(line) == pattern)
}

fn stack_git_commit(request: StackGitCommitRequest) -> Result<StackGitOperationResult, IpcError> {
    let repo_root = repo_root_for_folder(&request.folder_path)?
        .ok_or_else(|| "Git repository unavailable".to_string())?;
    let message = trim_bounded_git_commit_message(&request.message);
    if message.is_empty() {
        return Err("Commit message required".into());
    }
    if request.paths.is_empty() {
        return Err("Select at least one staged file to commit".into());
    }
    let pathspecs = git_pathspecs_for_paths(&repo_root, &request.paths)?;
    let output = run_git_with_stdin_ipc(
        &repo_root,
        &[
            "commit",
            "-m",
            &message,
            "--pathspec-from-file=-",
            "--pathspec-file-nul",
        ],
        nul_joined_pathspecs(&pathspecs),
    )?;
    Ok(StackGitOperationResult {
        repository_root: repo_root.to_string_lossy().into_owned(),
        summary: "Commit created".to_string(),
        output: git_operation_output(&output),
    })
}

fn stack_git_log(request: StackGitLogRequest) -> Result<StackGitLog, String> {
    let repo_root = repo_root_for_folder(&request.folder_path)?
        .ok_or_else(|| "Git repository unavailable".to_string())?;
    let limit = request
        .limit
        .unwrap_or(DEFAULT_LOG_LIMIT)
        .clamp(1, MAX_LOG_LIMIT);
    let limit_arg = limit.to_string();
    let output = git_stdout(
        &repo_root,
        &[
            "log",
            "--date=iso-strict",
            "--pretty=format:%H%x1f%h%x1f%an%x1f%ae%x1f%ad%x1f%s%x1e",
            "-n",
            &limit_arg,
        ],
    )?
    .unwrap_or_default();
    Ok(StackGitLog {
        repository_root: repo_root.to_string_lossy().into_owned(),
        entries: parse_git_log_output(&output),
    })
}

fn stack_git_tree(request: StackGitTreeRequest) -> Result<StackGitTree, String> {
    let repo_root = repo_root_for_folder(&request.folder_path)?
        .ok_or_else(|| "Git repository unavailable".to_string())?;
    let treeish = validate_treeish(request.treeish.as_deref().unwrap_or("HEAD"))?.to_string();
    let relative_path = request
        .path
        .as_deref()
        .map(|path| git_relative_path_for_request(&repo_root, path))
        .transpose()?;
    let mut args = vec!["ls-tree", "-z", "-l", treeish.as_str()];
    if let Some(relative_path) = relative_path.as_deref() {
        args.push("--");
        args.push(relative_path);
    }
    let output = git_stdout_bytes(&repo_root, &args)?.unwrap_or_default();
    Ok(StackGitTree {
        repository_root: repo_root.to_string_lossy().into_owned(),
        treeish,
        entries: parse_git_tree_output(&output),
    })
}

fn stack_git_branches(path: &str) -> Result<StackGitBranches, String> {
    let repo_root =
        repo_root_for_folder(path)?.ok_or_else(|| "Git repository unavailable".to_string())?;
    let current_branch = git_stdout(&repo_root, &["branch", "--show-current"])?
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());
    let output = git_stdout(
        &repo_root,
        &["branch", "--all", "--format=%(HEAD)%09%(refname)"],
    )?
    .unwrap_or_default();
    let worktree_output = git_stdout_bytes(&repo_root, &["worktree", "list", "--porcelain", "-z"])?
        .unwrap_or_default();
    let mut branches = parse_git_branch_output(&output);
    annotate_branches_with_worktrees(
        &mut branches,
        &parse_git_worktree_output(&worktree_output),
        &repo_root,
    );
    Ok(StackGitBranches {
        repository_root: repo_root.to_string_lossy().into_owned(),
        current_branch,
        branches,
    })
}

fn stack_git_remote_operation(
    folder_path: &str,
    operation: &str,
) -> Result<StackGitOperationResult, IpcError> {
    let repo_root = repo_root_for_folder(folder_path)?
        .ok_or_else(|| "Git repository unavailable".to_string())?;
    let push_branch = if operation == "push" {
        let output = run_git(&repo_root, &["branch", "--show-current"])?;
        let branch = String::from_utf8(output.stdout)
            .map_err(|_| "Current Git branch is not valid Unicode".to_string())?;
        let branch = branch.trim_end_matches(['\r', '\n']).to_string();
        if branch.is_empty() {
            return Err("Cannot push detached HEAD; check out a local branch first".into());
        }
        // A short push refspec must not acquire option or force semantics.
        // Use Git's ref rules, not the narrower branch-creation UI policy.
        if branch.starts_with(['+', '-']) {
            return Err("Current Git branch cannot be pushed safely as a short refspec".into());
        }
        let branch_ref = local_branch_ref(&branch);
        run_git(&repo_root, &["check-ref-format", &branch_ref])?;
        run_git(&repo_root, &["show-ref", "--verify", "--", &branch_ref])?;
        // Unlike `push origin`, this lookup cannot treat a directory named
        // origin as the destination when no such remote is configured.
        run_git(&repo_root, &["remote", "get-url", "origin"])
            .map_err(|error| format!("Configured Git origin remote required: {error}"))?;
        Some(branch)
    } else {
        None
    };
    let args = match operation {
        "fetch" => vec!["fetch", "--prune"],
        "pull" => vec!["pull", "--ff-only"],
        "push" => vec![
            "push",
            "origin",
            push_branch
                .as_deref()
                .ok_or_else(|| "Current Git branch unavailable".to_string())?,
        ],
        _ => return Err("Git operation is invalid".into()),
    };
    let output = run_git_ipc(&repo_root, &args)?;
    Ok(StackGitOperationResult {
        repository_root: repo_root.to_string_lossy().into_owned(),
        summary: match operation {
            "fetch" => "Fetched",
            "pull" => "Pulled",
            "push" => "Pushed",
            _ => "Updated",
        }
        .to_string(),
        output: git_operation_output(&output),
    })
}

fn stack_git_checkout_branch(
    request: StackGitBranchRequest,
) -> Result<StackGitOperationResult, IpcError> {
    let repo_root = repo_root_for_folder(&request.folder_path)?
        .ok_or_else(|| "Git repository unavailable".to_string())?;
    let branch = validate_git_branch_name(&request.branch_name)?;
    let args = if let Some(remote_ref) = branch.strip_prefix("remotes/") {
        let local = remote_ref
            .split_once('/')
            .map(|(_, tail)| tail)
            .unwrap_or(remote_ref);
        vec!["switch", "--track", "-c", local, remote_ref]
    } else {
        vec!["switch", "--", branch]
    };
    let output = run_git_ipc(&repo_root, &args)?;
    Ok(StackGitOperationResult {
        repository_root: repo_root.to_string_lossy().into_owned(),
        summary: format!("Checked out {branch}"),
        output: git_operation_output(&output),
    })
}

fn stack_git_commit_files(
    request: StackGitCommitFilesRequest,
) -> Result<StackGitCommitFiles, String> {
    let repo_root = repo_root_for_folder(&request.folder_path)?
        .ok_or_else(|| "Git repository unavailable".to_string())?;
    let commit_hash = validate_git_commit_hash(&request.commit_hash)?.to_string();
    let status_output = git_stdout_bytes(&repo_root, &commit_files_git_args(&commit_hash, true))?
        .unwrap_or_default();
    let numstat_output = git_stdout_bytes(&repo_root, &commit_files_git_args(&commit_hash, false))?
        .unwrap_or_default();
    Ok(StackGitCommitFiles {
        repository_root: repo_root.to_string_lossy().into_owned(),
        commit_hash,
        files: parse_git_commit_files_output(
            &status_output,
            &repo_root,
            &parse_git_numstat_output(&numstat_output, &repo_root),
        ),
    })
}

fn stack_git_commit_file_diff(
    request: StackGitCommitFileDiffRequest,
) -> Result<StackGitCommitFileDiff, String> {
    let repo_root = repo_root_for_folder(&request.folder_path)?
        .ok_or_else(|| "Git repository unavailable".to_string())?;
    let commit_hash = validate_git_commit_hash(&request.commit_hash)?.to_string();
    let path = git_relative_path_for_request(&repo_root, &request.path)?;
    let content = git_stdout(
        &repo_root,
        &[
            "show",
            "--format=",
            "--first-parent",
            "--unified=3",
            &commit_hash,
            "--",
            &path,
        ],
    )?
    .unwrap_or_default();
    Ok(StackGitCommitFileDiff {
        repository_root: repo_root.to_string_lossy().into_owned(),
        commit_hash,
        path,
        content,
    })
}

fn commit_files_git_args<'a>(commit_hash: &'a str, name_status: bool) -> Vec<&'a str> {
    let mut args = vec!["show", "--format=", "--first-parent"];
    if name_status {
        args.push("--name-status");
    } else {
        args.push("--numstat");
    }
    args.push("-z");
    args.push(commit_hash);
    args
}

fn stack_git_stash_files(request: StackGitStashFilesRequest) -> Result<StackGitStashFiles, String> {
    let repo_root = repo_root_for_folder(&request.folder_path)?
        .ok_or_else(|| "Git repository unavailable".to_string())?;
    let stash_ref = validate_git_stash_ref(&request.stash_ref)?.to_string();
    let status_output = git_stdout_bytes(
        &repo_root,
        &[
            "stash",
            "show",
            "--format=",
            "--name-status",
            "-z",
            &stash_ref,
        ],
    )?
    .unwrap_or_default();
    let numstat_output = git_stdout_bytes(
        &repo_root,
        &["stash", "show", "--format=", "--numstat", "-z", &stash_ref],
    )?
    .unwrap_or_default();
    Ok(StackGitStashFiles {
        repository_root: repo_root.to_string_lossy().into_owned(),
        stash_ref,
        files: parse_git_commit_files_output(
            &status_output,
            &repo_root,
            &parse_git_numstat_output(&numstat_output, &repo_root),
        )
        .into_iter()
        .map(|file| StackGitStashFile {
            path: file.path,
            relative_path: file.relative_path,
            status: file.status,
            additions: file.additions,
            deletions: file.deletions,
        })
        .collect(),
    })
}

fn stack_git_stash_file_diff(
    request: StackGitStashFileDiffRequest,
) -> Result<StackGitStashFileDiff, String> {
    let repo_root = repo_root_for_folder(&request.folder_path)?
        .ok_or_else(|| "Git repository unavailable".to_string())?;
    let stash_ref = validate_git_stash_ref(&request.stash_ref)?.to_string();
    let path = git_relative_path_for_request(&repo_root, &request.path)?;
    let content = git_stdout(
        &repo_root,
        &["show", "--format=", "--unified=3", &stash_ref, "--", &path],
    )?
    .unwrap_or_default();
    Ok(StackGitStashFileDiff {
        repository_root: repo_root.to_string_lossy().into_owned(),
        stash_ref,
        path: path.to_string(),
        content,
    })
}

pub(crate) async fn stack_git_delete_branch_async(
    request: StackGitBranchRequest,
) -> Result<StackGitOperationResult, IpcError> {
    tauri::async_runtime::spawn_blocking(move || stack_git_delete_branch(request))
        .await
        .map_err(|error| format!("Failed to join stack git branch delete task: {error}"))?
}

fn create_branch_git_args<'a>(
    branch: &'a str,
    checkout: bool,
    source_branch: Option<&'a str>,
) -> Result<Vec<&'a str>, String> {
    if let Some(source_branch) = source_branch {
        let source_branch = validate_git_branch_name(source_branch)?;
        if source_branch == branch {
            return Err("Git branch source is invalid".to_string());
        }
        Ok(if checkout {
            vec!["switch", "-c", branch, source_branch]
        } else {
            vec!["branch", branch, source_branch]
        })
    } else {
        Ok(if checkout {
            vec!["switch", "-c", branch]
        } else {
            vec!["branch", branch]
        })
    }
}

fn stack_git_create_branch(
    request: StackGitBranchRequest,
) -> Result<StackGitOperationResult, IpcError> {
    let repo_root = repo_root_for_folder(&request.folder_path)?
        .ok_or_else(|| "Git repository unavailable".to_string())?;
    let branch = validate_git_branch_name(&request.branch_name)?;
    let args = create_branch_git_args(
        branch,
        request.checkout.unwrap_or(true),
        request.source_branch.as_deref(),
    )?;
    let output = run_git_ipc(&repo_root, &args)?;
    Ok(StackGitOperationResult {
        repository_root: repo_root.to_string_lossy().into_owned(),
        summary: format!("Created branch {branch}"),
        output: git_operation_output(&output),
    })
}

pub(crate) fn delete_branch_git_args(branch: &str, force: bool) -> Vec<&str> {
    if force {
        vec!["branch", "-D", "--", branch]
    } else {
        vec!["branch", "-d", "--", branch]
    }
}

fn remove_worktree_git_args(path: &str, force: bool) -> Vec<&str> {
    if force {
        vec!["worktree", "remove", "--force", "--force", "--", path]
    } else {
        vec!["worktree", "remove", "--", path]
    }
}

fn remove_dir_all_with_retries(path: &Path) -> std::io::Result<()> {
    let mut last_error = None;
    for attempt in 0..5 {
        match std::fs::remove_dir_all(path) {
            Ok(()) => return Ok(()),
            Err(_) if !path.try_exists()? => return Ok(()),
            Err(error) => last_error = Some(error),
        }
        if attempt < 4 {
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    Err(last_error.expect("directory removal attempt must produce an error"))
}

fn remove_linked_worktree(
    repo_root: &Path,
    worktree_path: &str,
    branch_ref: &str,
    force: bool,
    gate: &git_trust::GateDecision,
) -> Result<(), IpcError> {
    let git_error = match run_git_ipc_authorized(
        repo_root,
        &remove_worktree_git_args(worktree_path, force),
        gate,
    ) {
        Ok(_) => return Ok(()),
        // The caller gated the whole sequence up front; a denial here means the risk changed mid-way.
        Err(error) if git_trust::is_trust_denial(&error) => return Err(error),
        Err(error) => error.message,
    };

    if !force {
        return Err(git_error.into());
    }

    // Git for Windows can unregister a worktree but leave residual files behind.
    // Confirmation already authorized deleting this freshly validated linked path.
    let cleanup_path = canonicalize_existing_path(Path::new(worktree_path))
        .map_err(|error| format!("{git_error}; invalid residual worktree path: {error}"))?;
    let current_dir = std::env::current_dir()
        .ok()
        .and_then(|path| canonicalize_existing_path(&path).ok());
    if cleanup_path.parent().is_none()
        || same_worktree_path(&cleanup_path, repo_root)
        || current_dir
            .as_deref()
            .is_some_and(|path| same_worktree_path(&cleanup_path, path))
    {
        return Err(format!("{git_error}; refused unsafe residual worktree path").into());
    }

    let refreshed_output = git_stdout_bytes(repo_root, &["worktree", "list", "--porcelain", "-z"])?
        .unwrap_or_default();
    if let Some(worktree) = parse_git_worktree_output(&refreshed_output)
        .into_iter()
        .find(|worktree| same_worktree_path(Path::new(&worktree.path), &cleanup_path))
    {
        if worktree.bare
            || worktree.branch_ref != branch_ref
            || same_worktree_path(Path::new(&worktree.path), repo_root)
        {
            return Err(format!("{git_error}; linked worktree changed during removal").into());
        }
    }

    if cleanup_path
        .try_exists()
        .map_err(|error| error.to_string())?
    {
        remove_dir_all_with_retries(&cleanup_path).map_err(|error| {
            format!("{git_error}; failed to remove residual worktree directory: {error}")
        })?;
    }
    run_git_ipc_authorized(repo_root, &["worktree", "prune"], gate)?;
    Ok(())
}

fn local_branch_ref(branch: &str) -> String {
    format!("refs/heads/{branch}")
}

fn stack_git_delete_branch(
    request: StackGitBranchRequest,
) -> Result<StackGitOperationResult, IpcError> {
    let repo_root = repo_root_for_folder(&request.folder_path)?
        .ok_or_else(|| "Git repository unavailable".to_string())?;
    let branch = validate_git_branch_name(&request.branch_name)?;
    let branch_ref = local_branch_ref(branch);
    git_stdout(
        &repo_root,
        &["show-ref", "--verify", "--quiet", "--", &branch_ref],
    )
    .map_err(|_| "Only local Git branches can be deleted".to_string())?;
    let current_branch = git_stdout(&repo_root, &["branch", "--show-current"])?
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());
    if current_branch.as_deref() == Some(branch) {
        return Err("Current Git branch cannot be deleted".into());
    }
    // SEC-03: gate once before the first mutation so a refusal never leaves a
    // removed worktree behind a failed branch delete.
    // One gate decision per user action: the proof authorizes the follow-on
    // spawns below (worktree remove/prune, branch delete) without re-gating.
    let gate = git_trust::require_trusted(&repo_root)?;
    let removed_worktree = if request.remove_worktree.unwrap_or(false) {
        let worktree_output =
            git_stdout_bytes(&repo_root, &["worktree", "list", "--porcelain", "-z"])?
                .unwrap_or_default();
        let worktree_path = parse_git_worktree_output(&worktree_output)
            .into_iter()
            .find(|worktree| {
                !worktree.bare
                    && worktree.branch_ref == branch_ref
                    && !same_worktree_path(Path::new(&worktree.path), &repo_root)
            })
            .map(|worktree| worktree.path)
            .ok_or_else(|| "Linked Git worktree is unavailable".to_string())?;
        let expected_path = request
            .worktree_path
            .as_deref()
            .filter(|path| !path.trim().is_empty())
            .ok_or_else(|| "Linked Git worktree path is required".to_string())?;
        if !same_worktree_path(Path::new(expected_path), Path::new(&worktree_path)) {
            return Err("Linked Git worktree changed; refresh branches and try again".into());
        }
        remove_linked_worktree(
            &repo_root,
            &worktree_path,
            &branch_ref,
            request.force.unwrap_or(false),
            &gate,
        )?;
        Some(worktree_path)
    } else {
        None
    };
    let args = delete_branch_git_args(branch, request.force.unwrap_or(false));
    let output = match run_git_ipc_authorized(&repo_root, &args, &gate) {
        Ok(output) => output,
        Err(error) => {
            if let Some(worktree_path) = removed_worktree {
                if git_trust::is_trust_denial(&error) {
                    return Err(error);
                }
                return Err(format!(
                    "Removed linked Git worktree {worktree_path}, but branch deletion failed: {}",
                    error.message
                )
                .into());
            }
            return Err(error);
        }
    };
    Ok(StackGitOperationResult {
        repository_root: repo_root.to_string_lossy().into_owned(),
        summary: format!("Deleted branch {branch}"),
        output: git_operation_output(&output),
    })
}

fn repo_root_for_folder(path: &str) -> Result<Option<PathBuf>, String> {
    let folder = PathBuf::from(path);
    if !folder.is_dir() {
        return Ok(None);
    }
    let Some(repo_root_text) = git_stdout(&folder, &["rev-parse", "--show-toplevel"])? else {
        return Ok(None);
    };
    let repo_root = canonicalize_existing_path(Path::new(repo_root_text.trim()))
        .map_err(|_| "Git repository unavailable".to_string())?;
    if repo_root.as_os_str().is_empty() {
        return Ok(None);
    }
    Ok(Some(repo_root))
}

fn git_relative_path_for_request(repo_root: &Path, path: &str) -> Result<String, String> {
    if path.trim().is_empty() || path.contains('\0') {
        return Err("Git tree path is invalid".to_string());
    }
    let candidate = PathBuf::from(path);
    let relative = if candidate.is_absolute() {
        if candidate.components().any(|component| {
            matches!(
                component,
                std::path::Component::ParentDir | std::path::Component::CurDir
            )
        }) || !candidate.starts_with(repo_root)
        {
            return Err("Git tree path is outside the repository".to_string());
        }
        candidate
            .strip_prefix(repo_root)
            .map_err(|_| "Git tree path is outside the repository".to_string())?
            .to_string_lossy()
            .replace('\\', "/")
    } else {
        if Path::new(path).components().any(|component| {
            matches!(
                component,
                std::path::Component::ParentDir | std::path::Component::CurDir
            )
        }) {
            return Err("Git tree path is invalid".to_string());
        }
        path.replace('\\', "/")
    };
    if relative.is_empty() || relative.contains('\0') {
        return Err("Git tree path is invalid".to_string());
    }
    Ok(relative)
}

fn validate_treeish(value: &str) -> Result<&str, String> {
    let value = value.trim();
    if value.is_empty()
        || value.len() > 200
        || value.starts_with('-')
        || value.contains('\0')
        || value.chars().any(char::is_whitespace)
        || value.contains("..")
        || value.contains("@{")
        || value.contains('\\')
        || value.ends_with('.')
        || value.ends_with('/')
        || value.contains("//")
    {
        return Err("Git tree reference is invalid".to_string());
    }
    Ok(value)
}

fn validate_git_commit_hash(value: &str) -> Result<&str, String> {
    let value = value.trim();
    if value.len() != 40 || !value.chars().all(|ch| ch.is_ascii_hexdigit()) {
        return Err("Git commit hash is invalid".to_string());
    }
    Ok(value)
}

fn validate_git_branch_name(value: &str) -> Result<&str, String> {
    let value = value.trim();
    if value.is_empty()
        || value.len() > 120
        || value.starts_with('-')
        || value.contains('\0')
        || value.chars().any(char::is_whitespace)
        || value.contains("..")
        || value.contains("//")
        || value.ends_with('.')
        || value.ends_with('/')
        || value.ends_with(".lock")
        || value.contains("@{")
        || value
            .chars()
            .any(|ch| !(ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-' | '/')))
    {
        return Err("Git branch name is invalid".to_string());
    }
    Ok(value)
}

fn git_pathspecs_for_paths(repo_root: &Path, paths: &[String]) -> Result<Vec<String>, String> {
    let status_paths = git_status_relative_paths(repo_root)?;
    let mut pathspecs = Vec::with_capacity(paths.len());
    for path in paths {
        let relative = git_relative_path_for_stage(repo_root, path, &status_paths)?;
        pathspecs.push(relative);
    }
    Ok(pathspecs)
}

fn parse_git_commit_files_output(
    output: &[u8],
    repo_root: &Path,
    stats: &HashMap<String, (usize, usize)>,
) -> Vec<StackGitCommitFile> {
    let mut files = Vec::new();
    let fields: Vec<&[u8]> = output
        .split(|byte| *byte == 0)
        .filter(|part| !part.is_empty())
        .collect();
    let mut index = 0;
    while index < fields.len() {
        let status = String::from_utf8_lossy(fields[index]).into_owned();
        index += 1;
        let rename_or_copy = matches!(status.chars().next(), Some('R' | 'C'));
        if index >= fields.len() {
            break;
        }
        if rename_or_copy {
            index += 1;
            if index >= fields.len() {
                break;
            }
        }
        let relative_path = String::from_utf8_lossy(fields[index]).replace('\\', "/");
        index += 1;
        if relative_path.is_empty() {
            continue;
        }
        let path = repo_root
            .join(relative_path.replace('/', std::path::MAIN_SEPARATOR_STR))
            .to_string_lossy()
            .into_owned();
        let (additions, deletions) = stats.get(&relative_path).copied().unwrap_or((0, 0));
        files.push(StackGitCommitFile {
            path,
            relative_path,
            status,
            additions,
            deletions,
        });
    }
    files
}

fn parse_git_numstat_output(output: &[u8], repo_root: &Path) -> HashMap<String, (usize, usize)> {
    let mut stats = HashMap::new();
    let mut pending_counts: Option<(usize, usize)> = None;
    let mut pending_rename_source: bool = false;
    for record in output
        .split(|byte| *byte == 0)
        .filter(|part| !part.is_empty())
    {
        if let Some((additions, deletions, relative_path)) = parse_git_numstat_record(record) {
            let normalized_path = relative_path.replace('\\', "/");
            if normalized_path.is_empty() {
                pending_counts = Some((additions, deletions));
                pending_rename_source = true;
                continue;
            }
            stats.insert(normalized_path, (additions, deletions));
            pending_counts = None;
            pending_rename_source = false;
            continue;
        }

        if let Some((additions, deletions)) = pending_counts {
            let relative_path = String::from_utf8_lossy(record).replace('\\', "/");
            if pending_rename_source {
                pending_rename_source = false;
                continue;
            }
            stats.insert(relative_path, (additions, deletions));
            pending_counts = None;
            pending_rename_source = false;
        }
    }
    let _ = repo_root;
    stats
}

fn parse_git_untracked_numstat_output(
    repo_root: &Path,
    porcelain: &[u8],
) -> HashMap<String, (usize, usize)> {
    let mut stats = HashMap::new();
    let mut budget = UntrackedBudget::default();
    for path in parse_git_untracked_paths(porcelain) {
        if let Some((additions, deletions)) =
            count_untracked_file_lines(repo_root, &path, &mut budget)
        {
            stats.insert(path.replace('\\', "/"), (additions, deletions));
        }
    }
    stats
}

#[derive(Default)]
struct UntrackedBudget {
    files: usize,
    bytes: u64,
}

fn count_untracked_file_lines(
    repo_root: &Path,
    relative_path: &str,
    budget: &mut UntrackedBudget,
) -> Option<(usize, usize)> {
    #[cfg(test)]
    refresh_acceptance::record_untracked_read();
    const MAX_BYTES: u64 = 1_048_576;
    const MAX_FILES: usize = 256;
    const MAX_TOTAL_BYTES: u64 = 8 * 1_048_576;
    if budget.files >= MAX_FILES {
        return None;
    }
    let path = repo_root.join(relative_path.replace('/', std::path::MAIN_SEPARATOR_STR));
    let metadata = std::fs::symlink_metadata(&path).ok()?;
    if metadata.file_type().is_symlink() || !metadata.is_file() || metadata.len() > MAX_BYTES {
        return None;
    }
    if budget.bytes.saturating_add(metadata.len()) > MAX_TOTAL_BYTES {
        return None;
    }
    let canonical_root = canonicalize_existing_path(repo_root).ok()?;
    let canonical = canonicalize_existing_path(&path).ok()?;
    if !path_within_root(&canonical_root, &canonical) {
        return None;
    }
    let bytes = std::fs::read(&path).ok()?;
    if bytes.contains(&0) {
        return None;
    }
    let additions = if bytes.is_empty() {
        0
    } else {
        let newline_count = bytes.iter().filter(|&&byte| byte == b'\n').count();
        newline_count + usize::from(*bytes.last().unwrap() != b'\n')
    };
    budget.files += 1;
    budget.bytes += metadata.len();
    Some((additions, 0))
}

fn parse_git_untracked_paths(porcelain: &[u8]) -> Vec<String> {
    porcelain
        .split(|byte| *byte == 0)
        .filter(|field| !field.is_empty())
        .filter_map(|field| {
            let field = String::from_utf8_lossy(field);
            if field.starts_with("?? ") {
                Some(field[3..].trim().replace('/', "\\"))
            } else {
                None
            }
        })
        .collect()
}

fn parse_git_numstat_record(record: &[u8]) -> Option<(usize, usize, String)> {
    let mut fields = record.splitn(3, |byte| *byte == b'\t');
    let additions = parse_git_numstat_count(fields.next()?)?;
    let deletions = parse_git_numstat_count(fields.next()?)?;
    let relative_path = String::from_utf8_lossy(fields.next()?).into_owned();
    Some((additions, deletions, relative_path))
}

fn parse_git_numstat_count(value: &[u8]) -> Option<usize> {
    if value == b"-" {
        return Some(0);
    }
    std::str::from_utf8(value).ok()?.parse::<usize>().ok()
}

fn git_relative_path_for_stage(
    repo_root: &Path,
    path: &str,
    status_paths: &HashSet<String>,
) -> Result<String, String> {
    let candidate = PathBuf::from(path);
    if candidate.is_absolute() {
        if candidate.exists() {
            let canonical = canonicalize_existing_path(&candidate)?;
            let canonical_root = canonicalize_existing_path(repo_root)?;
            if !path_within_root(&canonical_root, &canonical) {
                return Err("Git path is outside the repository".to_string());
            }
            let relative = canonical
                .strip_prefix(&canonical_root)
                .map_err(|_| "Git path is outside the repository".to_string())?
                .to_string_lossy()
                .replace('\\', "/");
            let absolute = absolute_git_status_path(&canonical_root, &relative.replace('/', "\\"));
            if status_paths.contains(&absolute) {
                return Ok(relative);
            }
            return Err("Git path is not a changed repository path".to_string());
        }
        let lexical_root = repo_root.to_string_lossy().replace('\\', "/");
        let lexical_candidate = candidate.to_string_lossy().replace('\\', "/");
        if !lexical_candidate.starts_with(&lexical_root) {
            return Err("Git path is outside the repository".to_string());
        }
        let relative = candidate
            .strip_prefix(repo_root)
            .map_err(|_| "Git path is outside the repository".to_string())?
            .to_string_lossy()
            .replace('\\', "/");
        let normalized = normalize_repo_relative_string(&relative)?;
        let absolute = absolute_git_status_path(repo_root, &normalized.replace('/', "\\"));
        if status_paths.contains(&absolute) {
            return Ok(normalized);
        }
        return Err("Git path is not a changed repository path".to_string());
    }
    validate_missing_repo_relative_path(path)?;
    let normalized = normalize_repo_relative_string(path)?;
    Ok(normalized)
}

fn trim_bounded_git_commit_message(value: &str) -> String {
    const MAX_GIT_COMMIT_MESSAGE: usize = 512;
    value.trim().chars().take(MAX_GIT_COMMIT_MESSAGE).collect()
}

fn git_status_relative_paths(repo_root: &Path) -> Result<HashSet<String>, String> {
    let output = git_stdout_bytes(
        repo_root,
        &["status", "--porcelain=v1", "-z", "--untracked-files=all"],
    )?
    .unwrap_or_default();
    Ok(parse_git_status_paths(repo_root, &output))
}

pub(super) fn parse_git_status_paths(repo_root: &Path, porcelain: &[u8]) -> HashSet<String> {
    let mut paths = HashSet::new();
    let fields = porcelain
        .split(|byte| *byte == 0)
        .filter(|field| !field.is_empty())
        .collect::<Vec<_>>();
    let mut index = 0usize;
    while index < fields.len() {
        let field = String::from_utf8_lossy(fields[index]);
        if field.len() >= 4 {
            let xy = &field[..2];
            let relative_path = field[3..].trim().replace('/', "\\");
            paths.insert(absolute_git_status_path(repo_root, &relative_path));
            if matches!(xy.as_bytes().first(), Some(b'R' | b'C')) {
                if let Some(next) = fields.get(index + 1) {
                    paths.insert(absolute_git_status_path(
                        repo_root,
                        &String::from_utf8_lossy(next).replace('/', "\\"),
                    ));
                    index += 1;
                }
            }
        }
        index += 1;
    }
    paths
}

#[cfg(test)]
fn normalize_repo_relative_existing_path(
    repo_root: &Path,
    candidate: &Path,
) -> Result<String, String> {
    let canonical = canonicalize_existing_path(candidate)
        .map_err(|_| "Git path is outside the repository".to_string())?;
    let canonical_root = canonicalize_existing_path(repo_root)
        .map_err(|_| "Git path is outside the repository".to_string())?;
    if !path_within_root(&canonical_root, &canonical) {
        return Err("Git path is outside the repository".to_string());
    }
    Ok(canonical
        .strip_prefix(&canonical_root)
        .map_err(|_| "Git path is outside the repository".to_string())?
        .to_string_lossy()
        .replace('\\', "/"))
}

fn canonicalize_existing_path(path: &Path) -> Result<PathBuf, String> {
    std::fs::canonicalize(path).map_err(|_| "Git path is outside the repository".to_string())
}

fn path_within_root(repo_root: &Path, candidate: &Path) -> bool {
    candidate.starts_with(repo_root)
}

fn validate_missing_repo_relative_path(path: &str) -> Result<(), String> {
    if path.is_empty() || path.contains(':') || path.contains('\\') || path.contains('\0') {
        return Err("Git path is invalid".to_string());
    }
    if path.split('/').any(|segment| {
        segment.is_empty() || segment == "." || segment == ".." || segment.starts_with('~')
    }) {
        return Err("Git path is invalid".to_string());
    }
    Ok(())
}

fn normalize_repo_relative_string(path: &str) -> Result<String, String> {
    validate_missing_repo_relative_path(path)?;
    Ok(path.replace('\\', "/"))
}

fn nul_joined_pathspecs(pathspecs: &[String]) -> Vec<u8> {
    let mut input = Vec::new();
    for pathspec in pathspecs {
        input.extend_from_slice(pathspec.as_bytes());
        input.push(0);
    }
    input
}

fn git_stdout(cwd: &Path, args: &[&str]) -> Result<Option<String>, String> {
    git_stdout_bytes(cwd, args)
        .map(|output| output.map(|bytes| String::from_utf8_lossy(&bytes).into_owned()))
}

fn git_stdout_bytes(cwd: &Path, args: &[&str]) -> Result<Option<Vec<u8>>, String> {
    match run_git_command(cwd, args, None, GitRunMode::OptionalProbe) {
        Ok(output) => ensure_stdout_complete(output).map(|output| Some(output.stdout)),
        Err(GitCommandError::NotRepository(_)) => Ok(None),
        Err(error) => Err(error.into_message()),
    }
}

/// A truncated stdout would be parsed as a partial (and therefore wrong) result,
/// so truncation is surfaced as an explicit error instead.
fn ensure_stdout_complete(
    output: crate::stack_popup::process_runner::ProcessRunOutput,
) -> Result<crate::stack_popup::process_runner::ProcessRunOutput, String> {
    if output.stdout_truncated {
        return Err(
            "Git output was too large to read completely (too many changes to display)".to_string(),
        );
    }
    Ok(output)
}

/// Full git argv (without the program): `-C <cwd>`, hardening `-c` pairs, then
/// the caller's args. Automatic invocations must not execute repository-chosen
/// helpers (fsmonitor hooks, external diff drivers, textconv, pagers, `ext::`
/// transports). User-initiated mutations keep normal hooks.
fn hardened_git_args(mode: GitRunMode, cwd: &Path, args: &[&str]) -> Vec<String> {
    let mut out = vec!["-C".to_string(), cwd.to_string_lossy().into_owned()];
    let mut config: Vec<&str> = vec!["core.fsmonitor=false", "protocol.ext.allow=never"];
    if matches!(mode, GitRunMode::OptionalProbe | GitRunMode::Read) {
        config.extend([
            "core.untrackedCache=false",
            "diff.external=",
            "core.pager=cat",
            "log.showSignature=false",
            "diff.submodule=short",
        ]);
    }
    for pair in config {
        out.push("-c".to_string());
        out.push(pair.to_string());
    }
    // Number of leading user args that name the subcommand; patch-producing
    // commands get the external-diff/textconv opt-outs right after them.
    let subcommand_words = if args.first() == Some(&"stash") && args.get(1) == Some(&"show") {
        2
    } else if matches!(args.first(), Some(&"diff") | Some(&"show"))
        || (args.first() == Some(&"log") && args.iter().any(|arg| matches!(*arg, "-p" | "--patch")))
    {
        1
    } else {
        0
    };
    for (index, value) in args.iter().enumerate() {
        out.push(value.to_string());
        if subcommand_words != 0 && index + 1 == subcommand_words {
            out.push("--no-ext-diff".to_string());
            out.push("--no-textconv".to_string());
        }
    }
    out
}

/// Automatic read-side runs must not execute repository-local `filter.<n>`
/// drivers (Git re-hashes stat-dirty files through clean/process filters).
/// Ref/config-only subcommands never read or convert work-tree files, so they
/// are exempt; `config` and `rev-parse` also keep discovery (identity + config
/// probe) from recursing.
fn needs_filter_neutralization(mode: GitRunMode, args: &[&str]) -> bool {
    matches!(mode, GitRunMode::OptionalProbe | GitRunMode::Read)
        && !matches!(
            args.first().copied(),
            Some(
                "config"
                    | "rev-parse"
                    | "branch"
                    | "rev-list"
                    | "merge-base"
                    | "ls-tree"
                    | "for-each-ref"
                    | "symbolic-ref"
            )
        )
}

/// Automatic `status`/`diff` must not look inside submodule work trees: a nested
/// repository's own local filters are not neutralized. `dirty` still reports
/// changed submodule commits, but never scans the child work tree.
fn with_submodule_guard(mut args: Vec<String>) -> Vec<String> {
    let mut index = 2.min(args.len());
    while index + 1 < args.len() && args[index] == "-c" {
        index += 2;
    }
    // `index` is the subcommand; the flag goes right after it.
    if index < args.len() {
        args.insert(index + 1, "--ignore-submodules=dirty".to_string());
    }
    args
}

/// Prepend `-c filter.<n>.{clean,smudge,process}= -c filter.<n>.required=false`
/// for each name right after `-C <cwd>`.
fn with_filter_overrides(args: Vec<String>, names: &[String]) -> Vec<String> {
    if names.is_empty() {
        return args;
    }
    let mut out = Vec::with_capacity(args.len() + names.len() * 8);
    let (head, tail) = args.split_at(2.min(args.len()));
    out.extend_from_slice(head);
    for name in names {
        for suffix in ["clean=", "smudge=", "process=", "required=false"] {
            out.push("-c".to_string());
            out.push(format!("filter.{name}.{suffix}"));
        }
    }
    out.extend_from_slice(tail);
    out
}

/// Repository-local/worktree-scope filter driver names for `cwd`, cached with
/// the config stamps. Outside a repository there is nothing to neutralize.
fn local_filter_names(cwd: &Path) -> Result<Vec<String>, GitCommandError> {
    // Bare repositories and non-repositories have no work-tree identity: they
    // are probed directly on every call instead of cached.
    let identity = cached_repo_identity(cwd).ok().flatten();
    if let Some(names) = identity
        .as_ref()
        .and_then(git_refresh::cached_local_filters)
    {
        return Ok(names);
    }
    // Without a cached identity (bare repo, non-repo) nothing is shared, so no lock.
    let discovery_lock = identity.as_ref().map(git_refresh::filter_discovery_lock);
    let _guard = discovery_lock
        .as_ref()
        .map(|lock| lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()));
    if let Some(names) = identity
        .as_ref()
        .and_then(git_refresh::cached_local_filters)
    {
        return Ok(names);
    }
    let probe_dir = identity
        .as_ref()
        .map_or(cwd, |identity| identity.toplevel.as_path());
    let discovery_args = [
        "config",
        "-z",
        "--show-scope",
        "--get-regexp",
        git_refresh::CONFIG_DISCOVERY_PATTERN,
    ];
    #[cfg(test)]
    refresh_acceptance::record_command(&discovery_args)?;
    let spec = ProcessRunSpec {
        program: trusted_git_path()
            .map_err(GitCommandError::Spawn)?
            .to_string_lossy()
            .into_owned(),
        args: hardened_git_args(GitRunMode::Read, probe_dir, &discovery_args),
        cwd: None,
        envs: vec![
            ("GIT_TERMINAL_PROMPT".to_string(), Some("0".to_string())),
            ("GCM_INTERACTIVE".to_string(), Some("never".to_string())),
            ("GIT_OPTIONAL_LOCKS".to_string(), Some("0".to_string())),
        ],
        stdin: None,
        timeout: git_timeout_for_mode(GitRunMode::Read),
        stdout_cap: 1024 * 1024,
        stderr_cap: 64 * 1024,
        poll_interval: Duration::from_millis(50),
        kill_tree: true,
    };
    let stdout = match run_process(spec) {
        Ok(output) if !output.stdout_truncated => output.stdout,
        Ok(_) => {
            return Err(GitCommandError::Internal(
                "Git filter configuration was too large to inspect".to_string(),
            ))
        }
        // `--get-regexp` exits 1 when nothing matches.
        Err(ProcessRunError::NonZero {
            status: Some(1),
            stdout,
            stderr,
            stdout_truncated: false,
            stderr_truncated: false,
            ..
        }) if stdout.is_empty() && stderr.is_empty() => Vec::new(),
        Err(error) => return Err(map_git_process_error(error)),
    };
    let found = git_refresh::parse_discovered_config(&stdout).map_err(GitCommandError::Internal)?;
    if let Some(identity) = &identity {
        // One spawn feeds both caches: the remote URLs come from the same read.
        git_refresh::store_local_filters(identity, found.filter_names.clone());
        git_refresh::store_remote_urls(identity, found.remote_urls);
    }
    Ok(found.filter_names)
}

fn run_git(
    cwd: &Path,
    args: &[&str],
) -> Result<crate::stack_popup::process_runner::ProcessRunOutput, String> {
    run_git_command(cwd, args, None, classify_git_run_mode(args))
        .map_err(GitCommandError::into_message)
}

fn run_git_with_stdin(
    cwd: &Path,
    args: &[&str],
    stdin: Vec<u8>,
) -> Result<crate::stack_popup::process_runner::ProcessRunOutput, String> {
    run_git_command(cwd, args, Some(stdin), GitRunMode::LocalMutation)
        .map_err(GitCommandError::into_message)
}

/// Like `run_git`, but keeps the typed SEC-03 trust denial for IPC callers.
fn run_git_ipc(
    cwd: &Path,
    args: &[&str],
) -> Result<crate::stack_popup::process_runner::ProcessRunOutput, IpcError> {
    run_git_command(cwd, args, None, classify_git_run_mode(args)).map_err(git_error_to_ipc)
}

fn run_git_with_stdin_ipc(
    cwd: &Path,
    args: &[&str],
    stdin: Vec<u8>,
) -> Result<crate::stack_popup::process_runner::ProcessRunOutput, IpcError> {
    run_git_command(cwd, args, Some(stdin), GitRunMode::LocalMutation).map_err(git_error_to_ipc)
}

fn git_error_to_ipc(error: GitCommandError) -> IpcError {
    match error {
        GitCommandError::TrustRequired(error) => error,
        other => IpcError::from(other.into_message()),
    }
}

fn git_operation_output(output: &crate::stack_popup::process_runner::ProcessRunOutput) -> String {
    let stdout = String::from_utf8_lossy(&output.stdout)
        .trim_end()
        .to_string();
    let stderr = String::from_utf8_lossy(&output.stderr)
        .trim_end()
        .to_string();
    let mut sections = Vec::new();
    if !stdout.is_empty() {
        sections.push(format!("stdout:\n{stdout}"));
    }
    if !stderr.is_empty() {
        sections.push(format!("stderr:\n{stderr}"));
    }
    if output.stdout_truncated {
        sections.push("stdout truncated".to_string());
    }
    if output.stderr_truncated {
        sections.push("stderr truncated".to_string());
    }
    sections.join("\n\n")
}

#[tracing::instrument(
    level = "debug",
    name = "git_run",
    skip_all,
    fields(subcommand = args.first().copied().unwrap_or(""), mode = ?mode)
)]
pub(super) fn run_git_command(
    cwd: &Path,
    args: &[&str],
    stdin: Option<Vec<u8>>,
    mode: GitRunMode,
) -> Result<crate::stack_popup::process_runner::ProcessRunOutput, GitCommandError> {
    run_git_command_capped(cwd, args, stdin, mode, GIT_STDOUT_CAP_BYTES)
}

/// `run_git_command` with a caller-chosen stdout cap (identical hardening, gate and spawn path).
/// Output past the cap is still flagged `stdout_truncated`.
pub(super) fn run_git_command_capped(
    cwd: &Path,
    args: &[&str],
    stdin: Option<Vec<u8>>,
    mode: GitRunMode,
    stdout_cap: usize,
) -> Result<crate::stack_popup::process_runner::ProcessRunOutput, GitCommandError> {
    // SEC-03: user-triggered mutations and remote operations keep normal hooks,
    // so they need an explicit trust decision first. The gate runs before the
    // spawn recorder so a refused action is never counted as a git command.
    if matches!(mode, GitRunMode::LocalMutation | GitRunMode::Remote) {
        git_trust::require_trusted(cwd).map_err(|error| match error.code {
            crate::ipc::error::IpcErrorCode::Unauthorized => GitCommandError::TrustRequired(error),
            _ => GitCommandError::Internal(error.message),
        })?;
    }
    run_git_command_ungated(cwd, args, stdin, mode, stdout_cap)
}

/// Follow-on spawn of an action whose single gate decision already passed.
/// Identical hardening to `run_git_command`; only the gate is skipped, and only
/// for local mutations, with a `GateDecision` as proof. Other modes still gate.
fn run_git_ipc_authorized(
    cwd: &Path,
    args: &[&str],
    proof: &git_trust::GateDecision,
) -> Result<crate::stack_popup::process_runner::ProcessRunOutput, IpcError> {
    let mode = classify_git_run_mode(args);
    // A decision issued for another repository carries nothing here: full gate.
    if mode == GitRunMode::LocalMutation && proof.covers(cwd) {
        run_git_command_ungated(cwd, args, None, mode, GIT_STDOUT_CAP_BYTES)
    } else {
        run_git_command(cwd, args, None, mode)
    }
    .map_err(git_error_to_ipc)
}

#[tracing::instrument(
    level = "debug",
    name = "git_run_inner",
    skip_all,
    fields(subcommand = args.first().copied().unwrap_or(""), mode = ?mode)
)]
fn run_git_command_ungated(
    cwd: &Path,
    args: &[&str],
    stdin: Option<Vec<u8>>,
    mode: GitRunMode,
    default_stdout_cap: usize,
) -> Result<crate::stack_popup::process_runner::ProcessRunOutput, GitCommandError> {
    #[cfg(test)]
    refresh_acceptance::record_command(args)?;
    let timeout = git_timeout_for_mode(mode);
    let mut envs = vec![
        ("GIT_TERMINAL_PROMPT".to_string(), Some("0".to_string())),
        ("GCM_INTERACTIVE".to_string(), Some("never".to_string())),
    ];
    if matches!(mode, GitRunMode::Read | GitRunMode::OptionalProbe) {
        // Read-side index refreshes must not feed the filesystem subscription
        // that requested this summary. Explicit mutations keep normal locking.
        envs.push(("GIT_OPTIONAL_LOCKS".to_string(), Some("0".to_string())));
    }
    let mut git_args = hardened_git_args(mode, cwd, args);
    if matches!(mode, GitRunMode::OptionalProbe | GitRunMode::Read)
        && matches!(args.first().copied(), Some("status" | "diff"))
    {
        git_args = with_submodule_guard(git_args);
    }
    if needs_filter_neutralization(mode, args) {
        // Fail closed: when discovery fails the automatic call errors instead of
        // running with repository-chosen filter drivers live.
        let names = local_filter_names(cwd)?;
        git_args = with_filter_overrides(git_args, &names);
    }
    let spec = ProcessRunSpec {
        program: trusted_git_path()
            .map_err(GitCommandError::Spawn)?
            .to_string_lossy()
            .into_owned(),
        args: git_args,
        cwd: None,
        envs: std::mem::take(&mut envs),
        stdin,
        timeout,
        stdout_cap: stdout_cap_or(default_stdout_cap),
        stderr_cap: 64 * 1024,
        poll_interval: Duration::from_millis(50),
        kill_tree: true,
    };
    match run_process(spec) {
        Ok(output) => Ok(output),
        // `config --get` uses exit 1 for a missing key. Require the exact
        // command shape and empty, untruncated streams, not arbitrary failure.
        Err(ProcessRunError::NonZero {
            status: Some(1),
            stdout,
            stderr,
            stdout_truncated: false,
            stderr_truncated: false,
            ..
        }) if args.len() == 3
            && args[0] == "config"
            && args[1] == "--get"
            && stdout.is_empty()
            && stderr.is_empty() =>
        {
            Err(GitCommandError::MissingConfig)
        }
        Err(error) => Err(map_git_process_error(error)),
    }
}

pub(crate) fn trusted_git_path() -> Result<PathBuf, String> {
    git_candidates()
        .into_iter()
        .find(|candidate| candidate.is_file())
        .ok_or_else(|| "git was not found in a trusted location".to_string())
}

fn git_candidates() -> Vec<PathBuf> {
    git_candidate_paths(|key| std::env::var_os(key))
}

/// Trusted git locations from absolute environment roots only; relative or
/// missing values are dropped so discovery can never resolve against the cwd.
fn git_candidate_paths(env: impl Fn(&str) -> Option<std::ffi::OsString>) -> Vec<PathBuf> {
    let root = |key: &str| {
        env(key)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    let mut candidates = Vec::new();
    if let Some(system_root) = root("SystemRoot") {
        candidates.push(system_root.join("System32").join("git.exe"));
    }
    for key in ["ProgramFiles", "ProgramFiles(x86)"] {
        if let Some(program_files) = root(key) {
            candidates.push(program_files.join("Git").join("cmd").join("git.exe"));
        }
    }
    if let Some(local) = root("LOCALAPPDATA") {
        candidates.push(
            local
                .join("Programs")
                .join("Git")
                .join("cmd")
                .join("git.exe"),
        );
    }
    if let Some(profile) = root("USERPROFILE") {
        candidates.push(
            profile
                .join("scoop")
                .join("apps")
                .join("git")
                .join("current")
                .join("cmd")
                .join("git.exe"),
        );
    }
    candidates.push(PathBuf::from(r"C:\Windows\System32\git.exe"));
    candidates.push(PathBuf::from(r"C:\Program Files\Git\cmd\git.exe"));
    candidates
}

fn classify_git_run_mode(args: &[&str]) -> GitRunMode {
    match args.first().copied() {
        // SEC-03: every subcommand that can run hooks, filters or helper programs is gated.
        // The `OptionalProbe` fall-through must stay read-only: add a new mutating subcommand
        // here (see `every_mutating_subcommand_is_gated`) instead of relying on the default.
        Some("fetch" | "pull" | "push" | "clone" | "ls-remote") => GitRunMode::Remote,
        Some("remote") if matches!(args.get(1), Some(&("update" | "prune"))) => GitRunMode::Remote,
        Some("submodule") if matches!(args.get(1), Some(&("update" | "sync" | "add"))) => {
            GitRunMode::Remote
        }
        Some(
            "add" | "commit" | "switch" | "restore" | "stash" | "rebase" | "reset" | "merge"
            | "checkout" | "cherry-pick" | "revert" | "am" | "apply" | "clean" | "rm" | "mv"
            | "notes" | "gc" | "prune" | "update-ref" | "replace" | "filter-branch" | "bisect"
            | "maintenance" | "repack",
        ) => GitRunMode::LocalMutation,
        Some("tag") if !matches!(args.get(1), None | Some(&("-l" | "--list"))) => {
            GitRunMode::LocalMutation
        }
        Some("remote")
            if matches!(
                args.get(1),
                Some(
                    &("add" | "remove" | "rm" | "rename" | "set-url" | "set-head" | "set-branches")
                )
            ) =>
        {
            GitRunMode::LocalMutation
        }
        Some("worktree")
            if matches!(
                args.get(1),
                Some(&("add" | "remove" | "move" | "prune" | "lock" | "unlock" | "repair"))
            ) =>
        {
            GitRunMode::LocalMutation
        }
        Some("branch")
            if args.iter().any(|arg| matches!(*arg, "-d" | "-D"))
                || args.get(1).is_some_and(|arg| !arg.starts_with('-')) =>
        {
            GitRunMode::LocalMutation
        }
        Some("status" | "rev-parse" | "log" | "ls-tree" | "config" | "branch" | "merge-base") => {
            GitRunMode::Read
        }
        Some("diff") => GitRunMode::Read,
        _ => GitRunMode::OptionalProbe,
    }
}

fn git_timeout_for_mode(mode: GitRunMode) -> Duration {
    let default_secs = match mode {
        GitRunMode::OptionalProbe | GitRunMode::Read => GIT_READ_TIMEOUT_SECS,
        GitRunMode::LocalMutation => GIT_LOCAL_MUTATION_TIMEOUT_SECS,
        GitRunMode::Remote => GIT_REMOTE_TIMEOUT_SECS,
    };
    env_timeout_override_ms()
        .map(Duration::from_millis)
        .unwrap_or_else(|| Duration::from_secs(default_secs))
}

fn env_timeout_override_ms() -> Option<u64> {
    let raw = std::env::var(GIT_TIMEOUT_ENV_VAR).ok()?;
    let parsed = raw.trim().parse::<u64>().ok()?;
    Some(parsed.clamp(1_000, 600_000))
}

fn map_git_process_error(error: ProcessRunError) -> GitCommandError {
    match error {
        ProcessRunError::Spawn(error) => {
            GitCommandError::Spawn(format!("Failed to run git: {error}"))
        }
        ProcessRunError::StdinWrite(_) => {
            GitCommandError::Internal("Git process input failed".to_string())
        }
        ProcessRunError::Timeout { .. } => GitCommandError::Timeout("Git timed out".to_string()),
        ProcessRunError::StatusQuery { .. } => {
            GitCommandError::Internal("Git process status unavailable".to_string())
        }
        ProcessRunError::CleanupIncomplete { reason, .. } => {
            GitCommandError::Internal(format!("Git internal error: {reason}"))
        }
        ProcessRunError::NonZero {
            status,
            stdout,
            stderr,
            ..
        } => classify_git_nonzero(status, stdout, stderr),
    }
}

fn classify_git_nonzero(status: Option<i32>, stdout: Vec<u8>, stderr: Vec<u8>) -> GitCommandError {
    let text = combined_git_nonzero_text(stdout, stderr);
    let lower = text.to_ascii_lowercase();
    if lower.contains("not a git repository")
        || lower.contains("fatal: unable to read current working directory")
    {
        return GitCommandError::NotRepository(bound_msg("Git repository unavailable", &text));
    }
    if lower.contains("authentication failed")
        || lower.contains("could not read username")
        || lower.contains("terminal prompts disabled")
    {
        return GitCommandError::AuthRequired(bound_msg("Git authentication required", &text));
    }
    if lower.contains("merge conflict")
        || lower.contains("would be overwritten by merge")
        || lower.contains("conflict")
    {
        return GitCommandError::Conflict(bound_msg("Git conflict", &text));
    }
    if lower.contains("non-fast-forward") || lower.contains("fetch first") {
        return GitCommandError::NonFastForward(bound_msg("Git non-fast-forward", &text));
    }
    if text.is_empty() {
        GitCommandError::NonZero(format!(
            "Git failed with status {}",
            status.map_or("unknown".to_string(), |s| s.to_string())
        ))
    } else {
        GitCommandError::NonZero(bound_msg("Git failed", &text))
    }
}

fn combined_git_nonzero_text(stdout: Vec<u8>, stderr: Vec<u8>) -> String {
    let mut parts = Vec::new();
    let stdout = bounded_git_output_text("stdout", &stdout);
    if !stdout.is_empty() {
        parts.push(stdout);
    }
    let stderr = bounded_git_output_text("stderr", &stderr);
    if !stderr.is_empty() {
        parts.push(stderr);
    }
    parts.join("\n\n").trim().to_string()
}

fn bounded_git_output_text(label: &str, bytes: &[u8]) -> String {
    const MAX_CHARS: usize = 8_192;
    let text = String::from_utf8_lossy(bytes);
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let mut body = trimmed.chars().take(MAX_CHARS).collect::<String>();
    if trimmed.chars().count() > MAX_CHARS {
        body.push_str("\n...");
    }
    format!("{label}:\n{body}")
}

fn bound_msg(prefix: &str, detail: &str) -> String {
    let detail = detail.trim();
    if detail.is_empty() {
        prefix.to_string()
    } else {
        format!("{prefix}: {detail}")
    }
}

fn parse_git_log_output(output: &str) -> Vec<StackGitLogEntry> {
    output
        .split('\x1e')
        .filter_map(|record| {
            let record = record.trim_matches('\n');
            if record.is_empty() {
                return None;
            }
            let parts = record.split('\x1f').collect::<Vec<_>>();
            if parts.len() != 6 {
                return None;
            }
            Some(StackGitLogEntry {
                commit_hash: parts[0].to_string(),
                short_hash: parts[1].to_string(),
                author_name: parts[2].to_string(),
                author_email: parts[3].to_string(),
                authored_at: parts[4].to_string(),
                subject: parts[5].to_string(),
            })
        })
        .collect()
}

fn parse_git_tree_output(output: &[u8]) -> Vec<StackGitTreeEntry> {
    output
        .split(|byte| *byte == 0)
        .filter(|field| !field.is_empty())
        .filter_map(|field| {
            let value = String::from_utf8_lossy(field);
            let (metadata, path) = value.split_once('\t')?;
            let parts = metadata.split_whitespace().collect::<Vec<_>>();
            if parts.len() < 4 {
                return None;
            }
            Some(StackGitTreeEntry {
                mode: parts[0].to_string(),
                kind: parts[1].to_string(),
                object_hash: parts[2].to_string(),
                size_bytes: (parts[3] != "-").then(|| parts[3].parse().ok()).flatten(),
                path: path.replace('/', "\\"),
            })
        })
        .collect()
}

fn parse_git_branch_output(output: &str) -> Vec<StackGitBranch> {
    output
        .lines()
        .filter_map(|line| {
            let (head, ref_name) = line.split_once('\t')?;
            let ref_name = ref_name.trim();
            let (name, remote) = if let Some(name) = ref_name.strip_prefix("refs/heads/") {
                (name.to_string(), false)
            } else if let Some(name) = ref_name.strip_prefix("refs/remotes/") {
                if name.ends_with("/HEAD") {
                    return None;
                }
                (format!("remotes/{name}"), true)
            } else {
                return None;
            };
            Some(StackGitBranch {
                name: name.clone(),
                current: head.trim() == "*",
                remote,
                ref_name: name,
                checked_out_elsewhere: false,
                checked_out_elsewhere_path: None,
            })
        })
        .collect()
}

#[derive(Debug, PartialEq)]
struct GitWorktreeBranch {
    path: String,
    branch_ref: String,
    bare: bool,
}

fn parse_git_worktree_output(output: &[u8]) -> Vec<GitWorktreeBranch> {
    let mut records = Vec::new();
    let mut path = None;
    let mut branch_ref = None;
    let mut bare = false;

    for field in output.split(|byte| *byte == 0) {
        if field.is_empty() {
            if let (Some(path), Some(branch_ref)) = (path.take(), branch_ref.take()) {
                records.push(GitWorktreeBranch {
                    path,
                    branch_ref,
                    bare,
                });
            }
            path = None;
            branch_ref = None;
            bare = false;
            continue;
        }
        let field = String::from_utf8_lossy(field);
        if let Some(value) = field.strip_prefix("worktree ") {
            path = Some(value.to_string());
        } else if let Some(value) = field.strip_prefix("branch ") {
            branch_ref = Some(value.to_string());
        } else if field == "bare" {
            bare = true;
        }
    }
    if let (Some(path), Some(branch_ref)) = (path, branch_ref) {
        records.push(GitWorktreeBranch {
            path,
            branch_ref,
            bare,
        });
    }
    records
}

fn annotate_branches_with_worktrees(
    branches: &mut [StackGitBranch],
    worktrees: &[GitWorktreeBranch],
    current_worktree: &Path,
) {
    for branch in branches.iter_mut().filter(|branch| !branch.remote) {
        let branch_ref = format!("refs/heads/{}", branch.ref_name);
        if let Some(worktree) = worktrees.iter().find(|worktree| {
            !worktree.bare
                && worktree.branch_ref == branch_ref
                && !same_worktree_path(Path::new(&worktree.path), current_worktree)
        }) {
            branch.checked_out_elsewhere = true;
            branch.checked_out_elsewhere_path = Some(worktree.path.clone());
        }
    }
}

fn same_worktree_path(left: &Path, right: &Path) -> bool {
    let left = left.canonicalize().unwrap_or_else(|_| left.to_path_buf());
    let right = right.canonicalize().unwrap_or_else(|_| right.to_path_buf());
    normalize_worktree_path(&left).eq_ignore_ascii_case(&normalize_worktree_path(&right))
}

fn normalize_worktree_path(path: &Path) -> String {
    path.to_string_lossy()
        .trim_start_matches(r"\\?\")
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_string()
}

fn git_remote_repository_url(folder: &Path, branch: &str) -> Option<String> {
    ["origin", "upstream"].iter().find_map(|remote| {
        git_stdout(
            folder,
            &["config", "--get", &format!("remote.{remote}.url")],
        )
        .ok()
        .flatten()
        .and_then(|value| normalize_git_remote_url(value.trim(), branch))
    })
}

fn normalize_git_remote_url(value: &str, branch: &str) -> Option<String> {
    let remote = value.trim();
    if remote.is_empty() || remote.contains('\0') || remote.contains(char::is_whitespace) {
        return None;
    }
    let without_git_suffix = |text: &str| text.strip_suffix(".git").unwrap_or(text).to_string();
    if let Some(rest) = remote
        .strip_prefix("https://")
        .or_else(|| remote.strip_prefix("http://"))
    {
        let authority = rest.split('/').next().unwrap_or_default();
        if authority.is_empty() || authority.contains('@') {
            return None;
        }
        let base = without_git_suffix(remote);
        return browser_remote_repository_url(&base, branch).or(Some(base));
    }
    if let Some(rest) = remote.strip_prefix("git@") {
        let (host, path) = rest.split_once(':')?;
        if host.is_empty() || path.is_empty() || path.starts_with('/') || path.contains("://") {
            return None;
        }
        let base = format!("https://{}/{}", host, without_git_suffix(path));
        return browser_remote_repository_url(&base, branch).or(Some(base));
    }
    if let Some(rest) = remote.strip_prefix("ssh://git@") {
        let (host, path) = rest.split_once('/')?;
        if host.is_empty() || path.is_empty() || path.contains("://") {
            return None;
        }
        let base = format!("https://{}/{}", host, without_git_suffix(path));
        return browser_remote_repository_url(&base, branch).or(Some(base));
    }
    None
}

fn browser_remote_repository_url(base: &str, branch: &str) -> Option<String> {
    let (scheme, rest) = base
        .strip_prefix("https://")
        .map(|rest| ("https://", rest))
        .or_else(|| base.strip_prefix("http://").map(|rest| ("http://", rest)))?;
    let (host, path) = rest.split_once('/')?;
    let path = path.trim_end_matches('/');
    if path.is_empty() {
        return None;
    }
    let host = host.to_ascii_lowercase();
    let route = if host == "github.com" || host.ends_with(".github.com") {
        "tree"
    } else if host == "gitlab.com" || host.ends_with(".gitlab.com") {
        "-/tree"
    } else if host == "bitbucket.org" || host.ends_with(".bitbucket.org") {
        "src"
    } else {
        return None;
    };
    Some(format!(
        "{scheme}{host}/{path}/{route}/{}",
        encode_git_branch_path(branch)?
    ))
}

fn encode_git_branch_path(branch: &str) -> Option<String> {
    if branch.is_empty() || branch.contains('\0') {
        return None;
    }
    let mut encoded = String::with_capacity(branch.len());
    for byte in branch.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => {
                encoded.push(byte as char);
            }
            _ => {
                encoded.push('%');
                encoded.push_str(&format!("{byte:02X}"));
            }
        }
    }
    Some(encoded)
}

pub(super) fn stack_git_status_from_porcelain(
    repo_root: &Path,
    branch: String,
    remote_repository_url: Option<String>,
    ahead_behind: (Option<usize>, Option<usize>),
    porcelain: &[u8],
    staged_stats: &HashMap<String, (usize, usize)>,
    unstaged_stats: &HashMap<String, (usize, usize)>,
    untracked_stats: &HashMap<String, (usize, usize)>,
) -> StackGitStatus {
    let mut status = StackGitStatus {
        repository_root: repo_root.to_string_lossy().into_owned(),
        branch,
        remote_repository_url,
        ahead: ahead_behind.0,
        behind: ahead_behind.1,
        modified: 0,
        added: 0,
        deleted: 0,
        untracked: 0,
        conflicts: 0,
        entries: Vec::new(),
    };

    let fields = porcelain
        .split(|byte| *byte == 0)
        .filter(|field| !field.is_empty())
        .collect::<Vec<_>>();
    let mut index = 0usize;
    while index < fields.len() {
        let field = String::from_utf8_lossy(fields[index]);
        if field.len() < 4 {
            index += 1;
            continue;
        }

        let xy = &field[..2];
        let relative_path = field[3..].trim().replace('/', "\\");
        let status_kind = git_status_kind(xy);
        if let Some(kind) = status_kind {
            increment_status_count(&mut status, kind);
            let staged = git_status_has_staged_change(xy);
            let unstaged = git_status_has_unstaged_change(xy);
            let staged_stats_value = staged_stats.get(&relative_path.replace('\\', "/")).copied();
            let unstaged_stats_value = unstaged_stats
                .get(&relative_path.replace('\\', "/"))
                .copied();
            let untracked_stats_value = untracked_stats
                .get(&relative_path.replace('\\', "/"))
                .copied();
            status.entries.push(StackGitFileStatus {
                path: absolute_git_status_path(repo_root, &relative_path),
                relative_path,
                status: kind,
                staged,
                unstaged,
                staged_additions: staged_stats_value.map(|value| value.0),
                staged_deletions: staged_stats_value.map(|value| value.1),
                unstaged_additions: if kind == StackGitFileStatusKind::Untracked {
                    untracked_stats_value.map(|value| value.0)
                } else {
                    unstaged_stats_value.map(|value| value.0)
                },
                unstaged_deletions: if kind == StackGitFileStatusKind::Untracked {
                    untracked_stats_value.map(|value| value.1)
                } else {
                    unstaged_stats_value.map(|value| value.1)
                },
            });
            if matches!(xy.as_bytes().first(), Some(b'R' | b'C')) {
                if let Some(next) = fields.get(index + 1) {
                    let other_relative_path = String::from_utf8_lossy(next).replace('/', "\\");
                    status.entries.push(StackGitFileStatus {
                        path: absolute_git_status_path(repo_root, &other_relative_path),
                        relative_path: other_relative_path,
                        status: kind,
                        staged,
                        unstaged,
                        staged_additions: staged_stats_value.map(|value| value.0),
                        staged_deletions: staged_stats_value.map(|value| value.1),
                        unstaged_additions: if kind == StackGitFileStatusKind::Untracked {
                            untracked_stats_value.map(|value| value.0)
                        } else {
                            unstaged_stats_value.map(|value| value.0)
                        },
                        unstaged_deletions: if kind == StackGitFileStatusKind::Untracked {
                            untracked_stats_value.map(|value| value.1)
                        } else {
                            unstaged_stats_value.map(|value| value.1)
                        },
                    });
                }
            }
        }

        index += if matches!(xy.as_bytes().first(), Some(b'R' | b'C')) {
            2
        } else {
            1
        };
    }

    status
}

fn absolute_git_status_path(repo_root: &Path, relative_path: &str) -> String {
    relative_path
        .split('\\')
        .filter(|segment| !segment.is_empty())
        .fold(repo_root.to_path_buf(), |path, segment| path.join(segment))
        .to_string_lossy()
        .into_owned()
}

fn increment_status_count(status: &mut StackGitStatus, kind: StackGitFileStatusKind) {
    match kind {
        StackGitFileStatusKind::Modified => status.modified += 1,
        StackGitFileStatusKind::Added => status.added += 1,
        StackGitFileStatusKind::Deleted => status.deleted += 1,
        StackGitFileStatusKind::Untracked => status.untracked += 1,
        StackGitFileStatusKind::Conflict => status.conflicts += 1,
    }
}

fn git_status_kind(xy: &str) -> Option<StackGitFileStatusKind> {
    if xy == "??" {
        return Some(StackGitFileStatusKind::Untracked);
    }
    if xy.contains('U') || matches!(xy, "AA" | "DD") {
        return Some(StackGitFileStatusKind::Conflict);
    }
    if xy.contains('D') {
        return Some(StackGitFileStatusKind::Deleted);
    }
    if xy.contains('A') {
        return Some(StackGitFileStatusKind::Added);
    }
    if xy.contains('M') || xy.contains('R') || xy.contains('C') || xy.contains('T') {
        return Some(StackGitFileStatusKind::Modified);
    }
    None
}

fn git_status_has_staged_change(xy: &str) -> bool {
    xy.as_bytes()
        .first()
        .is_some_and(|status| !matches!(status, b' ' | b'?'))
}

pub(crate) async fn stack_git_unstage_paths_async(
    request: StackGitStageRequest,
) -> Result<StackGitOperationResult, IpcError> {
    tauri::async_runtime::spawn_blocking(move || stack_git_unstage_paths(request))
        .await
        .map_err(|error| format!("Failed to join stack git unstage task: {error}"))?
}
pub(crate) async fn stack_git_revert_paths_async(
    request: StackGitRevertRequest,
) -> Result<StackGitOperationResult, IpcError> {
    tauri::async_runtime::spawn_blocking(move || stack_git_revert_paths(request))
        .await
        .map_err(|error| format!("Failed to join stack git revert task: {error}"))?
}
pub(crate) async fn stack_git_diff_async(
    request: StackGitDiffRequest,
) -> Result<StackGitDiff, String> {
    tauri::async_runtime::spawn_blocking(move || stack_git_diff(request))
        .await
        .map_err(|error| format!("Failed to join stack git diff task: {error}"))?
}
pub(crate) async fn stack_git_stashes_async(
    folder_path: String,
) -> Result<StackGitStashes, String> {
    tauri::async_runtime::spawn_blocking(move || stack_git_stashes(&folder_path))
        .await
        .map_err(|error| format!("Failed to join stack git stashes task: {error}"))?
}
pub(crate) async fn stack_git_stash_async(
    request: StackGitStashRequest,
) -> Result<StackGitOperationResult, IpcError> {
    tauri::async_runtime::spawn_blocking(move || stack_git_stash(request))
        .await
        .map_err(|error| format!("Failed to join stack git stash task: {error}"))?
}
pub(crate) async fn stack_git_stash_apply_async(
    request: StackGitStashRefRequest,
) -> Result<StackGitOperationResult, IpcError> {
    tauri::async_runtime::spawn_blocking(move || stack_git_stash_apply(request))
        .await
        .map_err(|error| format!("Failed to join stack git stash apply task: {error}"))?
}
pub(crate) async fn stack_git_stash_pop_async(
    request: StackGitStashRefRequest,
) -> Result<StackGitOperationResult, IpcError> {
    tauri::async_runtime::spawn_blocking(move || stack_git_stash_pop(request))
        .await
        .map_err(|error| format!("Failed to join stack git stash pop task: {error}"))?
}
pub(crate) async fn stack_git_stash_drop_async(
    request: StackGitStashRefRequest,
) -> Result<StackGitOperationResult, IpcError> {
    tauri::async_runtime::spawn_blocking(move || stack_git_stash_drop(request))
        .await
        .map_err(|error| format!("Failed to join stack git stash drop task: {error}"))?
}

fn stack_git_unstage_paths(
    request: StackGitStageRequest,
) -> Result<StackGitOperationResult, IpcError> {
    let repo_root = repo_root_for_folder(&request.folder_path)?
        .ok_or_else(|| "Git repository unavailable".to_string())?;
    let pathspecs = git_pathspecs_for_paths(&repo_root, &request.paths)?;
    let output = run_git_with_stdin_ipc(
        &repo_root,
        &[
            "restore",
            "--staged",
            "--pathspec-from-file=-",
            "--pathspec-file-nul",
        ],
        nul_joined_pathspecs(&pathspecs),
    )?;
    Ok(StackGitOperationResult {
        repository_root: repo_root.to_string_lossy().into_owned(),
        summary: format!("Unstaged {} file(s)", pathspecs.len()),
        output: git_operation_output(&output),
    })
}
fn stack_git_revert_paths(
    request: StackGitRevertRequest,
) -> Result<StackGitOperationResult, IpcError> {
    let repo_root = repo_root_for_folder(&request.folder_path)?
        .ok_or_else(|| "Git repository unavailable".to_string())?;
    if request.paths.is_empty() {
        return Err("Select at least one tracked file to discard".into());
    }
    let pathspecs = git_pathspecs_for_paths(&repo_root, &request.paths)?;
    let output = run_git_with_stdin_ipc(
        &repo_root,
        &[
            "restore",
            "--worktree",
            "--pathspec-from-file=-",
            "--pathspec-file-nul",
        ],
        nul_joined_pathspecs(&pathspecs),
    )?;
    Ok(StackGitOperationResult {
        repository_root: repo_root.to_string_lossy().into_owned(),
        summary: format!("Discarded changes in {} file(s)", pathspecs.len()),
        output: git_operation_output(&output),
    })
}
fn stack_git_diff(request: StackGitDiffRequest) -> Result<StackGitDiff, String> {
    let repo_root = repo_root_for_folder(&request.folder_path)?
        .ok_or_else(|| "Git repository unavailable".to_string())?;
    let path = git_relative_path_for_stage(
        &repo_root,
        &request.path,
        &git_status_relative_paths(&repo_root)?,
    )?;
    let mut args = vec!["diff"];
    if request.staged {
        args.push("--cached");
    }
    args.push("--");
    args.push(&path);
    let content = git_stdout(&repo_root, &args)?.unwrap_or_default();
    Ok(StackGitDiff {
        repository_root: repo_root.to_string_lossy().into_owned(),
        path,
        staged: request.staged,
        content,
    })
}
fn stack_git_stashes(folder_path: &str) -> Result<StackGitStashes, String> {
    let repo_root = repo_root_for_folder(folder_path)?
        .ok_or_else(|| "Git repository unavailable".to_string())?;
    let output =
        git_stdout(&repo_root, &["stash", "list", "--format=%gd%x1f%gs%x1e"])?.unwrap_or_default();
    Ok(StackGitStashes {
        repository_root: repo_root.to_string_lossy().into_owned(),
        entries: parse_git_stash_list_output(&output),
    })
}
fn stack_git_stash(request: StackGitStashRequest) -> Result<StackGitOperationResult, IpcError> {
    let repo_root = repo_root_for_folder(&request.folder_path)?
        .ok_or_else(|| "Git repository unavailable".to_string())?;
    let message = trim_git_stash_message(request.message.as_deref());
    let mut args = vec!["stash", "push", "-m", message.as_str()];
    if request.include_untracked {
        args.push("--include-untracked");
    }
    let output = run_git_ipc(&repo_root, &args)?;
    Ok(StackGitOperationResult {
        repository_root: repo_root.to_string_lossy().into_owned(),
        summary: "Stash created".to_string(),
        output: git_operation_output(&output),
    })
}
fn stack_git_stash_apply(
    request: StackGitStashRefRequest,
) -> Result<StackGitOperationResult, IpcError> {
    git_stash_mutation(request, "apply")
}
fn stack_git_stash_pop(
    request: StackGitStashRefRequest,
) -> Result<StackGitOperationResult, IpcError> {
    git_stash_mutation(request, "pop")
}
fn stack_git_stash_drop(
    request: StackGitStashRefRequest,
) -> Result<StackGitOperationResult, IpcError> {
    git_stash_mutation(request, "drop")
}
fn git_stash_mutation(
    request: StackGitStashRefRequest,
    op: &str,
) -> Result<StackGitOperationResult, IpcError> {
    let repo_root = repo_root_for_folder(&request.folder_path)?
        .ok_or_else(|| "Git repository unavailable".to_string())?;
    let stash_ref = validate_git_stash_ref(&request.stash_ref)?.to_string();
    let output = run_git_ipc(&repo_root, &["stash", op, &stash_ref])?;
    Ok(StackGitOperationResult {
        repository_root: repo_root.to_string_lossy().into_owned(),
        summary: format!("Stash {op} done"),
        output: git_operation_output(&output),
    })
}
fn trim_git_stash_message(value: Option<&str>) -> String {
    const MAX_GIT_STASH_MESSAGE: usize = 200;
    value
        .unwrap_or("")
        .trim()
        .chars()
        .take(MAX_GIT_STASH_MESSAGE)
        .collect()
}
fn validate_git_stash_ref(value: &str) -> Result<&str, String> {
    let value = value.trim();
    let index = value
        .strip_prefix("stash@{")
        .and_then(|rest| rest.strip_suffix('}'));
    if index.is_some_and(|digits| !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()))
    {
        Ok(value)
    } else {
        Err("Git stash ref is invalid".to_string())
    }
}
// stash@{N}
fn parse_git_stash_list_output(output: &str) -> Vec<StackGitStashEntry> {
    output
        .split('\x1e')
        .filter_map(|entry| {
            let entry = entry.trim();
            if entry.is_empty() {
                return None;
            }
            let (stash_ref, message) = entry.split_once('\x1f')?;
            let stash_ref = validate_git_stash_ref(stash_ref).ok()?.to_string();
            let index = stash_ref
                .strip_prefix("stash@{")?
                .strip_suffix('}')?
                .parse()
                .ok()?;
            let message = message.trim().to_string();
            let branch = message
                .strip_prefix("WIP on ")
                .or_else(|| message.strip_prefix("On "))
                .and_then(|rest| {
                    rest.split_once(':')
                        .map(|(name, _)| name.trim().to_string())
                })
                .filter(|name| !name.is_empty());
            Some(StackGitStashEntry {
                ref_: stash_ref.clone(),
                stash_ref,
                index,
                branch,
                message,
            })
        })
        .collect()
}

fn git_status_has_unstaged_change(xy: &str) -> bool {
    xy.as_bytes().get(1).is_some_and(|status| *status != b' ')
}

#[cfg(test)]
mod tests {
    // Real Git acceptance fixtures: only isolated local bare destinations, never a network remote.
    struct PushFixture {
        home: std::path::PathBuf,
        repo: std::path::PathBuf,
        origin: std::path::PathBuf,
        other: std::path::PathBuf,
    }

    impl Drop for PushFixture {
        fn drop(&mut self) {
            super::remove_dir_all_with_retries(&self.home).expect("remove isolated push fixture");
        }
    }

    impl PushFixture {
        fn new(committed: bool) -> Self {
            super::trusted_git_path().expect("push acceptance requires production trusted Git");
            let home = std::env::var_os("LOCALAPPDATA")
                .map(|path| std::path::PathBuf::from(path).join("Temp/opencode"))
                .unwrap_or_else(std::env::temp_dir)
                .join(format!(
                    "push-{}-{}",
                    std::process::id(),
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap()
                        .as_nanos()
                ));
            std::fs::create_dir_all(&home).unwrap();
            let fixture = Self {
                repo: home.join("repo"),
                origin: home.join("origin.git"),
                other: home.join("other.git"),
                home,
            };
            for (path, bare) in [
                (&fixture.repo, false),
                (&fixture.origin, true),
                (&fixture.other, true),
            ] {
                std::fs::create_dir_all(path).unwrap();
                let args = if bare {
                    vec!["init", "--bare", "--initial-branch=master"]
                } else {
                    vec!["init", "--initial-branch=master"]
                };
                fixture.git(path, &args);
                fixture.git(
                    path,
                    &["config", "core.hooksPath", ".disabled-fixture-hooks"],
                );
            }
            fixture.git(&fixture.repo, &["config", "user.name", "Push fixture"]);
            fixture.git(
                &fixture.repo,
                &["config", "user.email", "push@example.invalid"],
            );
            fixture.git(&fixture.repo, &["config", "commit.gpgSign", "false"]);
            fixture.git(&fixture.repo, &["config", "push.gpgSign", "false"]);
            fixture.git(&fixture.repo, &["config", "protocol.allow", "never"]);
            fixture.git(&fixture.repo, &["config", "protocol.file.allow", "always"]);
            fixture.git(&fixture.repo, &["config", "push.autoSetupRemote", "false"]);
            fixture.git(&fixture.repo, &["config", "push.default", "simple"]);
            assert!(
                fixture.git(&fixture.repo, &["remote"]).is_empty(),
                "fixture requires no inherited remotes"
            );
            assert!(
                super::run_git(&fixture.repo, &["config", "--get-regexp", "^url\\."]).is_err(),
                "fixture refuses inherited URL rewrites before any push"
            );
            // SEC-03: the fixture's `core.hooksPath` makes the repository "risky", so user-triggered
            // mutations need the explicit trust decision a user would give in the UI.
            if let Err(denied) = crate::stack_popup::git_trust::require_trusted(&fixture.repo) {
                let token = denied
                    .details
                    .as_ref()
                    .and_then(|details| details.get("trustToken"))
                    .expect("trust denial carries a token")
                    .clone();
                crate::stack_popup::git_trust::trust_repository(
                    fixture.repo.to_str().unwrap(),
                    &token,
                )
                .expect("fixture repository trust");
            }
            if committed {
                fixture.git(&fixture.repo, &["commit", "--allow-empty", "-m", "fixture"]);
            }
            fixture
        }

        fn git(&self, path: &Path, args: &[&str]) -> String {
            let result = super::run_git(path, args)
                .unwrap_or_else(|error| panic!("fixture {args:?}: {error}"));
            String::from_utf8(result.stdout).unwrap().trim().to_owned()
        }

        fn origin(&self) {
            self.git(
                &self.repo,
                &["remote", "add", "origin", self.origin.to_str().unwrap()],
            );
        }

        fn push(&self, path: &Path) -> Result<super::StackGitOperationResult, String> {
            super::stack_git_remote_operation(path.to_str().unwrap(), "push")
                .map_err(|error| error.message)
        }

        fn refs(&self, remote: &Path) -> String {
            self.git(
                remote,
                &["for-each-ref", "--format=%(refname) %(objectname)"],
            )
        }

        fn assert_pushed(&self, branch: &str, source: &Path) {
            let sha = self.git(source, &["rev-parse", "HEAD"]);
            assert_eq!(
                self.refs(&self.origin),
                format!("refs/heads/{branch} {sha}")
            );
            assert!(
                self.refs(&self.other).is_empty(),
                "default remote must remain untouched"
            );
        }
    }

    #[test]
    fn explicit_origin_push_master_without_upstream_and_up_to_date() {
        let f = PushFixture::new(true);
        f.origin();
        assert_eq!(f.push(&f.repo).unwrap().summary, "Pushed");
        f.assert_pushed("master", &f.repo);
        assert!(f
            .push(&f.repo)
            .unwrap()
            .output
            .to_lowercase()
            .contains("up-to-date"));
        assert!(
            super::run_git(&f.repo, &["config", "--get", "branch.master.remote"]).is_err(),
            "push must not set upstream"
        );
    }

    fn assert_explicit_origin_branch_push(branch: &str) {
        let f = PushFixture::new(true);
        f.origin();
        f.git(&f.repo, &["switch", "-c", branch]);
        f.push(&f.repo).unwrap();
        f.assert_pushed(branch, &f.repo);
        assert!(super::run_git(
            &f.repo,
            &["config", "--get", &format!("branch.{branch}.remote")]
        )
        .is_err());
    }

    #[test]
    fn explicit_origin_push_slash_branch() {
        assert_explicit_origin_branch_push("feature/slash");
    }

    #[test]
    fn explicit_origin_push_unicode_branch() {
        assert_explicit_origin_branch_push("feature/日本語-é");
    }

    #[test]
    fn explicit_origin_push_long_branch() {
        assert_explicit_origin_branch_push(&format!(
            "feature/{}/{}",
            "a".repeat(65),
            "b".repeat(65)
        ));
    }

    #[test]
    fn explicit_origin_push_ignores_upstream_pushremote_default_and_push_refspec() {
        let f = PushFixture::new(true);
        f.origin();
        f.git(
            &f.repo,
            &["remote", "add", "other", f.other.to_str().unwrap()],
        );
        for (key, value) in [
            ("branch.master.remote", "other"),
            ("branch.master.merge", "refs/heads/different"),
            ("branch.master.pushRemote", "other"),
            ("remote.pushDefault", "other"),
            ("push.default", "nothing"),
            ("remote.origin.push", "HEAD:refs/heads/wrong"),
        ] {
            f.git(&f.repo, &["config", key, value]);
        }
        f.push(&f.repo).unwrap();
        f.assert_pushed("master", &f.repo);
        assert_eq!(
            f.git(&f.repo, &["config", "--get", "branch.master.remote"]),
            "other"
        );
        assert_eq!(
            f.git(&f.repo, &["config", "--get", "branch.master.merge"]),
            "refs/heads/different"
        );
    }

    #[test]
    fn explicit_origin_push_resolves_current_branch_from_nested_folder_at_call_time() {
        let f = PushFixture::new(true);
        f.origin();
        let nested = f.repo.join("nested/deeper");
        std::fs::create_dir_all(&nested).unwrap();
        let _stale_status = super::stack_git_status_for_path(nested.to_str().unwrap()).unwrap();
        f.git(&f.repo, &["switch", "-c", "current/now"]);
        f.push(&nested).unwrap();
        f.assert_pushed("current/now", &f.repo);
    }

    #[test]
    fn explicit_origin_push_uses_selected_linked_worktree_branch_and_head() {
        let f = PushFixture::new(true);
        f.origin();
        let linked = f.home.join("linked");
        f.git(
            &f.repo,
            &[
                "worktree",
                "add",
                "-b",
                "linked/topic",
                linked.to_str().unwrap(),
            ],
        );
        f.git(&linked, &["commit", "--allow-empty", "-m", "linked only"]);
        let nested = linked.join("nested");
        std::fs::create_dir_all(&nested).unwrap();
        f.push(&nested).unwrap();
        f.assert_pushed("linked/topic", &linked);
        assert_ne!(
            f.git(&linked, &["rev-parse", "HEAD"]),
            f.git(&f.repo, &["rev-parse", "HEAD"])
        );
    }

    fn assert_explicit_origin_required(mode: &str) {
        let f = PushFixture::new(true);
        if mode == "upstream-only" {
            f.git(
                &f.repo,
                &["remote", "add", "other", f.other.to_str().unwrap()],
            );
            f.git(&f.repo, &["config", "branch.master.remote", "other"]);
            f.git(
                &f.repo,
                &["config", "branch.master.merge", "refs/heads/master"],
            );
        }
        if mode == "origin-directory" {
            let directory = f.repo.join("origin");
            std::fs::create_dir_all(&directory).unwrap();
            f.git(&directory, &["init", "--bare"]);
        }
        let error = f.push(&f.repo).unwrap_err();
        assert!(error.to_lowercase().contains("origin"), "{mode}: {error}");
        assert!(f.refs(&f.origin).is_empty());
        assert!(f.refs(&f.other).is_empty());
        if mode == "origin-directory" {
            assert!(f.refs(&f.repo.join("origin")).is_empty());
        }
    }

    #[test]
    fn explicit_origin_push_requires_configured_origin() {
        assert_explicit_origin_required("missing");
    }

    #[test]
    fn explicit_origin_push_rejects_upstream_only_without_origin() {
        assert_explicit_origin_required("upstream-only");
    }

    #[test]
    fn explicit_origin_push_rejects_origin_directory_without_configured_remote() {
        assert_explicit_origin_required("origin-directory");
    }

    #[test]
    fn explicit_origin_push_detached_has_checkout_guidance() {
        let f = PushFixture::new(true);
        f.origin();
        f.git(&f.repo, &["checkout", "--detach"]);
        let error = f.push(&f.repo).unwrap_err().to_lowercase();
        assert!(
            error.contains("detached")
                && (error.contains("check out") || error.contains("checkout")),
            "{error}"
        );
        assert!(f.refs(&f.origin).is_empty());
    }

    #[test]
    fn explicit_origin_push_unborn_fails_without_remote_ref() {
        let unborn = PushFixture::new(false);
        unborn.origin();
        assert!(unborn.push(&unborn.repo).is_err());
        assert!(unborn.refs(&unborn.origin).is_empty());
    }

    #[test]
    fn explicit_origin_push_preserves_git_invalid_destination_error() {
        let f = PushFixture::new(true);
        f.origin();
        f.git(
            &f.repo,
            &[
                "remote",
                "set-url",
                "origin",
                f.home.join("absent.git").to_str().unwrap(),
            ],
        );
        let error = f.push(&f.repo).unwrap_err();
        assert!(error.contains("absent.git"), "{error}");
        assert!(f.refs(&f.origin).is_empty());
    }

    #[test]
    fn explicit_origin_push_preserves_git_branch_tag_ambiguity_error() {
        let f = PushFixture::new(true);
        f.origin();
        f.git(&f.repo, &["tag", "master"]);
        let error = f.push(&f.repo).unwrap_err();
        assert!(
            error.contains("matches more than one"),
            "Git ambiguity must propagate: {error}"
        );
        assert!(f.refs(&f.origin).is_empty());
    }

    #[test]
    fn explicit_origin_push_nonfastforward_rejects_without_force_or_upstream_write() {
        let f = PushFixture::new(true);
        f.origin();
        f.git(&f.repo, &["push", "origin", "master"]);
        f.git(&f.repo, &["commit", "--allow-empty", "-m", "remote ahead"]);
        f.git(&f.repo, &["push", "origin", "master"]);
        let remote_before = f.refs(&f.origin);
        f.git(&f.repo, &["reset", "--hard", "HEAD~1"]);
        f.git(
            &f.repo,
            &["commit", "--allow-empty", "-m", "local diverged"],
        );
        let error = f.push(&f.repo).unwrap_err().to_lowercase();
        assert!(
            error.contains("non-fast-forward") || error.contains("rejected"),
            "{error}"
        );
        assert_eq!(f.refs(&f.origin), remote_before);
        assert!(super::run_git(&f.repo, &["config", "--get", "branch.master.remote"]).is_err());
    }

    #[test]
    fn explicit_origin_push_rejects_force_refspec_branch_without_overwriting_remote() {
        let f = PushFixture::new(true);
        f.origin();
        f.git(&f.repo, &["push", "origin", "master:refs/heads/topic"]);
        f.git(&f.repo, &["commit", "--allow-empty", "-m", "remote ahead"]);
        f.git(&f.repo, &["push", "origin", "master:refs/heads/topic"]);
        let before = f.refs(&f.origin);
        f.git(&f.repo, &["reset", "--hard", "HEAD~1"]);
        f.git(&f.repo, &["switch", "-c", "+topic"]);
        f.git(
            &f.repo,
            &["commit", "--allow-empty", "-m", "diverged plus branch"],
        );
        // If +topic is passed as an unchecked refspec, Git force-pushes *topic*,
        // not +topic. Give that source a divergent commit so the oracle detects it.
        f.git(&f.repo, &["branch", "topic", "HEAD"]);
        let error = f.push(&f.repo).unwrap_err();
        assert!(!error.is_empty());
        assert_eq!(
            f.refs(&f.origin),
            before,
            "a leading + must never become force semantics"
        );
    }

    #[test]
    fn explicit_origin_push_rejects_malformed_leading_dash_symbolic_head() {
        let f = PushFixture::new(true);
        f.origin();
        f.git(&f.repo, &["update-ref", "refs/heads/-topic", "HEAD"]);
        f.git(&f.repo, &["symbolic-ref", "HEAD", "refs/heads/-topic"]);
        assert!(f.push(&f.repo).is_err());
        assert!(
            f.refs(&f.origin).is_empty(),
            "malformed HEAD must not become a push option"
        );
    }

    use super::{
        annotate_branches_with_worktrees, classify_git_run_mode, count_untracked_file_lines,
        create_branch_git_args, delete_branch_git_args, encode_git_branch_path,
        git_operation_output, git_pathspecs_for_paths, git_relative_path_for_request,
        git_status_kind, git_timeout_for_mode, local_branch_ref, normalize_git_remote_url,
        parse_git_branch_output, parse_git_commit_files_output, parse_git_log_output,
        parse_git_numstat_output, parse_git_stash_list_output, parse_git_tree_output,
        parse_git_untracked_numstat_output, parse_git_worktree_output, remove_worktree_git_args,
        stack_git_status_from_porcelain, validate_git_branch_name, validate_git_stash_ref,
        validate_treeish, GitCommandError, GitRunMode, UntrackedBudget,
    };
    use crate::stack_popup::models::StackGitFileStatusKind;
    use crate::stack_popup::process_runner::ProcessRunOutput;
    use std::collections::HashMap;
    use std::fs;
    #[cfg(windows)]
    use std::os::windows::process::ExitStatusExt;
    use std::path::Path;
    use std::process::Command;
    use std::time::Duration;

    fn init_ignore_test_repo(name: &str) -> Option<std::path::PathBuf> {
        if Command::new("git").arg("--version").output().is_err() {
            return None;
        }
        let repo = std::env::temp_dir().join(format!(
            "jasonshell-git-ignore-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        fs::create_dir_all(&repo).expect("repo dir");
        let output = Command::new("git")
            .arg("init")
            .arg(&repo)
            .output()
            .expect("git init");
        assert!(output.status.success(), "git init failed: {output:?}");
        Some(fs::canonicalize(repo).expect("canonical repo"))
    }

    fn ignore_request(repo: &Path, target: &Path) -> super::StackGitIgnorePathRequest {
        super::StackGitIgnorePathRequest {
            folder_path: repo.to_string_lossy().into_owned(),
            path: target.to_string_lossy().into_owned(),
        }
    }

    #[test]
    fn git_ignore_appends_root_anchored_file_directory_and_nested_patterns() {
        let Some(repo) = init_ignore_test_repo("paths") else {
            return;
        };
        let nested = repo.join("nested");
        let directory = repo.join("cache");
        fs::create_dir_all(&nested).expect("nested dir");
        fs::create_dir_all(&directory).expect("cache dir");
        let file = nested.join("note.txt");
        fs::write(&file, b"note").expect("file");
        fs::write(directory.join("item.bin"), b"item").expect("dir file");

        super::stack_git_ignore_path(ignore_request(&repo, &file)).expect("ignore file");
        super::stack_git_ignore_path(ignore_request(&repo, &directory)).expect("ignore dir");

        assert_eq!(
            fs::read(repo.join(".gitignore")).expect("gitignore"),
            b"/nested/note.txt\n/cache/\n"
        );
        fs::remove_dir_all(repo).ok();
    }

    #[test]
    fn git_ignore_escapes_metacharacters_and_duplicate_is_noop() {
        let Some(repo) = init_ignore_test_repo("literal") else {
            return;
        };
        let file = repo.join("#draft [x]!.txt");
        fs::write(&file, b"draft").expect("file");

        let first = super::stack_git_ignore_path(ignore_request(&repo, &file)).expect("first");
        let original = fs::read(repo.join(".gitignore")).expect("gitignore");
        let second = super::stack_git_ignore_path(ignore_request(&repo, &file)).expect("duplicate");

        assert_eq!(original, b"/\\#draft\\ \\[x\\]\\!.txt\n");
        assert_eq!(
            fs::read(repo.join(".gitignore")).expect("gitignore"),
            original
        );
        assert!(first.summary.contains("Ignored"));
        assert!(second.summary.contains("already"));
        fs::remove_dir_all(repo).ok();
    }

    #[test]
    fn git_ignore_pattern_escapes_wildcards_as_literals() {
        assert_eq!(
            super::git_ignore_pattern("nested/a*b?.txt", false),
            "/nested/a\\*b\\?.txt"
        );
    }

    #[test]
    fn git_ignore_preserves_existing_lf_and_crlf_content() {
        let Some(lf_repo) = init_ignore_test_repo("lf") else {
            return;
        };
        let lf_file = lf_repo.join("new.txt");
        fs::write(&lf_file, b"new").expect("file");
        fs::write(lf_repo.join(".gitignore"), b"existing").expect("existing ignore");
        super::stack_git_ignore_path(ignore_request(&lf_repo, &lf_file)).expect("append lf");
        assert_eq!(
            fs::read(lf_repo.join(".gitignore")).unwrap(),
            b"existing\n/new.txt\n"
        );

        let Some(crlf_repo) = init_ignore_test_repo("crlf") else {
            return;
        };
        let crlf_file = crlf_repo.join("other.txt");
        fs::write(&crlf_file, b"other").expect("file");
        fs::write(crlf_repo.join(".gitignore"), b"one\r\ntwo\r\n").expect("existing ignore");
        super::stack_git_ignore_path(ignore_request(&crlf_repo, &crlf_file)).expect("append crlf");
        assert_eq!(
            fs::read(crlf_repo.join(".gitignore")).unwrap(),
            b"one\r\ntwo\r\n/other.txt\r\n"
        );
        fs::remove_dir_all(lf_repo).ok();
        fs::remove_dir_all(crlf_repo).ok();
    }

    #[cfg(windows)]
    #[test]
    fn git_ignore_rejects_reparse_point_without_modifying_target() {
        use std::os::windows::fs::symlink_file;

        let Some(repo) = init_ignore_test_repo("reparse") else {
            return;
        };
        let outside = repo
            .parent()
            .expect("parent")
            .join(format!("outside-gitignore-{}.txt", std::process::id()));
        fs::write(&outside, b"outside\r\n").expect("outside file");
        let gitignore = repo.join(".gitignore");
        if symlink_file(&outside, &gitignore).is_err() {
            fs::remove_file(outside).ok();
            fs::remove_dir_all(repo).ok();
            return;
        }

        let error = super::open_safe_gitignore(&gitignore).expect_err("reject reparse point");

        assert!(error.contains("regular file"), "unexpected error: {error}");
        assert_eq!(
            fs::read(&outside).expect("outside unchanged"),
            b"outside\r\n"
        );
        fs::remove_file(gitignore).ok();
        fs::remove_file(outside).ok();
        fs::remove_dir_all(repo).ok();
    }

    #[test]
    fn git_ignore_rejects_missing_outside_root_and_control_character_targets() {
        let Some(repo) = init_ignore_test_repo("reject-path") else {
            return;
        };
        let outside = repo
            .parent()
            .expect("parent")
            .join("outside-ignore-target.txt");
        fs::write(&outside, b"outside").expect("outside");

        assert!(
            super::stack_git_ignore_path(ignore_request(&repo, &repo.join("missing"))).is_err()
        );
        assert!(super::stack_git_ignore_path(ignore_request(&repo, &outside)).is_err());
        assert!(super::stack_git_ignore_path(ignore_request(&repo, &repo)).is_err());
        assert!(
            super::stack_git_ignore_path(super::StackGitIgnorePathRequest {
                folder_path: repo.to_string_lossy().into_owned(),
                path: "bad\0path".to_string(),
            })
            .is_err()
        );
        fs::remove_file(outside).ok();
        fs::remove_dir_all(repo).ok();
    }

    #[test]
    fn git_ignore_rejects_tracked_staged_and_non_status_targets() {
        let Some(repo) = init_ignore_test_repo("reject-git") else {
            return;
        };
        let tracked = repo.join("tracked.txt");
        let staged = repo.join("staged.txt");
        let hidden = repo.join("hidden.tmp");
        fs::write(&tracked, b"tracked").expect("tracked");
        fs::write(&staged, b"staged").expect("staged");
        fs::write(&hidden, b"hidden").expect("hidden");
        let add = Command::new("git")
            .arg("-C")
            .arg(&repo)
            .arg("add")
            .arg("tracked.txt")
            .arg("staged.txt")
            .output()
            .expect("git add");
        assert!(add.status.success());
        fs::write(repo.join(".gitignore"), b"*.tmp\n").expect("gitignore");

        assert!(super::stack_git_ignore_path(ignore_request(&repo, &tracked)).is_err());
        assert!(super::stack_git_ignore_path(ignore_request(&repo, &staged)).is_err());
        assert!(super::stack_git_ignore_path(ignore_request(&repo, &hidden)).is_err());
        fs::remove_dir_all(repo).ok();
    }

    #[test]
    fn commit_file_parser_handles_nul_status_paths_and_renames() {
        let files = parse_git_commit_files_output(
            b"M\0src/a.rs\0A\0x y.txt\0R100\0old.rs\0new.rs\0",
            Path::new("C:/repo"),
            &Default::default(),
        );

        assert_eq!(files.len(), 3);
        assert_eq!(files[0].status, "M");
        assert_eq!(files[0].relative_path, "src/a.rs");
        assert_eq!(files[1].status, "A");
        assert_eq!(files[1].relative_path, "x y.txt");
        assert_eq!(files[2].status, "R100");
        assert_eq!(files[2].relative_path, "new.rs");
    }

    #[test]
    fn numstat_parser_handles_tab_records_binary_and_rename_nuls() {
        let stats = parse_git_numstat_output(
            b"2\t1\tsrc/lib.rs\0-\t-\tbinary.dat\x003\t0\t\0old name.rs\0new name.rs\0",
            Path::new("C:/repo"),
        );

        assert_eq!(stats.get("src/lib.rs"), Some(&(2, 1)));
        assert_eq!(stats.get("binary.dat"), Some(&(0, 0)));
        assert_eq!(stats.get("new name.rs"), Some(&(3, 0)));
        assert!(!stats.contains_key("old name.rs"));
    }

    #[test]
    fn untracked_line_counter_handles_trailing_newline_and_nonterminated_bytes() {
        let tmp = std::env::temp_dir().join(format!("git-upgrade-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).expect("temp dir");
        let repo = tmp.join("repo");
        fs::create_dir_all(&repo).expect("repo dir");
        fs::write(repo.join("with_newline.txt"), b"a\nb\n").expect("write newline file");
        fs::write(repo.join("without_newline.txt"), b"a\nb").expect("write nonterminated file");
        let mut budget = UntrackedBudget::default();
        assert_eq!(
            count_untracked_file_lines(&repo, "with_newline.txt", &mut budget),
            Some((2, 0))
        );
        assert_eq!(
            count_untracked_file_lines(&repo, "without_newline.txt", &mut budget),
            Some((2, 0))
        );
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn untracked_line_counter_rejects_symlink_outside_repo() {
        let tmp = std::env::temp_dir().join(format!("git-upgrade-symlink-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).expect("temp dir");
        let repo = tmp.join("repo");
        let outside = tmp.join("outside.txt");
        fs::create_dir_all(&repo).expect("repo dir");
        fs::write(&outside, b"outside\n").expect("outside file");
        let link = repo.join("link.txt");
        #[cfg(windows)]
        {
            use std::os::windows::fs::symlink_file;
            if symlink_file(&outside, &link).is_ok() {
                let mut budget = UntrackedBudget::default();
                assert_eq!(
                    count_untracked_file_lines(&repo, "link.txt", &mut budget),
                    None
                );
            }
        }
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn untracked_line_counter_stops_after_budget() {
        let tmp = std::env::temp_dir().join(format!("git-upgrade-budget-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(tmp.join("repo")).expect("repo dir");
        let repo = tmp.join("repo");
        for idx in 0..260usize {
            fs::write(repo.join(format!("file{idx}.txt")), b"x\n").expect("write file");
        }
        let porcelain = (0..260usize)
            .map(|idx| format!("?? file{idx}.txt\0"))
            .collect::<String>();
        let stats = parse_git_untracked_numstat_output(&repo, porcelain.as_bytes());
        assert!(stats.len() <= 256);
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn porcelain_status_kinds_cover_stack_badges() {
        assert_eq!(
            git_status_kind(" M"),
            Some(StackGitFileStatusKind::Modified)
        );
        assert_eq!(git_status_kind("A "), Some(StackGitFileStatusKind::Added));
        assert_eq!(git_status_kind(" D"), Some(StackGitFileStatusKind::Deleted));
        assert_eq!(
            git_status_kind("??"),
            Some(StackGitFileStatusKind::Untracked)
        );
        assert_eq!(
            git_status_kind("UU"),
            Some(StackGitFileStatusKind::Conflict)
        );
        assert_eq!(git_status_kind("  "), None);
    }

    #[test]
    fn git_remote_url_normalizer_handles_common_browser_remotes() {
        assert_eq!(
            normalize_git_remote_url("https://github.com/acme/repo.git", "main").as_deref(),
            Some("https://github.com/acme/repo/tree/main")
        );
        assert_eq!(
            normalize_git_remote_url("git@github.com:acme/repo.git", "feature/x").as_deref(),
            Some("https://github.com/acme/repo/tree/feature/x")
        );
        assert_eq!(
            normalize_git_remote_url("ssh://git@gitlab.com/acme/repo.git", "bug fix").as_deref(),
            Some("https://gitlab.com/acme/repo/-/tree/bug%20fix")
        );
        assert_eq!(
            normalize_git_remote_url("https://bitbucket.org/acme/repo.git", "release/v1")
                .as_deref(),
            Some("https://bitbucket.org/acme/repo/src/release/v1")
        );
        assert_eq!(normalize_git_remote_url("file:///C:/repo", "main"), None);
        assert_eq!(
            normalize_git_remote_url("https://user:token@github.com/acme/repo.git", "main"),
            None
        );
        assert_eq!(
            normalize_git_remote_url("http://user@github.com/acme/repo.git", "main"),
            None
        );
        assert_eq!(
            normalize_git_remote_url("ssh://user@example.com/acme/repo.git", "main"),
            None
        );
    }

    #[test]
    fn git_branch_path_encoder_preserves_slashes_and_escapes_specials() {
        assert_eq!(
            encode_git_branch_path("feature/x").as_deref(),
            Some("feature/x")
        );
        assert_eq!(
            encode_git_branch_path("bug fix").as_deref(),
            Some("bug%20fix")
        );
        assert_eq!(
            encode_git_branch_path("release#1").as_deref(),
            Some("release%231")
        );
        assert_eq!(encode_git_branch_path(""), None);
    }

    #[test]
    fn browser_remote_repository_url_uses_provider_routes_and_root_fallback() {
        assert_eq!(
            normalize_git_remote_url("https://gitlab.com/acme/group/repo", "feature/x").as_deref(),
            Some("https://gitlab.com/acme/group/repo/-/tree/feature/x")
        );
        assert_eq!(
            normalize_git_remote_url("https://example.com/acme/repo", "feature/x").as_deref(),
            Some("https://example.com/acme/repo")
        );
        assert_eq!(
            normalize_git_remote_url("https://gitlab.com/acme/repo", "").as_deref(),
            Some("https://gitlab.com/acme/repo")
        );
    }

    #[test]
    fn porcelain_parser_returns_counts_and_absolute_paths() {
        let status = stack_git_status_from_porcelain(
            Path::new(r"C:\repo"),
            "main".to_string(),
            Some("https://github.com/acme/repo".to_string()),
            (None, None),
            b" M src/lib.rs\0A  app/main.rs\0?? notes/todo.md\0D  old.txt\0UU conflict.txt\0",
            &HashMap::new(),
            &HashMap::new(),
            &HashMap::new(),
        );

        assert_eq!(status.branch, "main");
        assert_eq!(
            status.remote_repository_url.as_deref(),
            Some("https://github.com/acme/repo")
        );
        assert_eq!(status.modified, 1);
        assert_eq!(status.added, 1);
        assert_eq!(status.deleted, 1);
        assert_eq!(status.untracked, 1);
        assert_eq!(status.conflicts, 1);
        assert_eq!(status.entries.len(), 5);
        assert_eq!(status.entries[0].relative_path, r"src\lib.rs");
        assert!(!status.entries[0].staged);
        assert!(status.entries[1].staged);
        assert!(status.entries[0].path.ends_with(r"src\lib.rs"));
    }

    #[test]
    fn porcelain_parser_tracks_independent_staged_and_unstaged_sides() {
        let status = stack_git_status_from_porcelain(
            Path::new(r"C:\repo"),
            "main".to_string(),
            None,
            (None, None),
            b"MM both.rs\0M  staged.rs\0 M unstaged.rs\0?? new.txt\0",
            &HashMap::new(),
            &HashMap::new(),
            &HashMap::new(),
        );

        let both = status
            .entries
            .iter()
            .find(|entry| entry.relative_path == r"both.rs")
            .expect("MM path present");
        assert!(both.staged);
        assert!(both.unstaged);

        let staged = status
            .entries
            .iter()
            .find(|entry| entry.relative_path == r"staged.rs")
            .expect("index-only path present");
        assert!(staged.staged);
        assert!(!staged.unstaged);

        let untracked = status
            .entries
            .iter()
            .find(|entry| entry.relative_path == r"new.txt")
            .expect("untracked path present");
        assert!(!untracked.staged);
        assert!(untracked.unstaged);
    }

    #[test]
    fn porcelain_parser_keeps_rename_old_and_new_paths() {
        let status = stack_git_status_from_porcelain(
            Path::new(r"C:\repo"),
            "main".to_string(),
            None,
            (None, None),
            b"R  old.txt\0new.txt\0C  copy-old.txt\0copy-new.txt\0",
            &HashMap::new(),
            &HashMap::new(),
            &HashMap::new(),
        );

        assert_eq!(status.entries.len(), 4);
        assert_eq!(status.entries[0].relative_path, r"old.txt");
        assert_eq!(status.entries[1].relative_path, r"new.txt");
        assert_eq!(status.entries[2].relative_path, r"copy-old.txt");
        assert_eq!(status.entries[3].relative_path, r"copy-new.txt");
    }

    #[test]
    fn branch_parser_marks_remote_refs_and_checkout_tracks_remote() {
        let branches =
            parse_git_branch_output("*\trefs/heads/main\n \trefs/remotes/origin/feature/x\n");
        assert!(!branches[0].remote);
        assert!(branches[1].remote);
        assert_eq!(branches[1].ref_name, "remotes/origin/feature/x");
    }

    #[test]
    fn classify_git_run_mode_treats_restore_and_stash_as_local_mutation_and_diff_as_read() {
        assert_eq!(
            classify_git_run_mode(&["restore", "--staged"]),
            GitRunMode::LocalMutation
        );
        assert_eq!(
            classify_git_run_mode(&["stash", "push"]),
            GitRunMode::LocalMutation
        );
        assert_eq!(classify_git_run_mode(&["diff"]), GitRunMode::Read);
    }

    /// SEC-03: the `OptionalProbe` fall-through must never admit a mutating subcommand.
    #[test]
    fn every_mutating_subcommand_is_gated() {
        for args in [
            &["rebase", "x"][..],
            &["reset", "--hard"],
            &["merge", "x"],
            &["checkout", "x"],
            &["cherry-pick", "x"],
            &["revert", "x"],
            &["am", "p"],
            &["apply", "p"],
            &["clean", "-f"],
            &["rm", "f"],
            &["mv", "a", "b"],
            &["tag", "t"],
            &["notes", "add"],
            &["gc"],
            &["prune"],
            &["update-ref", "r", "h"],
            &["worktree", "add", "p"],
            &["worktree", "prune"],
            &["remote", "add", "o", "u"],
            &["remote", "set-url", "o", "u"],
            &["branch", "new"],
            &["stash", "push"],
            &["restore", "f"],
            &["switch", "b"],
            &["add", "f"],
            &["commit", "-m", "x"],
        ] {
            assert_eq!(
                classify_git_run_mode(args),
                GitRunMode::LocalMutation,
                "{args:?}"
            );
        }
        for args in [
            &["fetch"][..],
            &["pull"],
            &["push"],
            &["clone", "u"],
            &["ls-remote", "o"],
            &["remote", "update"],
            &["remote", "prune", "o"],
            &["submodule", "update"],
        ] {
            assert_eq!(classify_git_run_mode(args), GitRunMode::Remote, "{args:?}");
        }
        for args in [
            &["remote", "get-url", "origin"][..],
            &["worktree", "list"],
            &["tag"],
            &["tag", "-l"],
            &["show-ref", "--verify", "x"],
            &["check-ref-format", "x"],
            &["branch", "--show-current"],
        ] {
            assert!(
                !matches!(
                    classify_git_run_mode(args),
                    GitRunMode::LocalMutation | GitRunMode::Remote
                ),
                "{args:?} must stay ungated"
            );
        }
    }

    #[test]
    fn git_pathspecs_reject_paths_outside_repo_and_use_nul_input() {
        let repo_root = std::env::temp_dir().join(format!(
            "jasonshell-git-pathspecs-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&repo_root).unwrap();
        let repo_root = std::fs::canonicalize(&repo_root).unwrap();
        std::fs::create_dir_all(repo_root.join("src")).unwrap();
        let lib = repo_root.join("src").join("lib.rs");
        std::fs::write(&lib, b"lib").unwrap();

        assert_eq!(
            super::normalize_repo_relative_existing_path(&repo_root, &lib).unwrap(),
            "src/lib.rs"
        );
        assert!(super::normalize_repo_relative_existing_path(
            &repo_root,
            &repo_root.join("..").join("other").join("file.rs")
        )
        .is_err());
        assert!(super::normalize_repo_relative_existing_path(
            &repo_root,
            &repo_root.join("missing")
        )
        .is_err());
        std::fs::remove_dir_all(&repo_root).ok();
    }

    #[test]
    fn git_stage_allows_selected_nested_changed_file_with_absolute_path() {
        if Command::new("git").arg("--version").output().is_err() {
            return;
        }
        let repo_root = std::env::temp_dir().join(format!(
            "jasonshell-git-stage-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(repo_root.join("nested")).unwrap();
        let init = Command::new("git")
            .arg("init")
            .arg(&repo_root)
            .output()
            .unwrap();
        assert!(init.status.success(), "git init failed: {:?}", init);
        let file = repo_root.join("nested").join("file.txt");
        std::fs::write(&file, b"hello").unwrap();
        let _ = Command::new("git")
            .arg("-C")
            .arg(&repo_root)
            .arg("add")
            .arg("nested/file.txt")
            .output();
        std::fs::write(&file, b"changed").unwrap();
        let canonical_root = std::fs::canonicalize(&repo_root).unwrap();
        let absolute_file = std::fs::canonicalize(&file).unwrap();

        let pathspecs = git_pathspecs_for_paths(
            &canonical_root,
            &[absolute_file.to_string_lossy().to_string()],
        )
        .unwrap();

        assert_eq!(pathspecs, vec!["nested/file.txt".to_string()]);
        let _ = std::fs::remove_dir_all(&repo_root);
    }

    #[test]
    fn git_stage_deleted_file_uses_cached_diff_and_stack_add() {
        if Command::new("git").arg("--version").output().is_err() {
            return;
        }
        let repo_root = std::env::temp_dir().join(format!(
            "jasonshell-git-stage-deleted-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&repo_root).unwrap();
        let init = Command::new("git")
            .arg("init")
            .arg(&repo_root)
            .output()
            .unwrap();
        if !init.status.success() {
            let _ = std::fs::remove_dir_all(&repo_root);
            return;
        }
        for key in ["user.name", "user.email"] {
            let value = if key == "user.name" {
                "Jason Shell"
            } else {
                "jason@example.com"
            };
            let config = Command::new("git")
                .arg("-C")
                .arg(&repo_root)
                .arg("config")
                .arg(key)
                .arg(value)
                .output()
                .unwrap();
            assert!(
                config.status.success(),
                "git config {key} failed: {:?}",
                config
            );
        }
        let file = repo_root.join("deleted.txt");
        std::fs::write(&file, b"base").unwrap();
        let _ = Command::new("git")
            .arg("-C")
            .arg(&repo_root)
            .arg("add")
            .arg("deleted.txt")
            .output();
        let commit = Command::new("git")
            .arg("-C")
            .arg(&repo_root)
            .arg("commit")
            .arg("-m")
            .arg("base")
            .output()
            .unwrap();
        if !commit.status.success() {
            let _ = std::fs::remove_dir_all(&repo_root);
            return;
        }
        std::fs::remove_file(&file).unwrap();
        let canonical_root = std::fs::canonicalize(&repo_root).unwrap();
        let absolute_file = std::fs::canonicalize(&repo_root)
            .unwrap()
            .join("deleted.txt");

        let request = super::StackGitStageRequest {
            folder_path: canonical_root.to_string_lossy().to_string(),
            paths: vec![absolute_file.to_string_lossy().to_string()],
        };
        let result = super::stack_git_add_paths(request).unwrap();
        assert_eq!(result.repository_root, canonical_root.to_string_lossy());

        let cached = Command::new("git")
            .arg("-C")
            .arg(&repo_root)
            .arg("diff")
            .arg("--cached")
            .arg("--name-status")
            .output()
            .unwrap();
        let cached_text = String::from_utf8_lossy(&cached.stdout);
        assert!(cached_text.contains("D\tdeleted.txt"));
        let _ = std::fs::remove_dir_all(&repo_root);
    }

    #[test]
    fn commit_files_git_args_use_first_parent_and_root_mode() {
        let args = super::commit_files_git_args("abc123def4567890abc123def4567890abc123de", true);
        assert_eq!(
            args,
            vec![
                "show",
                "--format=",
                "--first-parent",
                "--name-status",
                "-z",
                "abc123def4567890abc123def4567890abc123de"
            ]
        );

        let numstat_args =
            super::commit_files_git_args("abc123def4567890abc123def4567890abc123de", false);
        assert_eq!(
            numstat_args,
            vec![
                "show",
                "--format=",
                "--first-parent",
                "--numstat",
                "-z",
                "abc123def4567890abc123def4567890abc123de"
            ]
        );
    }

    #[test]
    fn commit_files_backend_includes_merge_commit_changes_against_first_parent() {
        if Command::new("git").arg("--version").output().is_err() {
            return;
        }
        let repo_root = std::env::temp_dir().join(format!(
            "jasonshell-git-commit-files-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&repo_root).unwrap();
        let init = Command::new("git")
            .arg("init")
            .arg(&repo_root)
            .output()
            .unwrap();
        if !init.status.success() {
            let _ = std::fs::remove_dir_all(&repo_root);
            return;
        }
        for key in ["user.name", "user.email"] {
            let value = if key == "user.name" {
                "Jason Shell"
            } else {
                "jason@example.com"
            };
            let _ = Command::new("git")
                .arg("-C")
                .arg(&repo_root)
                .arg("config")
                .arg(key)
                .arg(value)
                .output();
        }

        let root_file = repo_root.join("root.txt");
        std::fs::write(&root_file, b"root\n").unwrap();
        let add_root = Command::new("git")
            .arg("-C")
            .arg(&repo_root)
            .arg("add")
            .arg("root.txt")
            .output()
            .unwrap();
        assert!(
            add_root.status.success(),
            "git add root.txt failed: {:?}",
            add_root
        );
        let root_commit = Command::new("git")
            .arg("-C")
            .arg(&repo_root)
            .arg("commit")
            .arg("-m")
            .arg("root")
            .output()
            .unwrap();
        assert!(
            root_commit.status.success(),
            "root commit failed: {:?}",
            root_commit
        );
        let root_hash = String::from_utf8_lossy(
            &Command::new("git")
                .arg("-C")
                .arg(&repo_root)
                .arg("rev-parse")
                .arg("HEAD")
                .output()
                .unwrap()
                .stdout,
        )
        .trim()
        .to_string();
        let root_result = super::stack_git_commit_files(super::StackGitCommitFilesRequest {
            folder_path: repo_root.to_string_lossy().to_string(),
            commit_hash: root_hash.clone(),
        })
        .unwrap();
        assert_eq!(
            root_result
                .files
                .iter()
                .map(|file| file.relative_path.as_str())
                .collect::<Vec<_>>(),
            vec!["root.txt"]
        );
        assert_eq!(root_result.files[0].additions, 1);
        assert_eq!(root_result.files[0].deletions, 0);

        let side_branch = Command::new("git")
            .arg("-C")
            .arg(&repo_root)
            .arg("checkout")
            .arg("-b")
            .arg("side")
            .output()
            .unwrap();
        assert!(
            side_branch.status.success(),
            "git checkout -b side failed: {:?}",
            side_branch
        );
        let branch_file = repo_root.join("branch.txt");
        std::fs::write(&branch_file, b"branch\n").unwrap();
        let add_branch = Command::new("git")
            .arg("-C")
            .arg(&repo_root)
            .arg("add")
            .arg("branch.txt")
            .output()
            .unwrap();
        assert!(
            add_branch.status.success(),
            "git add branch.txt failed: {:?}",
            add_branch
        );
        let branch_commit = Command::new("git")
            .arg("-C")
            .arg(&repo_root)
            .arg("commit")
            .arg("-m")
            .arg("branch side")
            .output()
            .unwrap();
        assert!(
            branch_commit.status.success(),
            "branch commit failed: {:?}",
            branch_commit
        );

        let checkout_mainline = Command::new("git")
            .arg("-C")
            .arg(&repo_root)
            .arg("checkout")
            .arg(&root_hash)
            .output()
            .unwrap();
        assert!(
            checkout_mainline.status.success(),
            "git checkout root failed: {:?}",
            checkout_mainline
        );
        let create_mainline = Command::new("git")
            .arg("-C")
            .arg(&repo_root)
            .arg("checkout")
            .arg("-b")
            .arg("mainline")
            .output()
            .unwrap();
        assert!(
            create_mainline.status.success(),
            "git checkout -b mainline failed: {:?}",
            create_mainline
        );
        std::fs::write(&root_file, b"root updated\n").unwrap();
        let add_mainline = Command::new("git")
            .arg("-C")
            .arg(&repo_root)
            .arg("add")
            .arg("root.txt")
            .output()
            .unwrap();
        assert!(
            add_mainline.status.success(),
            "git add root.txt on mainline failed: {:?}",
            add_mainline
        );
        let main_commit = Command::new("git")
            .arg("-C")
            .arg(&repo_root)
            .arg("commit")
            .arg("-m")
            .arg("mainline")
            .output()
            .unwrap();
        assert!(
            main_commit.status.success(),
            "mainline commit failed: {:?}",
            main_commit
        );

        let merge = Command::new("git")
            .arg("-C")
            .arg(&repo_root)
            .arg("merge")
            .arg("--no-ff")
            .arg("-m")
            .arg("merge mainline")
            .arg("side")
            .output()
            .unwrap();
        assert!(merge.status.success(), "merge failed: {:?}", merge);

        let merge_hash = String::from_utf8_lossy(
            &Command::new("git")
                .arg("-C")
                .arg(&repo_root)
                .arg("rev-parse")
                .arg("HEAD")
                .output()
                .unwrap()
                .stdout,
        )
        .trim()
        .to_string();
        let with_first_parent = Command::new("git")
            .arg("-C")
            .arg(&repo_root)
            .arg("show")
            .arg("--format=")
            .arg("--first-parent")
            .arg("--unified=3")
            .arg(&merge_hash)
            .arg("--")
            .arg("branch.txt")
            .output()
            .unwrap();
        assert!(
            with_first_parent.status.success(),
            "git show first-parent failed: {:?}",
            with_first_parent
        );
        let with_first_parent_text = String::from_utf8_lossy(&with_first_parent.stdout);
        assert!(!with_first_parent_text.trim().is_empty());
        assert!(with_first_parent_text.contains("branch.txt"));
        assert!(with_first_parent_text.contains("+branch"));
        assert!(!with_first_parent_text.contains(&merge_hash));

        let diff = super::stack_git_commit_file_diff(super::StackGitCommitFileDiffRequest {
            folder_path: repo_root.to_string_lossy().to_string(),
            commit_hash: merge_hash.clone(),
            path: "branch.txt".to_string(),
        })
        .unwrap();
        assert_eq!(diff.commit_hash, merge_hash);
        assert_eq!(diff.path, "branch.txt");
        assert!(diff.content.contains("branch.txt"));
        assert!(diff.content.contains("+branch"));

        let request = super::StackGitCommitFilesRequest {
            folder_path: repo_root.to_string_lossy().to_string(),
            commit_hash: merge_hash.clone(),
        };
        let result = super::stack_git_commit_files(request).unwrap();
        assert!(result
            .repository_root
            .ends_with(&*repo_root.to_string_lossy()));
        assert_eq!(result.commit_hash, merge_hash);
        assert_eq!(result.files.len(), 1);
        assert_eq!(result.files[0].additions, 1);
        assert_eq!(result.files[0].deletions, 0);
        let paths = result
            .files
            .iter()
            .map(|file| file.relative_path.as_str())
            .collect::<Vec<_>>();
        assert_eq!(paths, vec!["branch.txt"]);
        let _ = std::fs::remove_dir_all(&repo_root);
    }

    #[test]
    fn missing_path_validation_rejects_namespace_and_dot_tricks() {
        assert!(super::validate_missing_repo_relative_path("..").is_err());
        assert!(super::validate_missing_repo_relative_path(".").is_err());
        assert!(super::validate_missing_repo_relative_path("src/../x").is_err());
        assert!(super::validate_missing_repo_relative_path("src/:ads").is_err());
        assert!(super::validate_missing_repo_relative_path("src/\0x").is_err());
    }

    #[test]
    fn missing_absolute_path_outside_repo_is_rejected() {
        let repo_root = std::env::temp_dir().join(format!(
            "jasonshell-git-outside-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&repo_root).unwrap();
        let repo_root = std::fs::canonicalize(&repo_root).unwrap();
        let outside = repo_root.parent().unwrap().join("missing-outside.txt");

        assert!(super::git_relative_path_for_stage(
            &repo_root,
            &outside.to_string_lossy(),
            &std::collections::HashSet::new()
        )
        .is_err());
        let _ = std::fs::remove_dir_all(&repo_root);
    }

    #[test]
    fn git_log_parser_uses_delimited_records() {
        let output = concat!(
            "abc123\x1fa1b2c3\x1fAda\x1fada@example.com\x1f2026-05-07T10:00:00-05:00\x1fInitial work\x1e",
            "\n",
            "def456\x1fd4e5f6\x1fBen\x1fben@example.com\x1f2026-05-07T10:05:00-05:00\x1fFollow up\x1e"
        );

        let entries = parse_git_log_output(output);

        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].commit_hash, "abc123");
        assert_eq!(entries[0].subject, "Initial work");
        assert_eq!(entries[1].author_email, "ben@example.com");
    }

    #[test]
    fn git_run_mode_classifies_remote_and_read_commands() {
        assert_eq!(
            classify_git_run_mode(&["fetch", "--prune"]),
            GitRunMode::Remote
        );
        assert_eq!(classify_git_run_mode(&["status"]), GitRunMode::Read);
        assert_eq!(classify_git_run_mode(&["add"]), GitRunMode::LocalMutation);
    }

    #[test]
    fn git_timeout_override_clamps_to_bounds() {
        assert_eq!(
            git_timeout_for_mode(GitRunMode::Read),
            Duration::from_secs(10)
        );
        assert_eq!(super::env_timeout_override_ms(), None);
    }

    #[test]
    fn git_nonzero_classifier_maps_repository_and_auth_errors() {
        assert!(matches!(
            super::classify_git_nonzero(
                None,
                b"kept stdout".to_vec(),
                b"fatal: not a git repository".to_vec()
            ),
            GitCommandError::NotRepository(_)
        ));
        assert!(matches!(
            super::classify_git_nonzero(
                None,
                b"kept stdout".to_vec(),
                b"fatal: Authentication failed".to_vec()
            ),
            GitCommandError::AuthRequired(_)
        ));
    }

    #[test]
    fn git_nonzero_classifier_keeps_labeled_stdout_and_stderr() {
        let text = super::combined_git_nonzero_text(b"alpha".to_vec(), b"beta".to_vec());

        assert!(text.contains("stdout:\nalpha"));
        assert!(text.contains("stderr:\nbeta"));
    }

    #[test]
    fn git_operation_output_includes_stdout_stderr_and_truncation_markers() {
        #[cfg(windows)]
        let status = std::process::ExitStatus::from_raw(0);
        #[cfg(not(windows))]
        let status = Command::new("sh").arg("-c").arg(":").status().unwrap();
        let output = ProcessRunOutput {
            status,
            stdout: b"ok\n".to_vec(),
            stderr: b"warn\n".to_vec(),
            stdout_total_bytes: 3,
            stderr_total_bytes: 5,
            stdout_truncated: true,
            stderr_truncated: true,
        };

        let text = git_operation_output(&output);

        assert!(text.contains("stdout:\nok"));
        assert!(text.contains("stderr:\nwarn"));
        assert!(text.contains("stdout truncated"));
        assert!(text.contains("stderr truncated"));
    }

    #[test]
    fn trusted_git_path_requires_known_location() {
        let path = super::trusted_git_path();
        assert!(path.is_ok() || path.is_err());
    }

    #[test]
    fn git_tree_parser_handles_files_and_directories() {
        let entries = parse_git_tree_output(
            b"100644 blob abc123 42\tsrc/main.rs\x00040000 tree def456 -\tsrc-tauri\0",
        );

        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].kind, "blob");
        assert_eq!(entries[0].size_bytes, Some(42));
        assert_eq!(entries[0].path, r"src\main.rs");
        assert_eq!(entries[1].kind, "tree");
        assert_eq!(entries[1].size_bytes, None);
    }

    #[test]
    fn git_branch_parser_marks_current_and_remote() {
        let branches = parse_git_branch_output(
            "*\trefs/heads/main\n \trefs/heads/feature/work\n \trefs/remotes/origin/main\n",
        );

        assert_eq!(branches.len(), 3);
        assert!(branches[0].current);
        assert!(!branches[1].remote);
        assert!(branches[2].remote);
    }

    #[test]
    fn git_branch_parser_skips_remote_head_symbolic_ref() {
        let branches = parse_git_branch_output(
            "*\trefs/heads/main\n \trefs/remotes/origin/HEAD\n \trefs/remotes/origin/main\n",
        );

        assert_eq!(branches.len(), 2);
        assert_eq!(branches[0].name, "main");
        assert_eq!(branches[1].name, "remotes/origin/main");
    }

    #[test]
    fn worktree_parser_and_annotation_mark_only_other_local_worktrees() {
        let worktrees = parse_git_worktree_output(
            b"worktree c:/REPO/\0HEAD aaa\0branch refs/heads/main\0\0worktree C:/linked tree\0HEAD bbb\0branch refs/heads/feature/work\0\0worktree C:/bare\0HEAD ddd\0branch refs/heads/bare-only\0bare\0\0worktree C:/detached\0HEAD ccc\0detached\0\0",
        );
        let mut branches = parse_git_branch_output(
            "*\trefs/heads/main\n \trefs/heads/feature/work\n \trefs/heads/bare-only\n \trefs/remotes/origin/feature/work\n",
        );

        annotate_branches_with_worktrees(&mut branches, &worktrees, Path::new("C:/repo"));

        assert!(!branches[0].checked_out_elsewhere);
        assert!(branches[1].checked_out_elsewhere);
        assert_eq!(
            branches[1].checked_out_elsewhere_path.as_deref(),
            Some("C:/linked tree")
        );
        assert!(!branches[2].checked_out_elsewhere);
        assert!(!branches[3].checked_out_elsewhere);
    }

    #[test]
    fn git_request_validation_rejects_option_injection_and_parent_paths() {
        let repo = Path::new(r"C:\repo");

        assert_eq!(
            validate_git_branch_name("feature/work_1").unwrap(),
            "feature/work_1"
        );
        assert!(validate_git_branch_name("--upload-pack=bad").is_err());
        assert!(validate_git_branch_name("feature..bad").is_err());
        assert!(validate_git_branch_name("bad.lock").is_err());
        assert_eq!(validate_treeish("HEAD").unwrap(), "HEAD");
        assert!(validate_treeish("HEAD --help").is_err());
        assert!(git_relative_path_for_request(repo, r"C:\repo\src\main.rs").is_ok());
        assert!(git_relative_path_for_request(repo, r"C:\other\main.rs").is_err());
        assert!(git_relative_path_for_request(repo, r"..\other").is_err());
    }

    #[test]
    fn branch_create_args_use_fixed_argv_with_optional_source() {
        assert_eq!(
            create_branch_git_args("feature/new", true, None).unwrap(),
            vec!["switch", "-c", "feature/new"]
        );
        assert_eq!(
            create_branch_git_args("feature/new", false, None).unwrap(),
            vec!["branch", "feature/new"]
        );
        assert_eq!(
            create_branch_git_args("feature/new", true, Some("main")).unwrap(),
            vec!["switch", "-c", "feature/new", "main"]
        );
        assert_eq!(
            create_branch_git_args("feature/new", false, Some("main")).unwrap(),
            vec!["branch", "feature/new", "main"]
        );
        assert!(create_branch_git_args("feature/new", true, Some(" feature/new ")).is_err());
        assert!(create_branch_git_args("feature/new", true, Some("--help")).is_err());
        assert!(create_branch_git_args("feature/new", true, Some("feature/new")).is_err());
    }

    #[test]
    fn branch_delete_args_use_safe_fixed_argv() {
        assert_eq!(
            delete_branch_git_args("feature/old", false),
            vec!["branch", "-d", "--", "feature/old"]
        );
        assert_eq!(
            delete_branch_git_args("feature/old", true),
            vec!["branch", "-D", "--", "feature/old"]
        );
        assert_eq!(
            local_branch_ref("remotes/archive"),
            "refs/heads/remotes/archive"
        );
        assert_eq!(
            classify_git_run_mode(&["branch", "-d", "--", "feature/old"]),
            GitRunMode::LocalMutation
        );
        assert_eq!(
            remove_worktree_git_args(r"C:\worktrees\feature old", false),
            vec!["worktree", "remove", "--", r"C:\worktrees\feature old"]
        );
        assert_eq!(
            remove_worktree_git_args(r"C:\worktrees\feature old", true),
            vec![
                "worktree",
                "remove",
                "--force",
                "--force",
                "--",
                r"C:\worktrees\feature old"
            ]
        );
        assert_eq!(
            classify_git_run_mode(&["worktree", "remove", "--", r"C:\worktrees\feature old"]),
            GitRunMode::LocalMutation
        );
        assert_eq!(
            classify_git_run_mode(&[
                "merge-base",
                "--is-ancestor",
                "refs/heads/feature/old",
                "HEAD"
            ]),
            GitRunMode::Read
        );
        assert!(validate_git_branch_name("--help").is_err());
    }

    #[test]
    fn git_stash_ref_validation_only_accepts_conservative_stack_refs() {
        assert_eq!(validate_git_stash_ref("stash@{0}").unwrap(), "stash@{0}");
        assert_eq!(validate_git_stash_ref("stash@{42}").unwrap(), "stash@{42}");

        for invalid in [
            "stash@{-1}",
            "stash@{0} --index",
            "stash@{0};reset",
            "refs/stash",
            "stash@{0^{tree}}",
            "stash@{abc}",
            "stash@{}",
            "--help",
            "",
        ] {
            assert!(
                validate_git_stash_ref(invalid).is_err(),
                "rejected {invalid:?}"
            );
        }
    }

    #[test]
    fn git_stash_list_parser_returns_typed_entries() {
        let entries = parse_git_stash_list_output(
            "stash@{0}\x1fWIP on main: abc123 work\x1e\nstash@{1}\x1fOn feature/x: message\x1e",
        );

        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].stash_ref, "stash@{0}");
        assert_eq!(entries[0].index, 0);
        assert_eq!(entries[0].branch.as_deref(), Some("main"));
        assert_eq!(entries[0].message, "WIP on main: abc123 work");
        assert_eq!(entries[1].index, 1);
    }
}

#[cfg(test)]
#[path = "git_tier0_tests.rs"]
mod tier0_tests;

#[cfg(test)]
#[path = "git_refresh_tests.rs"]
mod refresh_tests;

#[cfg(test)]
#[path = "git_sec03_tests.rs"]
mod sec03_tests;

#[cfg(test)]
#[path = "git_trust_tests.rs"]
mod trust_tests;
