import assert from 'node:assert/strict';
import { test } from 'node:test';
import { readRepoFile, readRepoFileLf, normalizeRust } from './support/repoSource.mjs';
import { stripCfgTestModules } from './support/sourceExtract.mjs';
import { readGitPanelSources } from './support/gitPanelSource.mjs';

const commandsSource = readRepoFile('src/ipc/commands.ts');
const stackPopupApi = readRepoFile('src/lib/stackPopup.ts');
const stackPopupSurface = readRepoFile('src/components/StackPopupSurface.svelte');
// The panel is the surface, its stylesheet and the src/features/git split.
const stackGitPanel = readGitPanelSources();
const stackPopupCss = readRepoFile('src/components/StackPopupSurface.css');
const rustStackPopup = readRepoFile('src-tauri/src/stack_popup.rs');
const rustGitStatus = readRepoFileLf('src-tauri/src/stack_popup/git_status.rs');
const rustMain = readRepoFile('src-tauri/src/main.rs');
const rustContracts = readRepoFile('src-tauri/src/contracts.rs');

const productionRustGitStatus = stripCfgTestModules(rustGitStatus);

test('stack git status backend is a separate non-listing command using git porcelain', () => {
  const productionRustGitStatus = stripCfgTestModules(rustGitStatus);
  assert.match(normalizeRust(commandsSource), /getStackGitStatus:\s*'get_stack_git_status'/);
  assert.match(normalizeRust(commandsSource), /stackGitAddPaths:\s*'stack_git_add_paths'/);
  assert.match(normalizeRust(commandsSource), /stackGitCommit:\s*'stack_git_commit'/);
  assert.match(normalizeRust(rustContracts), /GET_STACK_GIT_STATUS:\s*&str\s*=\s*"get_stack_git_status"/);
  assert.match(normalizeRust(rustContracts), /OPEN_STACK_GIT_REMOTE_URL:\s*&str\s*=\s*"open_stack_git_remote_url"/);
  assert.match(normalizeRust(rustContracts), /STACK_GIT_ADD_PATHS:\s*&str\s*=\s*"stack_git_add_paths"/);
  assert.match(normalizeRust(rustContracts), /STACK_GIT_COMMIT:\s*&str\s*=\s*"stack_git_commit"/);
  assert.match(normalizeRust(rustStackPopup), /mod git_status;/);
  assert.match(normalizeRust(rustStackPopup), /pub async fn get_stack_git_status\(/);
  assert.match(normalizeRust(rustStackPopup), /pub async fn stack_git_add_paths\(/);
  assert.match(normalizeRust(rustStackPopup), /pub async fn stack_git_commit\(/);
  assert.match(normalizeRust(rustStackPopup), /retain_stack_mutation\(admission, git_status::stack_git_status_for_path_async\(path\)\)\.await/);
  assert.match(normalizeRust(rustMain), /stack_popup::get_stack_git_status/);
  assert.match(normalizeRust(rustMain), /stack_popup::stack_git_add_paths/);
  assert.match(normalizeRust(rustMain), /stack_popup::stack_git_commit/);
  assert.match(normalizeRust(productionRustGitStatus), /process_runner::run_process|run_process\(/);
  assert.match(normalizeRust(productionRustGitStatus), /GIT_TIMEOUT_ENV_VAR/);
  assert.match(normalizeRust(productionRustGitStatus), /spawn_blocking/);
  assert.match(normalizeRust(productionRustGitStatus), /git_stdout_bytes/);
  assert.match(normalizeRust(productionRustGitStatus), /"--porcelain=v1"/);
  assert.match(normalizeRust(productionRustGitStatus), /"-z"/);
  assert.match(normalizeRust(productionRustGitStatus), /"rev-parse"/);
  assert.match(normalizeRust(productionRustGitStatus), /"restore"|"stash"/);
  assert.match(normalizeRust(productionRustGitStatus), /"diff"/);
  assert.doesNotMatch(normalizeRust(productionRustGitStatus), /Command::new\("git"\)/);
  assert.match(normalizeRust(productionRustGitStatus), /"--pathspec-from-file=-"/);
  assert.match(normalizeRust(productionRustGitStatus), /"--pathspec-file-nul"/);
  assert.match(normalizeRust(productionRustGitStatus), /"commit"/);
  const status = rustStackPopup.match(/pub async fn get_stack_git_status\([^]*?\n\}/)?.[0] ?? '';
  assert.match(normalizeRust(status), /policy::authorize\(&window, "get_stack_git_status"\)[\s\S]*admit_mutation\(window\.app_handle\(\)\)\?;\s*\(?retain_stack_mutation\(admission, git_status::stack_git_status_for_path_async\(path\)\)\.await/);
  const retained = rustStackPopup.match(/async fn retain_stack_mutation<T, E, F>[^]*?\n\}/)?.[0] ?? '';
  assert.match(normalizeRust(retained), /tauri::async_runtime::spawn\(async move \{\s*let _admission = admission;\s*effect\.await\s*\}\)\.await\.map_err/);
  assert.match(normalizeRust(productionRustGitStatus), /async fn stack_git_status_for_path_async\([\s\S]*?spawn_blocking\(move \|\| stack_git_status_for_path\(&path\)\)\s*\.await/);
});

test('stack popup API exposes typed git branch counts and per-path status entries', () => {
  assert.match(stackPopupApi, /export type StackGitFileStatusKind = 'modified' \| 'added' \| 'deleted' \| 'untracked' \| 'conflict';/);
  assert.match(stackPopupApi, /export type StackGitStatus = \{/);
  assert.match(stackPopupApi, /branch: string;/);
  assert.match(stackPopupApi, /refName\?: string;/);
  assert.match(stackPopupApi, /remoteRepositoryUrl\?: string \| null;/);
  assert.match(commandsSource, /openStackGitRemoteUrl:\s*'open_stack_git_remote_url'/);
  assert.match(rustStackPopup, /pub async fn open_stack_git_remote_url\(/);
  assert.match(rustMain, /stack_popup::open_stack_git_remote_url/);
  assert.match(stackPopupApi, /export function openStackGitRemoteUrl\(url: string\): Promise<void> \{/);
  assert.match(stackPopupApi, /invoke\(IPC_COMMANDS\.openStackGitRemoteUrl, \{ url \}\)/);
  assert.match(stackPopupApi, /conflicts: number;/);
  assert.match(stackPopupApi, /staged: boolean;/);
  assert.match(stackPopupApi, /stagedAdditions\?: number;/);
  assert.match(stackPopupApi, /stagedDeletions\?: number;/);
  assert.match(stackPopupApi, /unstagedAdditions\?: number;/);
  assert.match(stackPopupApi, /unstagedDeletions\?: number;/);
  assert.match(stackPopupApi, /entries: StackGitFileStatus\[\];/);
  assert.match(stackPopupApi, /export type StackGitFileStats = \{ additions: number; deletions: number \};/);
  assert.match(stackPopupApi, /export function getStackGitStatus\(folderPath: string\): Promise<StackGitStatus \| null>/);
  assert.match(stackPopupApi, /invoke<StackGitStatus \| null>\(IPC_COMMANDS\.getStackGitStatus/);
  assert.match(stackPopupApi, /export function stackGitAddPaths\(folderPath: string, paths: string\[\]\): Promise<StackGitOperationResult>/);
  assert.match(stackPopupApi, /export function stackGitCommit\(folderPath: string, message: string, paths: string\[\]\): Promise<StackGitOperationResult>/);
  assert.match(stackPopupApi, /request: \{ folderPath, message, paths \}/);
});

test('stack popup API exposes typed git workbench command wrappers ahead of backend wiring', () => {
  assert.match(stackPopupApi, /export type StackGitBranchOperationResult = StackGitOperationResult;/);
  assert.match(stackPopupApi, /export function stackGitFetch\(folderPath: string\): Promise<StackGitOperationResult>/);
  assert.match(stackPopupApi, /invoke<StackGitOperationResult>\(IPC_COMMANDS\.stackGitFetch/);
  assert.match(stackPopupApi, /export function stackGitPull\(folderPath: string\): Promise<StackGitOperationResult>/);
  assert.match(stackPopupApi, /invoke<StackGitOperationResult>\(IPC_COMMANDS\.stackGitPull/);
  assert.match(stackPopupApi, /export function stackGitPush\(folderPath: string\): Promise<StackGitOperationResult>/);
  assert.match(stackPopupApi, /invoke<StackGitOperationResult>\(IPC_COMMANDS\.stackGitPush/);
  assert.match(stackPopupApi, /export function stackGitCheckoutBranch\(folderPath: string, branchName: string\): Promise<StackGitBranchOperationResult>/);
  assert.match(stackPopupApi, /invoke<StackGitBranchOperationResult>\(IPC_COMMANDS\.stackGitCheckoutBranch/);
  assert.match(stackPopupApi, /request: \{ folderPath, branchName \}/);
  assert.match(stackPopupApi, /export function stackGitCreateBranch\(folderPath: string, branchName: string, checkout = true, sourceBranch\?: string\): Promise<StackGitBranchOperationResult>/);
  assert.match(stackPopupApi, /invoke<StackGitBranchOperationResult>\(IPC_COMMANDS\.stackGitCreateBranch/);
  assert.match(stackPopupApi, /request: \{ folderPath, branchName, checkout, sourceBranch \}/);
});

test('stack git mutation results preserve bounded command output for on-demand inspection', () => {
  const rustModels = readRepoFile('src-tauri/src/stack_popup/models.rs');
  assert.match(stackPopupApi, /export type StackGitOperationResult = \{[\s\S]*output: string;/);
  assert.match(rustModels, /pub struct StackGitOperationResult \{[\s\S]*pub output: String,/);
  assert.match(productionRustGitStatus, /fn git_operation_output\(/);
  assert.match(productionRustGitStatus, /String::from_utf8_lossy\(&output\.stdout\)/);
  assert.match(productionRustGitStatus, /String::from_utf8_lossy\(&output\.stderr\)/);
  assert.match(productionRustGitStatus, /run_git_command\([\s\S]*git_operation_output/);
});

test('stack git nonzero classifier preserves labeled stdout and stderr in merged diagnostics', () => {
  assert.match(productionRustGitStatus, /combined_git_nonzero_text\(stdout, stderr\)/);
  assert.match(productionRustGitStatus, /fn combined_git_nonzero_text\(stdout: Vec<u8>, stderr: Vec<u8>\) -> String/);
  assert.match(productionRustGitStatus, /format!\("\{label\}:\\n\{body\}"\)/);
  assert.match(productionRustGitStatus, /fn bounded_git_output_text\(label: &str, bytes: &\[u8\]\) -> String/);
  assert.match(productionRustGitStatus, /MAX_CHARS: usize = 8_192/);
  assert.match(productionRustGitStatus, /trimmed\.chars\(\)\.take\(MAX_CHARS\)/);
});

test('stack git branches expose linked-worktree occupancy from porcelain-z output', () => {
  assert.match(stackPopupApi, /checkedOutElsewhere: boolean;/);
  assert.match(stackPopupApi, /checkedOutElsewherePath\?: string \| null;/);
  assert.match(readRepoFile('src-tauri/src/stack_popup/models.rs'), /pub checked_out_elsewhere: bool,[\s\S]*pub checked_out_elsewhere_path: Option<String>,/);
  assert.match(productionRustGitStatus, /\["worktree", "list", "--porcelain", "-z"\]/);
  assert.match(productionRustGitStatus, /fn parse_git_worktree_output\(/);
  assert.match(productionRustGitStatus, /fn annotate_branches_with_worktrees\(/);
  assert.match(productionRustGitStatus, /refs\/heads\//);
});

test('stack git create branch contract accepts optional source branch and uses fixed source checkout argv', () => {
  assert.match(stackPopupApi, /export function stackGitCreateBranch\(folderPath: string, branchName: string, checkout = true, sourceBranch\?: string\): Promise<StackGitBranchOperationResult>/);
  assert.match(stackPopupApi, /request: \{ folderPath, branchName, checkout, sourceBranch \}/);
  assert.match(readRepoFile('src-tauri/src/stack_popup/models.rs'), /pub struct StackGitBranchRequest \{[\s\S]*pub branch_name: String,[\s\S]*pub checkout: Option<bool>,[\s\S]*pub source_branch: Option<String>,[\s\S]*\}/);

  const createBranchBody = productionRustGitStatus.match(/fn stack_git_create_branch\([\s\S]*?\n\}/)?.[0] ?? '';
  const createBranchArgsBody = productionRustGitStatus.match(/fn create_branch_git_args[\s\S]*?\n\}/)?.[0] ?? '';
  assert.match(createBranchBody, /request\.source_branch\.as_deref\(\)/);
  assert.match(createBranchArgsBody, /validate_git_branch_name\(source_branch\)/);
  assert.match(createBranchArgsBody, /if source_branch == branch/);
  assert.match(createBranchArgsBody, /return Err\("Git branch source is invalid"\.to_string\(\)\)/);
  assert.match(createBranchArgsBody, /vec!\["switch", "-c", branch, source_branch\]/);
  assert.match(createBranchArgsBody, /vec!\["branch", branch, source_branch\]/);
  assert.doesNotMatch(createBranchArgsBody, /format!\([^\)]*switch|join\([^\)]*switch|Command::new\("git"\)/);
});

test('stack git delete branch contract is local-only, confirmed by UI, and uses safe fixed argv', () => {
  assert.match(commandsSource, /stackGitDeleteBranch:\s*'stack_git_delete_branch'/);
  assert.match(stackPopupApi, /export function stackGitDeleteBranch\(folderPath: string, branchName: string, force = false, removeWorktree = false, worktreePath\?: string\): Promise<StackGitBranchOperationResult>/);
  assert.match(stackPopupApi, /IPC_COMMANDS\.stackGitDeleteBranch/);
  assert.match(stackPopupApi, /request: \{ folderPath, branchName, force, removeWorktree, worktreePath \}/);
  assert.match(stackGitPanel, /bind:this=\{branches\.pickerButton\}/);
  assert.match(stackGitPanel, /data-stack-git-branch-delete=\{branch\.name\}/);
  assert.match(stackGitPanel, /force: true/);
  assert.match(rustGitStatus, /fn delete_branch_git_args\(branch: &str, force: bool\) -> Vec<&str>/);
  assert.match(rustGitStatus, /if force \{[\s\S]*vec!\["branch", "-D", "--", branch\][\s\S]*\} else \{[\s\S]*vec!\["branch", "-d", "--", branch\]/);
  assert.match(rustGitStatus, /delete_branch_git_args\(branch, request\.force\.unwrap_or\(false\)\)/);
  assert.match(rustGitStatus, /show-ref", "--verify", "--quiet", "--", &branch_ref/);
  assert.match(rustGitStatus, /if current_branch\.as_deref\(\) == Some\(branch\)/);
});

test('stack git branch deletion can force-remove its linked worktree first', () => {
  assert.match(stackPopupApi, /removeWorktree = false/);
  assert.match(stackPopupApi, /request: \{ folderPath, branchName, force, removeWorktree, worktreePath \}/);
  assert.match(readRepoFile('src-tauri/src/stack_popup/models.rs'), /pub remove_worktree: Option<bool>,/);
  assert.match(readRepoFile('src-tauri/src/stack_popup/models.rs'), /pub worktree_path: Option<String>,/);
  assert.match(rustGitStatus, /fn remove_worktree_git_args\(path: &str, force: bool\) -> Vec<&str>/);
  assert.match(rustGitStatus, /vec!\["worktree", "remove", "--force", "--force", "--", path\]/);
  assert.match(rustGitStatus, /request\.remove_worktree\.unwrap_or\(false\)/);
  assert.match(rustGitStatus, /same_worktree_path\(Path::new\(expected_path\), Path::new\(&worktree_path\)\)/);
  assert.match(rustGitStatus, /remove_linked_worktree\([\s\S]*&worktree_path,[\s\S]*request\.force\.unwrap_or\(false\)/);
  assert.match(rustGitStatus, /Removed linked Git worktree \{worktree_path\}, but branch deletion failed: \{\}\",\s*error\.message/);
  assert.match(rustGitStatus, /fn remove_linked_worktree\([\s\S]*repo_root: &Path,[\s\S]*worktree_path: &str,[\s\S]*branch_ref: &str,[\s\S]*force: bool/);
  assert.match(rustGitStatus, /fn remove_dir_all_with_retries\(path: &Path\)/);
  assert.match(rustGitStatus, /std::fs::remove_dir_all\(path\)/);
  assert.match(rustGitStatus, /run_git_ipc_authorized\(repo_root, &\["worktree", "prune"\], gate\)/);
  assert.match(rustGitStatus, /refused unsafe residual worktree path/);
  assert.match(rustGitStatus, /linked worktree changed during removal/);
});

test('stack git remote checkout preserves remote branch tail as local branch name', () => {
  assert.match(rustGitStatus, /split_once\('/);
  assert.match(rustGitStatus, /split_once\('\/'\)/);
  assert.match(rustGitStatus, /vec!\["switch", "--track", "-c", local, remote_ref\]/);
  assert.match(rustGitStatus, /feature\/x/);
});

test('stack git remote url builder uses GitLab nested-group routes and root fallback', () => {
  assert.match(rustGitStatus, /\/-\/tree\//);
  assert.match(rustGitStatus, /normalize_git_remote_url\(\s*"https:\/\/gitlab\.com\/acme\/group\/repo",\s*"feature\/x"\s*\)/);
  assert.match(rustGitStatus, /Some\("https:\/\/gitlab\.com\/acme\/group\/repo\/-\/tree\/feature\/x"\)/);
  assert.match(rustGitStatus, /normalize_git_remote_url\("https:\/\/example\.com\/acme\/repo", "feature\/x"\)/);
  assert.match(rustGitStatus, /Some\("https:\/\/example\.com\/acme\/repo"\)/);
});

test('stack git status detached branch stays empty instead of synthesizing short sha', () => {
  assert.match(rustGitStatus, /branch = git_stdout\(&folder, &\["branch", "--show-current"\]\)\?/);
  assert.match(rustGitStatus, /unwrap_or_default\(\)/);
  assert.doesNotMatch(rustGitStatus, /rev-parse", "--short", "HEAD"/);
  assert.doesNotMatch(rustGitStatus, /"detached"\.to_string\(\)/);
});

test('browser summary has separate typed context, summary and deferred metadata IPC while preserving full workbench API', () => {
  for (const [name, command] of [['Context', 'context'], ['Summary', 'summary'], ['Metadata', 'metadata']]) {
    assert.match(commandsSource, new RegExp(`getStackGit${name}:\\s*'get_stack_git_${command}'`));
    assert.match(stackPopupApi, new RegExp(`export (?:async )?function getStackGit${name}\\(`));
    assert.match(rustStackPopup, new RegExp(`pub async fn get_stack_git_${command}\\(`));
    assert.match(rustMain, new RegExp(`stack_popup::get_stack_git_${command}`));
  }
  assert.match(stackPopupApi, /gitDir: string;/);
  assert.match(stackPopupApi, /canonicalPath: string;/);
  assert.match(stackPopupApi, /export function getStackGitStatus\(/);
  assert.match(stackGitPanel, /getStackGitStatus\(/);
  assert.doesNotMatch(stackPopupSurface, /gitStatusPath === currentPath/);
});

test('stack popup renders branch summary and minimal row git badges', () => {
  assert.match(stackPopupSurface, /stackRowDisplay/); // FE-25: badge matching lives in stackRowDisplay (behaviour: stack-row-display*.test.ts)
  assert.match(stackPopupSurface, /stack-git-summary/);
  assert.match(stackPopupSurface, /stack-git-summary/);
  assert.doesNotMatch(stackPopupSurface, /window\.open/);
  assert.match(stackPopupSurface, /Git remote unavailable/);
  assert.match(stackPopupSurface, /gitStatus\.remoteRepositoryUrl/);
  assert.match(stackPopupSurface, /class="stack-git-remote-link"/);
  assert.match(stackPopupSurface, /aria-label="Open remote repository in browser"/);
  assert.match(stackPopupCss, /\.stack-git-summary \.stack-git-remote-link/);
  assert.match(stackPopupSurface, /git\.openStatusPopup\(part\.status\)/);
  assert.match(stackGitPanel, /class="stack-git-panel"/);
  assert.match(stackGitPanel, /this\.api\.stackGitAddPaths\(this\.core\.folderPath, paths\)/);
  assert.match(stackGitPanel, /this\.api\.stackGitCommit\(core\.folderPath, message, core\.stagedEntries\.map\(\(entry\) => entry\.path\)\)/);
  assert.match(stackGitPanel, /stagedEntries/);
  assert.doesNotMatch(stackPopupSurface, /role="tablist"/);
  assert.match(stackGitPanel, /aria-label=\{staged \? 'Unstage all staged files' : 'Stage all unstaged files'\}/);
  assert.match(stackGitPanel, /staged \? status\.unstagePaths\(paths\) : status\.stagePaths\(paths\)/);
  assert.match(stackGitPanel, /aria-label=\{rowActionLabel\}[\s\S]*status\.handleChangeRowAction\(entry, group\)/);
  assert.match(stackGitPanel, /type="submit" class="stack-git-button--outline" disabled=\{blocked\}>Commit<\/button>/);
  assert.match(stackGitPanel, /blocked = \$derived\(!status\.commitMessage\.trim\(\) \|\| !core\.canCommit \|\| core\.gitMutationBlocked\)/);
  assert.match(stackGitPanel, /Commit message/);
  // FE-25: rows resolve badges through the precomputed index (behaviour covered by stack-row-display*.test.ts); the legacy per-row scan call is still accepted.
  assert.match(stackPopupSurface, /stackGitStatusForEntry\(entry, gitStatus, gitStatusPath, currentPath, gitRepositoryContext\?\.canonicalPath\)|stackGitStatusFromIndex\(/);
  assert.match(stackPopupSurface, /data-git-status=\{gitEntryStatus \?\? undefined\}/);
  assert.match(stackPopupSurface, /git-status-badge/);
  assert.match(stackPopupSurface, /stackGitStatusLabel\(gitEntryStatus\)/);
});

test('stack git changes popup splits staged and unstaged sections and hides empties', () => {
  assert.match(stackGitPanel, /stagedEntries = \$derived\(this\.grouped\.staged\)/);
  assert.match(stackGitPanel, /unstagedEntries = \$derived\(this\.grouped\.unstaged\)/);
  assert.match(stackGitPanel, /\{#if !core\.stagedEntries\.length && !core\.unstagedEntries\.length\}[\s\S]*No changes, working tree clean/);
  assert.match(stackGitPanel, /\{#if core\.stagedEntries\.length\}[\s\S]*<GitChangeGroup group="staged"/);
  assert.match(stackGitPanel, /\{#if core\.unstagedEntries\.length\}[\s\S]*<GitChangeGroup group="unstaged"/);
  assert.match(stackGitPanel, /aria-label=\{`\$\{title\} changes`\}/);
});

test('stack git status dialog is upgraded into a dense developer workbench', () => {
  assert.doesNotMatch(stackPopupSurface, /class="stack-git-popup"/);
  assert.doesNotMatch(stackPopupSurface, /class="stack-git-workbench"/);
  assert.match(stackGitPanel, /class="stack-git-change-group"/);
  assert.match(stackGitPanel, /type StackGit\w*View = 'changes' \| 'history' \| 'stashes' \| 'branches';/);
  assert.match(stackGitPanel, /activeView = \$state<StackGit\w*View>\('changes'\);/);
  assert.match(stackGitPanel, /class="stack-git-panel"/);
  assert.match(stackGitPanel, /class="stack-git-branch-selector"/);
  assert.match(stackGitPanel, /class="stack-git-view-tabs"/);
  assert.match(stackGitPanel, /class="stack-git-panel-content"/);
  assert.match(stackGitPanel, /class="stack-git-panel-scroll"/);
  assert.match(stackGitPanel, /class="stack-git-change-diff-drawer"/);
  for (const [view, label] of [['changes', 'Changes'], ['history', 'History'], ['stashes', 'Stashes'], ['branches', 'Branches']]) {
    assert.match(stackGitPanel, new RegExp(`\\{ view: '${view}', label: '${label}' \\}`));
  }
  assert.match(stackGitPanel, /onclick=\{\(\) => panel\.handleTabChange\(tab\.view\)\}>\{tab\.label\}</);
  assert.match(stackGitPanel, /class="stack-git-sync-actions"/);
  for (const action of ['Fetch', 'Pull', 'Push']) {
    assert.match(stackGitPanel, new RegExp(`aria-label="${action}"`));
  }
  assert.match(stackGitPanel, /class="stack-git-branch-form"/);
  assert.match(stackGitPanel, />Checkout<|placeholder="branch name"/);
  assert.match(stackGitPanel, />Create<|placeholder="new branch"/);
  assert.match(stackGitPanel, /this\.api\.stackGitFetch\(core\.folderPath\)/);
  assert.match(stackGitPanel, /this\.api\.stackGitPull\(core\.folderPath\)/);
  assert.match(stackGitPanel, /this\.api\.stackGitPush\(core\.folderPath\)/);
  assert.match(stackGitPanel, /this\.api\.stackGitLog\(folder, HISTORY_LIMIT\)/);
  assert.match(stackGitPanel, /HISTORY_LIMIT = 80/);
  assert.match(stackGitPanel, /this\.api\.stackGitStashes\(folder\)/);
  assert.match(stackGitPanel, /this\.api\.stackGitBranches\(folder\)/);
  assert.match(stackGitPanel, /entries = \$state\.raw<StackGitLog\['entries'\]>\(\[\]\)/);
  assert.match(stackGitPanel, /entries = \$state\.raw<StackGitStashes\['entries'\]>\(\[\]\)/);
  assert.match(stackGitPanel, /branches = \$state\.raw<StackGitBranchRow\[\]>\(\[\]\)/);
  assert.match(stackGitPanel, /this\.api\.stackGitCheckoutBranch\(this\.core\.folderPath, branch\)/);
  assert.match(stackGitPanel, /this\.api\.stackGitCreateBranch\(this\.core\.folderPath, name, true, sourceBranch\)/);
  assert.match(stackGitPanel, /newBranchSource \|\| undefined/);
  assert.match(stackGitPanel, /stagedEntries = \$derived\(this\.grouped\.staged\)/);
  assert.match(stackGitPanel, /unstagedEntries = \$derived\(this\.grouped\.unstaged\)/);
});

test('stack git workbench rejects stale async data and confirms mutating git commands', () => {
  // Stale async rejection is behaviour now (latest-wins guards): tests/components/git-controllers.test.ts and git-panel-views.test.ts.
  assert.match(stackGitPanel, /pendingConfirm = \$state\.raw<PendingGitConfirm \| null>\(null\)/);
  assert.match(stackGitPanel, /title: confirmation\.title/);
  assert.match(stackGitPanel, /kind: 'stash-pop'/);
  assert.match(stackGitPanel, /kind: 'stash-drop'/);
  assert.match(stackGitPanel, /kind: 'checkout'/);
  assert.match(stackGitPanel, /kind: 'create-branch'/);
  assert.match(stackGitPanel, /createLatest\(\)/);
  assert.match(stackGitPanel, /core\.fresh\(latest, token, folder\)/);
  assert.match(stackGitPanel, /viewLoading = false;/);
  assert.match(stackGitPanel, /\{#if core\.pendingConfirm\}\s*<StackConfirmDialog[^>]*title=\{core\.pendingConfirm\.title\}[^>]*message=\{core\.pendingConfirm\.message\}[^>]*tone="danger"[^>]*initialFocus="cancel"[^>]*onCancel=\{\(\) => void panel\.closePending\(\)\}[^>]*onConfirm=\{\(\) => core\.detach\(panel\.confirmPending\(\)\)\}/);
  assert.match(stackGitPanel, /confirmStackGitDiscard\(entries\)/);
  assert.match(readRepoFile('src/lib/stackGitPanelState.ts'), /This reverts working-tree changes and cannot be undone\./);
  assert.match(stackGitPanel, /Pop applies the stash and removes it from the list\./);
  assert.match(stackGitPanel, /Drop removes this stash permanently\./);
  assert.match(stackGitPanel, /Dirty checkout warning/);
  assert.match(stackGitPanel, /panel\.confirmPending\(\)/);
});

test('stack browser rows use the workbench bare status-letter appearance without changing row layout columns', () => {
  assert.match(stackPopupCss, /\.stack-git-summary/);
  assert.match(stackPopupCss, /\.git-status-badge/);
  assert.match(stackPopupSurface, /class=\{`git-status-badge git-status-\$\{gitEntryStatus\}`\}/);
  assert.doesNotMatch(stackPopupSurface, /class=\{`git-file-badge git-status-badge/);
  for (const status of ['modified', 'added', 'deleted', 'untracked', 'conflict']) {
    assert.match(stackPopupCss, new RegExp(`\\.git-status-badge\\.git-status-${status}`));
  }
  assert.match(stackPopupSurface, /if \(status === 'added'\) return 'A';/);
  assert.match(stackPopupSurface, /if \(status === 'deleted'\) return 'D';/);
  assert.match(stackPopupSurface, /if \(status === 'conflict'\) return 'M';/);
  assert.match(stackPopupCss, /\.git-status-badge \{[\s\S]*background: transparent;[\s\S]*border: 0;/);
  assert.match(stackPopupCss, /\.git-status-badge\.git-status-added \{ color: var\(--js-git-added\); \}/);
  assert.match(stackPopupCss, /\.git-status-badge\.git-status-deleted \{ color: var\(--js-git-deleted\); \}/);
  assert.match(stackPopupCss, /\.git-status-badge\.git-status-modified \{ color: var\(--js-git-modified\); \}[\s\S]*\.git-status-badge\.git-status-conflict \{ color: var\(--js-git-conflict\); \}/);
  assert.match(stackPopupCss, /\.git-status-badge\.git-status-untracked \{ color: var\(--js-git-untracked\); \}/);
  assert.match(stackPopupCss, /grid-template-columns: minmax\(10rem, 1fr\) 5\.5rem 5rem 8\.5rem;/);
});

test('stack git workbench uses edge-to-edge OpenChamber geometry without card nesting', () => {
  assert.match(stackGitPanel, /\.stack-git-panel \{/);
  assert.match(stackPopupCss, /\.details-table,\s*\.stack-popup\s*>\s*\.stack-git-panel,\s*\.stack-popup\s*>\s*\.stack-text-editor\s*\{\s*grid-row:\s*3;/);
  assert.match(stackGitPanel, /\.stack-git-panel \{[^}]*height: 100%;[^}]*min-height: 0;[^}]*overflow: hidden;[^}]*position: relative;/);
  assert.doesNotMatch(stackGitPanel, /\.stack-git-panel \{[^}]*position: absolute;/);
  assert.match(stackGitPanel, /container-type: inline-size;/);
  assert.match(stackGitPanel, /\.stack-git-change-row \{[\s\S]*height: 34px;/);
  assert.match(stackGitPanel, /\.stack-git-icon-button \{[\s\S]*width: 32px;/);
  assert.match(stackGitPanel, /\.stack-git-change-diff-drawer pre/);
  assert.match(stackGitPanel, /'stack-git-stream-row'/);
  assert.match(stackGitPanel, /class="stack-git-change-diff-drawer"/);
  assert.match(stackGitPanel, /@container \(max-width: 42rem\)/);
  assert.match(stackGitPanel, /\.stack-git-branch-form/);
  assert.match(stackGitPanel, /<StackConfirmDialog[^>]*title=\{core\.pendingConfirm\.title\}[\s\S]*?tone="danger"[\s\S]*?initialFocus="cancel"[\s\S]*?onConfirm=\{\(\) => core\.detach\(panel\.confirmPending\(\)\)\}/);
  assert.doesNotMatch(stackGitPanel, /resize: both;/);
  assert.doesNotMatch(stackGitPanel, /class="stack-git-panel-tabs"/);
  assert.doesNotMatch(stackGitPanel, /grid-template-columns: minmax\(0, 1\.15fr\) minmax\(15rem, 0\.85fr\);/);
  assert.doesNotMatch(stackGitPanel, /class="stack-git-card"/);
  assert.doesNotMatch(stackGitPanel, /class="stack-git-log-entry"/);
});
