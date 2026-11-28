import { defaultGitApi, type GitApi } from './gitApi';
import { GitBranchController } from './gitBranchController.svelte';
import { GitDiffController } from './gitDiffController.svelte';
import { GitHistoryController } from './gitHistoryController.svelte';
import { GitPanelCore } from './gitPanelCore.svelte';
import { GitStashController } from './gitStashController.svelte';
import { GitStatusController } from './gitStatusController.svelte';
import type { GitPanelHost, PendingGitConfirm, StackGitView } from './types';
import type { StackGitStatus } from '../../lib/stackPopup';

/**
 * Composition root of the Git panel: wires the controllers together and owns what cuts across
 * them: tab changes, confirmation flows, Escape/mouse-back layering and folder changes.
 */
export class GitPanelController {
  readonly core: GitPanelCore;
  readonly diff: GitDiffController;
  readonly history: GitHistoryController;
  readonly stashes: GitStashController;
  readonly branches: GitBranchController;
  readonly status: GitStatusController;

  constructor(host: GitPanelHost, initialStatus: StackGitStatus | null = null, api: GitApi = defaultGitApi) {
    this.core = new GitPanelCore(host, initialStatus, api);
    this.diff = new GitDiffController(this.core, api);
    this.history = new GitHistoryController(this.core, api, this.diff);
    this.stashes = new GitStashController(this.core, api, this.diff);
    this.branches = new GitBranchController(this.core, api);
    this.status = new GitStatusController(this.core, api, this.diff, {
      history: this.history,
      stashes: this.stashes,
      branches: this.branches
    });
  }

  // ----- folder and tabs -----

  /** The folder prop changed: drop every in-flight read and the diff of the old folder. */
  folderChanged(folder: string) {
    if (!this.status.folderChanged(folder)) return;
    this.core.retireAll();
    this.diff.close();
  }

  handleTabChange(view: StackGitView) {
    this.branches.closeDropdown();
    if (this.core.activeView === 'changes' && view !== 'changes') this.diff.close();
    this.core.activeView = view;
    if (view === 'changes') {
      this.status.ensureSelection();
      if (this.diff.drawerOpen) this.core.detach(this.status.refreshChangesDiff());
    } else if (view === 'history') {
      this.core.detach(this.history.refresh());
    } else if (view === 'stashes') {
      this.stashes.ensureSelection();
      this.core.detach(this.stashes.refresh());
    } else {
      this.branches.ensureSelection();
      this.core.detach(this.branches.refresh());
    }
  }

  closePanel() {
    this.branches.closeDropdown();
    this.core.host.onClose();
  }

  // ----- confirmations -----

  async confirmPending() {
    const core = this.core;
    if (core.gitMutationBlocked) return;
    const action = core.pendingConfirm;
    void this.closePending();
    if (!action) return;

    if (action.kind === 'discard' && action.paths) return this.status.confirmDiscard(action.paths);
    if (action.kind === 'stash-pop' && action.stashRef) return this.stashes.confirmPop(action.stashRef);
    if (action.kind === 'stash-drop' && action.stashRef) return this.stashes.confirmDrop(action.stashRef);
    if (action.kind === 'checkout' && action.branchName) return this.branches.confirmCheckout(action.branchName);
    if (action.kind === 'delete-branch' && hasBranchName(action)) return this.branches.confirmDelete(action);
    if (action.kind === 'create-branch' && hasBranchName(action)) return this.branches.confirmCreate(action);
  }

  async closePending() {
    const action = this.core.pendingConfirm;
    if (action?.kind === 'delete-branch') this.core.pendingConfirmFocusOrigin = null;
    this.core.pendingConfirm = null;
    if (action?.kind === 'delete-branch' && action.branchName) {
      if (this.branches.deleteErrorBranchName === action.branchName) {
        await this.branches.focusDeleteTarget(action.branchName, Boolean(action.force));
      } else {
        await this.branches.focusPickerButton();
      }
    }
  }

  // ----- dismissal layering -----

  handleEscape(event: KeyboardEvent) {
    if (event.key !== 'Escape') return;
    event.preventDefault();
    event.stopImmediatePropagation();
    const { core, status, branches, history, stashes, diff } = this;
    if (status.ignoreMenu || status.ignoreConfirmOpen) return status.closeIgnoreUi();
    if (core.pendingTrust) return core.cancelTrust();
    if (core.pendingConfirm) {
      void this.closePending();
      return;
    }
    if (branches.dropdownOpen) return branches.closeDropdown();
    if (history.selectedFilePath) {
      history.selectedFilePath = '';
      diff.clearText();
      return;
    }
    if (stashes.selectedFilePath) {
      stashes.selectedFilePath = '';
      diff.clearText();
      return;
    }
    if (history.selectedHash) return history.clearCommit();
    if (stashes.selectedRef) return stashes.clearSelection();
    if (diff.drawerOpen) return diff.close();
    this.closePanel();
  }

  /** Mouse back/forward. Resolves the rendered layers before outside-pointer handlers can dismiss them. */
  handleMouseNavigation(direction: -1 | 1): 'consumed' | 'unhandled' {
    const { core, status, branches, history, stashes, diff } = this;
    if (core.pendingTrust) {
      if (direction === -1) core.cancelTrust();
      return 'consumed';
    }
    if (core.pendingConfirm) {
      if (direction === -1 && !core.gitMutationBlocked) void this.closePending();
      return 'consumed';
    }
    if (status.ignoreConfirmOpen) {
      if (direction === -1) status.closeIgnoreUi();
      return 'consumed';
    }
    if (direction === 1) return 'consumed';
    if (status.ignoreMenu) {
      status.closeIgnoreUi();
      return 'consumed';
    }
    if (branches.dropdownOpen) {
      if (!core.gitMutationBlocked) branches.closeDropdown();
      return 'consumed';
    }
    if (core.operationBusy) return 'consumed';
    const view = core.activeView;
    if (view === 'history' && history.selectedFilePath) {
      history.selectedFilePath = '';
      diff.close();
    } else if (view === 'history' && history.selectedHash) {
      history.clearCommit();
      diff.close();
    } else if (view === 'stashes' && stashes.selectedFilePath) {
      stashes.selectedFilePath = '';
      diff.close();
    } else if (view === 'stashes' && stashes.selectedRef) {
      stashes.clearSelection();
      diff.close();
    } else if (
      view === 'changes' && diff.drawerOpen
      && !status.collapsedGroups.has(diff.drawerStaged ? 'staged' : 'unstaged')
      && (diff.drawerStaged ? core.stagedEntries : core.unstagedEntries).some((entry) => entry.path === status.selectedPaths[0])
    ) {
      diff.close();
    } else {
      diff.close();
      this.closePanel();
    }
    return 'consumed';
  }

  /** Window pointer-down: close the ignore menu or the branch dropdown when the press lands outside them. */
  handlePointerdown(event: PointerEvent) {
    const { core, branches } = this;
    this.status.dismissIgnoreMenuFor(event.target);
    if (!branches.dropdownOpen || core.pendingConfirm || core.pendingTrust || branches.deleteInProgress) return;
    const target = event.target as Node | null;
    if (target && branches.pickerElement?.contains(target)) return;
    branches.closeDropdown();
  }

  handlePickerFocusout(event: FocusEvent) {
    const { core, branches } = this;
    if (!branches.dropdownOpen || core.pendingConfirm || core.pendingTrust || branches.deleteInProgress) return;
    const next = event.relatedTarget as Node | null;
    if (next && branches.pickerElement?.contains(next)) return;
    branches.closeDropdown();
  }
}

function hasBranchName(action: PendingGitConfirm): action is PendingGitConfirm & { branchName: string } {
  return typeof action.branchName === 'string' && action.branchName.length > 0;
}
