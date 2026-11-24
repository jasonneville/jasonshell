<script lang="ts">
  import { canStageGitSelection, canUnstageGitSelection } from '../../lib/stackGitPanelState';
  import type { StackGitFileStatus } from '../../lib/stackPopup';
  import GitDiffDrawer from './GitDiffDrawer.svelte';
  import GitFileStats from './GitFileStats.svelte';
  import GitPathLabel from './GitPathLabel.svelte';
  import type { GitDiffController } from './gitDiffController.svelte';
  import {
    canDiscardEntry,
    changeGroupFileId,
    changeGroupLabel,
    changeRowStats,
    gitStatusLabel,
    gitStatusSymbol,
    statusBadgeClass
  } from './gitFormat';
  import type { GitPanelCore } from './gitPanelCore.svelte';
  import type { GitStatusController } from './gitStatusController.svelte';
  import type { StackGitChangeGroup } from './types';

  type Props = { group: StackGitChangeGroup; core: GitPanelCore; status: GitStatusController; diff: GitDiffController };
  let { group, core, status, diff }: Props = $props();

  let staged = $derived(group === 'staged');
  let entries = $derived(staged ? core.stagedEntries : core.unstagedEntries);
  let count = $derived(staged ? core.grouped.stagedCount : core.grouped.unstagedCount);
  let collapsed = $derived(status.collapsedGroups.has(group));
  let title = $derived(staged ? 'Staged' : 'Unstaged');
  let rowActionLabel = $derived(staged ? 'Unstage' : 'Stage');

  function drawerShownFor(entry: StackGitFileStatus) {
    return diff.drawerOpen && status.selectedPaths.includes(entry.path) && diff.drawerStaged === staged;
  }

  function bulk() {
    const paths = entries.map((entry) => entry.path);
    core.detach(staged ? status.unstagePaths(paths) : status.stagePaths(paths));
  }

  function rowKeydown(event: KeyboardEvent, entry: StackGitFileStatus) {
    if (event.key === 'Enter') {
      event.preventDefault();
      status.openChangeDiff(entry, staged);
      return;
    }
    if (event.key === ' ') {
      event.preventDefault();
      status.handleChangeRowAction(entry, group);
    }
  }

  function contextMenu(event: MouseEvent, entry: StackGitFileStatus) {
    event.preventDefault();
    event.stopPropagation();
    status.openIgnoreMenu(event, entry);
  }
</script>

<section id={`stack-git-${group}-changes`} class="stack-git-change-group" role="listitem" aria-label={`${title} changes`}>
  <div class="stack-git-history-commit">
    <div class="stack-git-row-shell">
      <div class="stack-git-change-group-shell">
        <button
          type="button"
          class="stack-git-change-group__bulk"
          aria-label={staged ? 'Unstage all staged files' : 'Stage all unstaged files'}
          title={staged ? 'Unstage all' : 'Stage all'}
          disabled={!(staged ? canUnstageGitSelection(entries) : canStageGitSelection(entries)) || core.gitMutationBlocked}
          onclick={bulk}
        >{staged ? '−' : '+'}</button>
        <button type="button" class="stack-git-stream-row stack-git-change-group-row" aria-expanded={!collapsed} aria-controls={`stack-git-change-group-files-${group}`} onclick={() => status.toggleGroup(group)}>
          <span class="stack-git-change-group-row__title">{changeGroupLabel(title, count)}</span>
          <span aria-hidden="true" class="stack-git-history-file__chevron"></span>
        </button>
      </div>
    </div>
    {#if !collapsed}
      <div id={`stack-git-change-group-files-${group}`} class="stack-git-history-files stack-git-change-group-files" role="list" aria-label={`${title} changes files`}>
        {#each entries as entry, entryIndex (entry.path + (staged ? (entry.unstaged ? '-both-staged' : '-staged') : (entry.staged ? '-both-unstaged' : '-unstaged')))}
          {@const stats = changeRowStats(entry, group)}
          <div class="stack-git-history-file-shell stack-git-change-group-file-shell" role="listitem">
            <button
              type="button"
              class="stack-git-change-row__action stack-git-change-group-file__action"
              aria-label={rowActionLabel}
              title={rowActionLabel}
              disabled={core.operationBusy || core.pendingChangeRowPaths.has(entry.path)}
              onclick={() => status.handleChangeRowAction(entry, group)}
            >{staged ? '−' : '+'}</button>
            <!-- svelte-ignore a11y_no_noninteractive_element_to_interactive_role -->
            <div
              class="stack-git-history-file stack-git-change-group-file"
              role="button"
              tabindex="0"
              aria-expanded={drawerShownFor(entry)}
              aria-controls={changeGroupFileId(staged, entryIndex)}
              onclick={() => status.openChangeDiff(entry, staged)}
              onkeydown={(event) => rowKeydown(event, entry)}
              oncontextmenu={staged ? undefined : (event) => contextMenu(event, entry)}
            >
              <span class={statusBadgeClass(entry.status)} aria-label={gitStatusLabel(entry.status)}>{gitStatusSymbol(entry.status)}</span>
              <GitPathLabel path={entry.relativePath} />
              <GitFileStats label="Changes" additions={stats.additions} deletions={stats.deletions} />
              <span class="stack-git-history-file__chevron" aria-hidden="true"></span>
            </div>
            {#if !staged && canDiscardEntry(entry)}
              <button type="button" class="stack-git-change-row__discard stack-git-change-group-file__discard" aria-label="Discard" title={`Discard ${entry.relativePath}`} disabled={core.gitMutationBlocked} onclick={() => status.discardPaths([entry])}>↺</button>
            {/if}
            {#if drawerShownFor(entry) && entry.path === status.selectedPaths[0]}
              <GitDiffDrawer id={changeGroupFileId(staged, entryIndex)} file={entry.relativePath} {diff} mode="live" />
            {/if}
          </div>
        {/each}
      </div>
    {/if}
  </div>
</section>
