import { tick } from 'svelte';
import type { StackGitBranches } from '../../lib/stackPopup';
import type { GitApi } from './gitApi';
import { errorText, isCurrentBranch, normalizeBranchLabel, operationErrorMessage } from './gitFormat';
import type { GitPanelCore } from './gitPanelCore.svelte';
import type { PendingGitConfirm, StackGitBranchRow } from './types';

/** Branch list, the header dropdown, checkout, create and delete. */
export class GitBranchController {
  branches = $state.raw<StackGitBranchRow[]>([]);
  selectedName = $state('');
  /** Free-text target of the Branches tab's checkout form. */
  draft = $state('');
  newBranchDraft = $state('');
  newBranchSource = $state('');
  dropdownMaxHeight = $state<string | null>(null);
  deleteErrorBranchName = $state('');
  deleteErrorMessage = $state('');
  deleteInProgress = false;

  pickerElement = $state.raw<HTMLDivElement | null>(null);
  pickerButton = $state.raw<HTMLButtonElement | null>(null);
  dropdownElement = $state.raw<HTMLDivElement | null>(null);

  #open = $state(false);

  local = $derived(this.branches.filter((branch) => !branch.remote));
  remote = $derived(this.branches.filter((branch) => branch.remote));
  sourceBranches = $derived([...this.local, ...this.remote]);

  constructor(private readonly core: GitPanelCore, private readonly api: GitApi) {}

  get dropdownOpen() {
    return this.#open;
  }

  set dropdownOpen(open: boolean) {
    this.#open = open;
    if (!open) this.dropdownMaxHeight = null;
  }

  reset() {
    this.branches = [];
    this.dropdownOpen = false;
    this.selectedName = '';
  }

  closeDropdown() {
    this.dropdownOpen = false;
  }

  toggleDropdown() {
    this.dropdownOpen = !this.dropdownOpen;
    if (this.dropdownOpen) {
      this.syncNewBranchSource();
      this.core.detach(this.refresh(), 'Git branches unavailable');
      void tick().then(() => this.updateDropdownMaxHeight());
    }
  }

  /** The create form always offers a source that exists, defaulting to the current branch. */
  syncNewBranchSource() {
    if (!this.dropdownOpen) return;
    if (!this.newBranchSource || !this.sourceBranches.some((branch) => branch.name === this.newBranchSource)) {
      this.newBranchSource = this.core.status?.branch ?? this.sourceBranches[0]?.name ?? '';
    }
  }

  updateDropdownMaxHeight() {
    if (!this.dropdownOpen || !this.dropdownElement || !this.pickerElement) {
      this.dropdownMaxHeight = null;
      return;
    }
    const dropdownTop = this.dropdownElement.getBoundingClientRect().top;
    const panelBottom = this.pickerElement.closest<HTMLElement>('.stack-git-panel')?.getBoundingClientRect().bottom ?? window.innerHeight;
    const availableHeight = Math.max(0, Math.floor(Math.min(panelBottom, window.innerHeight) - dropdownTop));
    this.dropdownMaxHeight = `${availableHeight}px`;
  }

  async refresh(resetSelection = false) {
    const latest = this.core.latest.branch;
    const token = latest.begin();
    const folder = this.core.folderPath;
    const status = this.core.status;
    if (!status || !folder) return;
    this.core.branchLoading = true;
    try {
      const next = await this.api.stackGitBranches(folder);
      if (!this.core.fresh(latest, token, folder)) return;
      this.branches = next.branches;
      const nextSources = [...next.branches.filter((branch) => !branch.remote), ...next.branches.filter((branch) => branch.remote)];
      if (resetSelection) {
        this.selectedName = next.currentBranch ?? status.branch ?? this.branches[0]?.name ?? '';
        this.newBranchSource = this.selectedName;
      } else if (!this.newBranchSource || !nextSources.some((branch) => branch.name === this.newBranchSource)) {
        this.newBranchSource = next.currentBranch ?? status.branch ?? nextSources[0]?.name ?? '';
      }
      if (resetSelection && next.currentBranch && this.core.status) {
        this.core.status = { ...this.core.status, branch: next.currentBranch };
      }
      if (!this.selectedName || !this.branches.some((branch) => branch.name === this.selectedName)) {
        this.selectedName = next.currentBranch ?? status.branch ?? this.branches[0]?.name ?? '';
      }
      this.deleteErrorBranchName = '';
      this.deleteErrorMessage = '';
      this.ensureSelection();
    } catch (error) {
      if (this.core.fresh(latest, token, folder)) this.core.errorMessage = errorText(error, 'Git branches unavailable');
    } finally {
      if (this.core.fresh(latest, token, folder)) this.core.branchLoading = false;
    }
  }

  ensureSelection() {
    if (!this.selectedName && this.branches.length) this.selectedName = this.core.status?.branch ?? this.branches[0].name;
  }

  select(branch: string) {
    this.selectedName = branch;
    this.draft = branch;
  }

  clearDeleteError() {
    this.deleteErrorBranchName = '';
    this.deleteErrorMessage = '';
  }

  private matchLocalBranchName(branchName: string) {
    const tail = branchName.replace(/^(?:refs\/)?remotes\/[^/]+\//, '').replace(/^refs\/heads\//, '');
    return this.local.find((branch) => normalizeBranchLabel(branch) === tail)?.name ?? branchName;
  }

  private applyCheckedOut(branchName: string) {
    if (!this.core.status) return;
    this.core.status = { ...this.core.status, branch: branchName };
    this.selectedName = branchName;
    this.newBranchSource = branchName;
    this.draft = branchName;
  }

  async checkout(branch: string) {
    if (!branch || this.core.gitMutationBlocked || !this.core.status) return;
    if (this.core.hasDirtyWorkingTree) {
      this.core.openConfirm({
        kind: 'checkout',
        title: 'Checkout dirty branch?',
        message: this.core.dirtyCheckoutWarning || 'Dirty checkout warning: branch switches may overwrite local changes.',
        branchName: branch
      });
      return;
    }
    await this.confirmCheckout(branch);
  }

  async confirmCheckout(requested: string) {
    if (!requested || this.core.gitMutationBlocked) return;
    this.clearDeleteError();
    const branch = this.matchLocalBranchName(requested);
    this.core.beginOperation('Checking out');
    await tick();
    try {
      const result = await this.api.stackGitCheckoutBranch(this.core.folderPath, branch);
      this.applyCheckedOut(branch);
      this.core.statusMessage = result.summary;
      this.draft = '';
      this.dropdownOpen = false;
      this.core.completeOperation('Checked out', result);
      await this.core.afterMutation(true);
    } catch (error) {
      this.core.failOperation('Checking out', error, 'Checkout failed');
    } finally {
      this.core.operationBusy = false;
    }
  }

  async create() {
    const name = this.newBranchDraft.trim();
    if (!name || this.core.gitMutationBlocked || !this.core.status) return;
    this.clearDeleteError();
    if (this.core.hasDirtyWorkingTree) {
      this.core.openConfirm({
        kind: 'create-branch',
        title: 'Create branch in dirty tree?',
        message: `Create branch "${name}" from "${this.newBranchSource || this.core.currentBranchLabel}"? ${this.core.dirtyCheckoutWarning || 'Dirty checkout warning: creating a branch may affect local changes.'}`,
        branchName: name,
        sourceBranch: this.newBranchSource || undefined
      });
      return;
    }
    await this.runCreate(name, this.newBranchSource || undefined);
  }

  private runCreate(name: string, sourceBranch: string | undefined) {
    return this.core.runOperation('Creating branch', 'Branch created', 'Branch creation failed', async () => {
      const result = await this.api.stackGitCreateBranch(this.core.folderPath, name, true, sourceBranch);
      this.applyCheckedOut(name);
      this.newBranchDraft = '';
      this.dropdownOpen = false;
      return result;
    }, true);
  }

  confirmCreate(action: PendingGitConfirm & { branchName: string }) {
    return this.runCreate(action.branchName, action.sourceBranch);
  }

  /** Ask before force-deleting a local branch (and its linked worktree, when it has one). */
  requestDelete(branch: StackGitBranches['branches'][number]) {
    if (branch.remote || isCurrentBranch(branch, this.core.currentBranchLabel) || this.core.gitMutationBlocked) return;
    const branchName = normalizeBranchLabel(branch);
    const row = branch as StackGitBranchRow;
    this.core.openConfirm({
      kind: 'delete-branch',
      title: row.checkedOutElsewhere ? 'Delete worktree and branch?' : 'Delete local branch?',
      message: row.checkedOutElsewhere
        ? `Force delete local branch "${branchName}" and permanently remove its linked worktree directory "${row.checkedOutElsewherePath}". Uncommitted worktree changes and unmerged branch commits will be lost.`
        : `Force delete local branch "${branchName}"? Unmerged commits will be lost.`,
      branchName,
      force: true,
      removeWorktree: row.checkedOutElsewhere,
      worktreePath: row.checkedOutElsewherePath ?? undefined
    });
  }

  async confirmDelete(action: PendingGitConfirm & { branchName: string }) {
    const branchName = action.branchName;
    this.deleteInProgress = true;
    this.branches = this.branches.filter((branch) => branch.name !== branchName);
    await this.core.runOperation('Deleting branch', 'Branch deleted', 'Branch deletion failed', async () => {
      const result = await this.api.stackGitDeleteBranch(
        this.core.folderPath,
        branchName,
        action.force ?? false,
        action.removeWorktree ?? false,
        action.worktreePath
      );
      this.clearDeleteError();
      return result;
    }, true);
    if (this.core.operationState === 'error') {
      this.deleteErrorBranchName = branchName;
      this.deleteErrorMessage = operationErrorMessage(new Error(this.core.operationErrorDetail), 'Git branch deletion failed');
      await this.refresh(true);
    }
    this.deleteInProgress = false;
    if (this.deleteErrorBranchName === branchName) {
      await tick();
      this.deleteFocusFallback(branchName)?.focus();
    } else {
      await this.focusPickerButton();
    }
  }

  private deleteFocusTarget(branchName: string, force = false) {
    const attr = force ? 'data-stack-git-branch-force-delete' : 'data-stack-git-branch-delete';
    return Array.from(this.pickerElement?.querySelectorAll<HTMLButtonElement>(`[${attr}]`) ?? []).find(
      (button) => button.dataset[force ? 'stackGitBranchForceDelete' : 'stackGitBranchDelete'] === branchName
    ) ?? null;
  }

  private deleteFocusFallback(branchName: string) {
    return this.deleteFocusTarget(branchName, true) ?? this.deleteFocusTarget(branchName, false);
  }

  async focusDeleteTarget(branchName: string, force = false) {
    await tick();
    this.deleteFocusTarget(branchName, force)?.focus();
  }

  async focusPickerButton() {
    await tick();
    if (this.pickerButton?.isConnected && !this.pickerButton.disabled) this.pickerButton.focus();
  }
}
