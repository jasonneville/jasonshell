import { tick } from 'svelte';
import { SvelteSet } from 'svelte/reactivity';
import { createLatest, type Latest, type LatestToken } from '../../lib/latest';
import { canCommitGitStatus, groupStackGitEntries } from '../../lib/stackGitPanelState';
import type { StackGitStatus } from '../../lib/stackPopup';
import { errorText, normalizeOperationOutput, operationErrorMessage } from './gitFormat';
import type {
  GitPanelHost,
  PendingGitConfirm,
  StackGitOperationPhase,
  StackGitOperationSummary,
  StackGitView
} from './types';

/**
 * State and plumbing shared by every Git panel controller: the repository status, the operation
 * banner, the pending confirmation and one latest-wins guard per kind of async read.
 */
export class GitPanelCore {
  /** Each kind of read has its own generation. History and stashes share `view`, as one list is visible at a time. */
  readonly latest = { status: createLatest(), view: createLatest(), branch: createLatest(), diff: createLatest() };

  status = $state.raw<StackGitStatus | null>(null);
  activeView = $state<StackGitView>('changes');
  errorMessage = $state('');
  dirtyCheckoutWarning = $state('');
  statusLoading = $state(false);
  viewLoading = $state(false);
  branchLoading = $state(false);

  operationBusy = $state(false);
  operationState = $state<StackGitOperationPhase>('idle');
  operationLabel = $state('');
  operationOutput = $state('');
  operationErrorDetail = $state('');
  operationRefreshWarning = $state('');

  pendingConfirm = $state.raw<PendingGitConfirm | null>(null);
  pendingConfirmFocusOrigin: HTMLElement | null = null;

  /** Paths with an optimistic stage/unstage in flight. */
  readonly pendingChangeRowPaths = new SvelteSet<string>();

  /** Last operation summary; kept for diagnostics, the banner shows `operationLabel`. */
  statusMessage = '';

  /** Late-bound by the status controller: notify the parent, reload status, optionally reload branches. */
  afterMutation: (refreshBranchState: boolean) => Promise<void> = async () => {};

  grouped = $derived(groupStackGitEntries(this.status?.entries ?? []));
  stagedEntries = $derived(this.grouped.staged);
  unstagedEntries = $derived(this.grouped.unstaged);
  canCommit = $derived(canCommitGitStatus(this.status));
  hasDirtyWorkingTree = $derived(this.grouped.totalCount > 0);
  gitMutationBlocked = $derived(this.operationBusy || this.pendingChangeRowPaths.size > 0);
  currentBranchLabel = $derived(this.status?.branch ?? 'Detached');

  constructor(readonly host: GitPanelHost, initialStatus: StackGitStatus | null = null) {
    this.status = initialStatus;
  }

  get folderPath() {
    return this.host.folderPath();
  }

  /** A response may publish only if nothing newer started and the folder it was requested for is still shown. */
  fresh(latest: Latest, token: LatestToken, requestFolder: string) {
    return latest.isCurrent(token) && requestFolder === this.host.folderPath();
  }

  /** Retire every in-flight read; a response that lands afterwards publishes nothing. */
  retireAll() {
    for (const latest of Object.values(this.latest)) latest.retire();
  }

  /** Surface a rejection from fire-and-forget work instead of leaving it unhandled. */
  detach(work: Promise<unknown>, fallback = 'Git operation failed') {
    work.catch((error) => {
      this.errorMessage = errorText(error, fallback);
    });
  }

  clearMessages() {
    this.errorMessage = '';
    this.statusMessage = '';
  }

  openConfirm(next: PendingGitConfirm) {
    this.pendingConfirmFocusOrigin = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    this.pendingConfirm = next;
  }

  beginOperation(label: string) {
    this.operationBusy = true;
    this.operationState = 'active';
    this.operationLabel = label;
    this.operationOutput = '';
    this.operationErrorDetail = '';
    this.operationRefreshWarning = '';
    this.errorMessage = '';
  }

  completeOperation(label: string, result: StackGitOperationSummary) {
    this.operationState = 'success';
    this.operationLabel = label;
    this.operationOutput = normalizeOperationOutput(result.output);
    this.operationErrorDetail = '';
    this.operationRefreshWarning = '';
  }

  failOperation(label: string, error: unknown, fallback: string) {
    this.operationState = 'error';
    this.operationLabel = label;
    const legacyDetail = operationErrorMessage(error, `${label} failed`);
    const detail = operationErrorMessage(error, fallback);
    const prefix = `${label} failed`;
    this.operationErrorDetail = detail.startsWith(`${prefix}:`) ? detail : `${label} failed: ${detail}`;
    if (detail === prefix) this.operationErrorDetail = legacyDetail;
    this.errorMessage = this.operationErrorDetail;
  }

  /** Run one mutating Git command with the busy banner, then reload what it changed. */
  async runOperation(
    activeLabel: string,
    successLabel: string,
    fallback: string,
    action: () => Promise<StackGitOperationSummary>,
    refreshBranchState = false
  ) {
    if (this.gitMutationBlocked) return;
    this.beginOperation(activeLabel);
    await tick();
    try {
      const result = await action();
      this.statusMessage = result.summary;
      this.completeOperation(successLabel, result);
      try {
        await this.afterMutation(refreshBranchState);
      } catch (refreshError) {
        this.operationRefreshWarning = operationErrorMessage(refreshError, 'Refresh warning');
      }
    } catch (error) {
      this.failOperation(activeLabel, error, fallback);
    } finally {
      this.operationBusy = false;
    }
  }
}
