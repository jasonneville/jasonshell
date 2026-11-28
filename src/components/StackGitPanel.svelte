<script lang="ts">
  import { untrack } from 'svelte';
  import './StackGitPanel.css';
  import StackConfirmDialog from './StackConfirmDialog.svelte';
  import GitBranchesView from '../features/git/GitBranchesView.svelte';
  import GitChangesView from '../features/git/GitChangesView.svelte';
  import GitCommitForm from '../features/git/GitCommitForm.svelte';
  import GitHistoryView from '../features/git/GitHistoryView.svelte';
  import GitIgnoreFlow from '../features/git/GitIgnoreFlow.svelte';
  import GitOperationStatus from '../features/git/GitOperationStatus.svelte';
  import GitPanelHeader from '../features/git/GitPanelHeader.svelte';
  import GitStashesView from '../features/git/GitStashesView.svelte';
  import { describeTrustReasons } from '../features/git/gitFormat';
  import { GitPanelController } from '../features/git/gitPanelController.svelte';
  import type { StackGitChangeFilter } from '../features/git/types';
  import type { StackGitStatus } from '../lib/stackPopup';

  type Props = {
    folderPath?: string;
    initialStatus?: StackGitStatus | null;
    initialChangeFilter?: StackGitChangeFilter;
    onClose?: (() => void) | null;
    onRefresh?: (() => void) | null;
  };
  let { folderPath = '', initialStatus = null, initialChangeFilter = 'all', onClose = null, onRefresh = null }: Props = $props();

  // The controllers read the props through getters, so every async continuation sees the live folder.
  const panel = new GitPanelController(
    {
      folderPath: () => folderPath,
      initialChangeFilter: () => initialChangeFilter,
      onClose: () => onClose?.(),
      onRefresh: () => onRefresh?.()
    },
    untrack(() => initialStatus)
  );
  const { core, diff, history, stashes, branches, status } = panel;

  const viewLabels = { changes: 'Git changes', history: 'Git history', stashes: 'Git stashes', branches: 'Git branches' } as const;

  // A new folder retires every in-flight read before the next status load starts.
  $effect.pre(() => {
    const folder = folderPath;
    untrack(() => panel.folderChanged(folder));
  });

  $effect(() => {
    if (!folderPath) return;
    untrack(() => core.detach(status.refresh(), 'Git status unavailable'));
  });

  // Selection invariants that must hold whenever the status or the visible tab changes.
  $effect.pre(() => {
    void initialChangeFilter;
    untrack(() => status.applyFilterChange());
  });
  $effect.pre(() => {
    if (core.status && core.activeView === 'changes') untrack(() => status.ensureSelection());
  });
  $effect.pre(() => {
    if (core.status && core.activeView === 'stashes') untrack(() => stashes.ensureSelection());
  });
  $effect.pre(() => {
    if (core.status && core.activeView === 'branches') untrack(() => branches.ensureSelection());
  });

  /** Stack mouse back/forward. Public contract used by StackPopupSurface. */
  export function handleMouseNavigation(direction: -1 | 1): 'consumed' | 'unhandled' {
    return panel.handleMouseNavigation(direction);
  }
</script>

<svelte:window onkeydown={(event) => panel.handleEscape(event)} onpointerdown={(event) => panel.handlePointerdown(event)} />

<section class="stack-git-panel" aria-label="Git panel" aria-busy={core.statusLoading || core.viewLoading || core.branchLoading || diff.loading || core.gitMutationBlocked ? 'true' : 'false'}>
  <GitPanelHeader {panel} />
  <GitOperationStatus {core} />

  <div class="stack-git-panel-content">
    <section class="stack-git-panel-scroll" aria-label={viewLabels[core.activeView]}>
      {#if core.activeView === 'changes'}
        <GitChangesView {core} {status} {diff} />
      {:else if core.activeView === 'history'}
        <GitHistoryView {core} {history} {diff} />
      {:else if core.activeView === 'stashes'}
        <GitStashesView {core} {stashes} {diff} />
      {:else}
        <GitBranchesView {core} {branches} />
      {/if}
    </section>
  </div>

  {#if core.activeView === 'changes'}
    <GitCommitForm {core} {status} {stashes} />
  {/if}

  <GitIgnoreFlow {core} {status} />

  {#if core.pendingConfirm}
    <StackConfirmDialog
      title={core.pendingConfirm.title}
      message={core.pendingConfirm.message}
      confirmLabel="Confirm"
      tone="danger"
      busy={core.gitMutationBlocked}
      initialFocus="cancel"
      returnFocus={core.pendingConfirmFocusOrigin}
      onCancel={() => void panel.closePending()}
      onConfirm={() => core.detach(panel.confirmPending())}
    />
  {/if}

  {#if core.pendingTrust}
    <StackConfirmDialog
      title="Trust this repository?"
      message={describeTrustReasons(core.pendingTrust.reasons)}
      confirmLabel="Trust and run"
      busy={core.trustBusy}
      initialFocus="cancel"
      returnFocus={core.pendingConfirmFocusOrigin}
      onCancel={() => core.cancelTrust()}
      onConfirm={() => core.detach(core.confirmTrust())}
    />
  {/if}
</section>
