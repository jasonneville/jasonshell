import { tick } from 'svelte';
import { SvelteSet } from 'svelte/reactivity';
import {
  canStackGitIgnoreEntry,
  confirmStackGitDiscard,
  mutationBelongsToVisit,
  mutationOwnsPendingState,
  reconcilePendingChangeRows,
  restorePendingChangeRow,
  settleRowOperationDisplay,
  stackGitIgnoreChoices,
  type PendingChangeRow,
  type RowOperationDisplay,
  type StackGitIgnoreChoice
} from '../../lib/stackGitPanelState';
import type { StackGitFileStatus, StackGitOperationResult } from '../../lib/stackPopup';
import type { GitApi } from './gitApi';
import { errorText, formatOperationOutput, normalizeOperationOutput, operationErrorMessage } from './gitFormat';
import { repositoryTrustRequest } from './gitTrust';
import type { GitBranchController } from './gitBranchController.svelte';
import type { GitDiffController } from './gitDiffController.svelte';
import type { GitHistoryController } from './gitHistoryController.svelte';
import type { GitPanelCore } from './gitPanelCore.svelte';
import type { GitStashController } from './gitStashController.svelte';
import type { StackGitChangeGroup } from './types';

export type GitIgnoreMenuState = { x: number; y: number; entry: StackGitFileStatus };

/**
 * Repository status and the changes tab: loading status, the selection, the diff drawer,
 * stage/unstage/discard, commit, remote sync and the untracked-file ignore flow.
 */
export class GitStatusController {
  selectedPaths = $state.raw<string[]>([]);
  readonly collapsedGroups = new SvelteSet<StackGitChangeGroup>();
  commitMessage = $state('');

  ignoreMenu = $state.raw<GitIgnoreMenuState | null>(null);
  ignoreMenuElement = $state.raw<HTMLDivElement | null>(null);
  ignoreChoices = $state.raw<StackGitIgnoreChoice[]>([]);
  selectedIgnorePath = $state('');
  ignoreConfirmOpen = $state(false);
  ignoreFocusOrigin: HTMLElement | null = null;

  private readonly pendingRows = new Map<string, PendingChangeRow<StackGitFileStatus>>();
  private requestId = 0;
  private visitEpoch = 0;
  private appliedFilter: string;
  private seenFolder: string;

  constructor(
    private readonly core: GitPanelCore,
    private readonly api: GitApi,
    private readonly diff: GitDiffController,
    private readonly peers: { history: GitHistoryController; stashes: GitStashController; branches: GitBranchController }
  ) {
    this.appliedFilter = core.host.initialChangeFilter();
    this.seenFolder = core.host.folderPath();
    core.afterMutation = (refreshBranchState) => this.refreshAfterMutation(refreshBranchState);
  }

  /** Called when the folder prop changes: row mutations of the old visit can no longer complete into this one. */
  folderChanged(folder: string) {
    if (folder === this.seenFolder) return false;
    this.seenFolder = folder;
    this.visitEpoch += 1;
    this.pendingRows.clear();
    this.core.pendingChangeRowPaths.clear();
    return true;
  }

  // ----- selection -----

  currentSelection() {
    return this.core.status?.entries.filter((entry) => this.selectedPaths.includes(entry.path)) ?? [];
  }

  selectPath(path: string, additive = false) {
    this.selectedPaths = additive
      ? this.selectedPaths.includes(path)
        ? this.selectedPaths.filter((item) => item !== path)
        : [...this.selectedPaths, path]
      : [path];
  }

  ensureSelection() {
    const status = this.core.status;
    const available = new Set(status?.entries.map((entry) => entry.path) ?? []);
    let selected = this.selectedPaths.filter((path) => available.has(path));
    if (!selected.length) {
      const filter = this.core.host.initialChangeFilter();
      const matching = filter === 'all'
        ? []
        : status?.entries.filter((entry) => entry.status === filter).map((entry) => entry.path) ?? [];
      const first = this.core.unstagedEntries[0] ?? this.core.stagedEntries[0] ?? status?.entries[0] ?? null;
      selected = matching.length ? matching : first ? [first.path] : [];
    }
    this.selectedPaths = selected;
  }

  /** The panel was re-opened with a different change filter. */
  applyFilterChange() {
    const filter = this.core.host.initialChangeFilter();
    if (filter === this.appliedFilter) return;
    this.appliedFilter = filter;
    this.selectedPaths = [];
    if (this.core.status && this.core.activeView === 'changes') {
      this.ensureSelection();
      if (this.diff.drawerOpen) this.core.detach(this.refreshChangesDiff());
    }
  }

  toggleGroup(group: StackGitChangeGroup) {
    if (this.collapsedGroups.has(group)) this.collapsedGroups.delete(group);
    else this.collapsedGroups.add(group);
  }

  // ----- loading -----

  private applyPendingRows(entries: StackGitFileStatus[]) {
    const folder = this.core.folderPath;
    const pending = [...this.pendingRows.values()].filter((mutation) => mutationBelongsToVisit(mutation, folder, this.visitEpoch));
    return reconcilePendingChangeRows(entries, pending);
  }

  async refresh() {
    const core = this.core;
    const latest = core.latest.status;
    const token = latest.begin();
    const folder = core.folderPath;
    if (!folder) {
      core.status = null;
      this.peers.history.reset();
      this.peers.branches.reset();
      this.peers.stashes.entries = [];
      this.diff.text = '';
      this.diff.title = '';
      this.peers.history.clearCommit();
      core.statusLoading = false;
      core.viewLoading = false;
      core.branchLoading = false;
      this.diff.loading = false;
      return;
    }

    core.statusLoading = true;
    core.errorMessage = '';
    try {
      const nextStatus = await this.api.getStackGitStatus(folder);
      if (!core.fresh(latest, token, folder)) return;
      core.status = nextStatus ? { ...nextStatus, entries: this.applyPendingRows(nextStatus.entries) } : null;
      if (!nextStatus) {
        this.peers.history.reset();
        this.peers.branches.reset();
        this.peers.stashes.entries = [];
        this.selectedPaths = [];
        this.peers.stashes.selectedRef = '';
        this.diff.text = '';
        this.diff.title = '';
        core.statusMessage = 'No repository found';
        core.dirtyCheckoutWarning = '';
        return;
      }

      this.peers.branches.draft = nextStatus.branch ?? this.peers.branches.draft;
      core.dirtyCheckoutWarning = nextStatus.entries.length
        ? 'Dirty checkout warning: branch switches may overwrite local changes.'
        : '';
      // The drawer follows the row it was opened on; read it before the selection is repaired for the new status.
      const drawerPath = this.selectedPaths[0];
      this.ensureSelection();

      if (core.activeView === 'changes' && this.diff.drawerOpen) {
        const drawerRowExists = nextStatus.entries.some((entry) =>
          entry.path === drawerPath && (this.diff.drawerStaged ? entry.staged : entry.unstaged)
        );
        if (drawerRowExists) core.detach(this.refreshChangesDiff());
        else this.diff.close();
      }
      if (core.activeView === 'history') core.detach(this.peers.history.refresh());
      if (core.activeView === 'stashes') core.detach(this.peers.stashes.refresh());
      if (core.activeView === 'branches') core.detach(this.peers.branches.refresh());
      core.statusMessage = `${nextStatus.branch} · ${nextStatus.repositoryRoot}`;
    } catch (error) {
      if (core.fresh(latest, token, folder)) {
        core.status = null;
        core.statusMessage = 'Git unavailable';
        core.errorMessage = errorText(error, 'Git status unavailable');
      }
    } finally {
      if (core.fresh(latest, token, folder)) core.statusLoading = false;
    }
  }

  async refreshAll() {
    this.core.clearMessages();
    this.peers.branches.clearDeleteError();
    await this.refresh();
    this.core.host.onRefresh();
  }

  async refreshAfterMutation(refreshBranchState = false) {
    this.core.host.onRefresh();
    await this.refresh();
    if (refreshBranchState) await this.peers.branches.refresh(true);
  }

  // ----- diff drawer -----

  openChangeDiff(entry: StackGitFileStatus, staged = entry.staged) {
    if (this.diff.drawerOpen && this.selectedPaths.includes(entry.path) && this.diff.drawerStaged === staged) {
      this.diff.close();
      return;
    }
    this.diff.drawerOpen = true;
    this.diff.drawerStaged = staged;
    this.diff.error = '';
    this.selectPath(entry.path);
    this.diff.title = entry.relativePath;
    this.core.detach(this.diff.load(entry.path, staged, entry.status), 'Diff unavailable');
  }

  async refreshChangesDiff() {
    const selected = this.currentSelection();
    const status = this.core.status;
    const targetPath = selected[0]?.path ?? status?.entries[0]?.path ?? '';
    if (!targetPath) {
      this.diff.loading = false;
      this.diff.text = 'Select a file to see a diff.';
      this.diff.title = 'Diff';
      return;
    }
    this.diff.title = selected.length > 1 ? `${selected.length} files selected` : selected[0]?.relativePath ?? targetPath;
    await this.diff.load(targetPath, this.diff.drawerStaged, selected[0]?.status ?? null);
  }

  // ----- stage / unstage / discard -----

  async stagePaths(paths: string[]) {
    if (!paths.length || this.core.gitMutationBlocked || !this.core.status) return;
    await this.core.runOperation('Staging', 'Staged', 'Stage failed', () => this.api.stackGitAddPaths(this.core.folderPath, paths));
  }

  async unstagePaths(paths: string[]) {
    if (!paths.length || this.core.gitMutationBlocked || !this.core.status) return;
    await this.core.runOperation('Unstaging', 'Unstaged', 'Unstage failed', () => this.api.stackGitUnstagePaths(this.core.folderPath, paths));
  }

  discardPaths(entries: StackGitFileStatus[]) {
    if (!entries.length || this.core.gitMutationBlocked) return;
    const confirmation = confirmStackGitDiscard(entries);
    if (!confirmation) return;
    if (confirmation.blocked) {
      this.core.errorMessage = confirmation.message;
      return;
    }
    this.core.openConfirm({ kind: 'discard', title: confirmation.title, message: confirmation.message, paths: confirmation.paths });
  }

  confirmDiscard(paths: string[]) {
    return this.core.runOperation('Discarding', 'Discarded', 'Discard failed', () =>
      this.api.stackGitRevertPaths({ folderPath: this.core.folderPath, paths })
    );
  }

  handleChangeRowAction(entry: StackGitFileStatus, group: StackGitChangeGroup) {
    if (this.core.operationBusy || this.core.pendingChangeRowPaths.has(entry.path) || !this.core.status) return;
    this.core.detach(this.mutateChangeRow(entry, group));
  }

  private async mutateChangeRow(entry: StackGitFileStatus, group: StackGitChangeGroup) {
    const core = this.core;
    const originalEntry = { ...entry };
    const optimisticEntry = group === 'staged'
      ? { ...entry, staged: false, unstaged: true }
      : { ...entry, staged: true, unstaged: false };
    const activeLabel = group === 'staged' ? 'Unstaging' : 'Staging';
    const successLabel = group === 'staged' ? 'Unstaged' : 'Staged';
    const fallback = group === 'staged' ? 'Unstage failed' : 'Stage failed';
    const requestFolder = core.folderPath;
    const requestVisitEpoch = this.visitEpoch;
    const requestId = ++this.requestId;
    const mutation: PendingChangeRow<StackGitFileStatus> = {
      folderPath: requestFolder,
      visitEpoch: requestVisitEpoch,
      originalEntry,
      optimisticEntry,
      originalIndex: core.status?.entries.findIndex((candidate) => candidate.path === entry.path) ?? 0,
      requestId
    };
    const mutationKey = `${requestFolder}\0${entry.path}`;
    const owns = () => mutationOwnsPendingState(this.pendingRows, mutationKey, mutation);
    const releasePath = () => core.pendingChangeRowPaths.delete(entry.path);

    this.pendingRows.set(mutationKey, mutation);
    core.pendingChangeRowPaths.add(entry.path);
    if (core.status) core.status = { ...core.status, entries: this.applyPendingRows(core.status.entries) };
    core.operationState = 'active';
    core.operationLabel = activeLabel;
    core.operationOutput = '';
    core.operationErrorDetail = '';
    core.operationRefreshWarning = '';
    core.errorMessage = '';

    try {
      const result = group === 'staged'
        ? await this.api.stackGitUnstagePaths(requestFolder, [entry.path])
        : await this.api.stackGitAddPaths(requestFolder, [entry.path]);
      if (!owns()) return;
      if (!mutationBelongsToVisit(mutation, core.folderPath, this.visitEpoch)) {
        this.pendingRows.delete(mutationKey);
        return;
      }
      core.statusMessage = result.summary;
      const display = settleRowOperationDisplay(
        { state: core.operationState as RowOperationDisplay['state'], label: core.operationLabel, detail: core.operationErrorDetail },
        'success',
        '',
        successLabel
      );
      if (display.state === 'success') core.completeOperation(display.label, result);
      try {
        await this.refreshAfterMutation();
      } catch (refreshError) {
        if (!owns()) return;
        core.operationRefreshWarning = operationErrorMessage(refreshError, 'Refresh warning');
      }
      if (!owns()) return;
      this.pendingRows.delete(mutationKey);
      releasePath();
    } catch (error) {
      if (!owns()) return;
      this.pendingRows.delete(mutationKey);
      if (!mutationBelongsToVisit(mutation, core.folderPath, this.visitEpoch)) return;
      releasePath();
      if (core.status) core.status = { ...core.status, entries: restorePendingChangeRow(core.status.entries, mutation) };
      const retry = () => core.runOperation(activeLabel, successLabel, fallback, () =>
        group === 'staged'
          ? this.api.stackGitUnstagePaths(requestFolder, [entry.path])
          : this.api.stackGitAddPaths(requestFolder, [entry.path]), false, false);
      if (!core.askTrust(error, activeLabel, retry)) core.failOperation(activeLabel, error, fallback);
    }
  }

  // ----- commit and sync -----

  async commit(pushAfter = false, allowTrustAsk = true) {
    const core = this.core;
    if (!core.status || !this.commitMessage.trim() || !core.canCommit || core.gitMutationBlocked) return;
    core.beginOperation('Committing');
    await tick();
    let committed = false;
    let commitResult: StackGitOperationResult | null = null;
    try {
      const message = this.commitMessage.trim();
      const result = await this.api.stackGitCommit(core.folderPath, message, core.stagedEntries.map((entry) => entry.path));
      committed = true;
      commitResult = result;
      const outputParts = [{ heading: 'Commit', output: normalizeOperationOutput(result.output) }];
      core.statusMessage = result.summary;
      this.commitMessage = '';
      if (!pushAfter) {
        core.completeOperation('Committed', result);
        await this.refreshWithWarning();
        return;
      }
      core.operationOutput = formatOperationOutput(outputParts);
      core.operationLabel = 'Pushing';
      await tick();
      const pushResult = await this.api.stackGitPush(core.folderPath);
      outputParts.push({ heading: 'Push', output: pushResult.output });
      core.statusMessage = `${result.summary}; ${pushResult.summary}`;
      core.completeOperation('Committed and pushed', { summary: `${result.summary}; ${pushResult.summary}`, output: formatOperationOutput(outputParts) });
      await this.refreshWithWarning();
    } catch (error) {
      if (allowTrustAsk && repositoryTrustRequest(error)) {
        if (!committed) {
          // Nothing ran: retry the commit (and its push) once after trust.
          if (core.askTrust(error, 'Committing', () => this.commit(pushAfter, false))) return;
        } else if (commitResult) {
          // The commit exists; only the push needs trust, and cancelling keeps the commit result.
          const done = commitResult;
          core.completeOperation('Committed', done);
          // Refresh first: the dialog must open only once the operation lock is about to be released.
          await this.refreshWithWarning();
          core.askTrust(error, 'Pushing', () => this.pushAfterCommit(done), true);
          return;
        }
      }
      // Commit remains a successful local mutation even if its follow-up push fails.
      if (committed) core.host.onRefresh();
      core.failOperation(core.operationLabel || 'Committing', error, pushAfter ? 'Commit and push failed' : 'Commit failed');
    } finally {
      core.operationBusy = false;
    }
  }

  /** Push-only retry after trust: the commit already exists and is never re-run. */
  private pushAfterCommit(commitResult: StackGitOperationResult) {
    const core = this.core;
    return core.runOperation('Pushing', 'Committed and pushed', 'Commit and push failed', async () => {
      const pushResult = await this.api.stackGitPush(core.folderPath);
      core.statusMessage = `${commitResult.summary}; ${pushResult.summary}`;
      return {
        summary: `${commitResult.summary}; ${pushResult.summary}`,
        output: formatOperationOutput([
          { heading: 'Commit', output: normalizeOperationOutput(commitResult.output) },
          { heading: 'Push', output: pushResult.output }
        ])
      };
    }, false, false);
  }

  private async refreshWithWarning() {
    try {
      await this.refreshAfterMutation();
    } catch (refreshError) {
      this.core.operationRefreshWarning = operationErrorMessage(refreshError, 'Refresh warning');
    }
  }

  async sync(operation: 'fetch' | 'pull' | 'push') {
    const core = this.core;
    if (!core.status || core.gitMutationBlocked) return;
    const labels = operation === 'fetch' ? ['Fetching', 'Fetched'] : operation === 'pull' ? ['Pulling', 'Pulled'] : ['Pushing', 'Pushed'];
    await core.runOperation(labels[0], labels[1], `Git ${operation} failed`, () =>
      operation === 'fetch'
        ? this.api.stackGitFetch(core.folderPath)
        : operation === 'pull'
          ? this.api.stackGitPull(core.folderPath)
          : this.api.stackGitPush(core.folderPath)
    );
  }

  // ----- ignore flow -----

  openIgnoreMenu(event: MouseEvent, entry: StackGitFileStatus) {
    if (!canStackGitIgnoreEntry(entry) || this.core.gitMutationBlocked || !this.core.status) return;
    this.ignoreFocusOrigin = event.currentTarget instanceof HTMLElement ? event.currentTarget : null;
    this.ignoreMenu = {
      x: Math.max(8, Math.min(event.clientX, window.innerWidth - 176)),
      y: Math.max(8, Math.min(event.clientY, window.innerHeight - 48)),
      entry
    };
  }

  openIgnoreConfirm() {
    const status = this.core.status;
    if (!this.ignoreMenu || !status) return;
    const choices = stackGitIgnoreChoices(status.repositoryRoot, this.ignoreMenu.entry.relativePath);
    if (!choices.length) return;
    this.ignoreChoices = choices;
    this.selectedIgnorePath = choices[choices.length - 1].absolutePath;
    this.ignoreMenu = null;
    this.ignoreConfirmOpen = true;
  }

  async confirmIgnore() {
    const core = this.core;
    if (!this.selectedIgnorePath || core.gitMutationBlocked) return;
    core.beginOperation('Adding ignore rule');
    try {
      const result = await this.api.stackGitIgnorePath(core.folderPath, this.selectedIgnorePath);
      core.statusMessage = result.summary;
      core.completeOperation('Added to .gitignore', result);
      this.ignoreConfirmOpen = false;
      await this.refreshAfterMutation();
    } catch (error) {
      core.failOperation('Adding ignore rule', error, 'Add to .gitignore failed');
    } finally {
      core.operationBusy = false;
    }
  }

  closeIgnoreUi() {
    if (this.core.operationBusy) return;
    this.ignoreMenu = null;
    this.ignoreConfirmOpen = false;
  }

  /** Dismiss the ignore context menu for a pointer-down outside it. */
  dismissIgnoreMenuFor(target: EventTarget | null) {
    if (this.ignoreMenu && !(target instanceof Node && this.ignoreMenuElement?.contains(target))) this.ignoreMenu = null;
  }
}
