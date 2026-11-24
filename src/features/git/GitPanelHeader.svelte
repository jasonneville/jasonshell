<script lang="ts">
  import MaterialSymbolIcon from '../../components/icons/MaterialSymbolIcon.svelte';
  import GitBranchDropdown from './GitBranchDropdown.svelte';
  import type { GitPanelController } from './gitPanelController.svelte';
  import type { StackGitView } from './types';

  let { panel }: { panel: GitPanelController } = $props();
  const { core, status } = $derived(panel);

  const tabs: { view: StackGitView; label: string }[] = [
    { view: 'changes', label: 'Changes' },
    { view: 'history', label: 'History' },
    { view: 'stashes', label: 'Stashes' },
    { view: 'branches', label: 'Branches' }
  ];
</script>

<header class="stack-git-panel-header">
  <div class="stack-git-panel-row stack-git-panel-row--primary">
    <GitBranchDropdown {panel} />

    <div class="stack-git-panel-header-actions">
      <button type="button" class="stack-git-icon-button" aria-label="Refresh git panel" title="Refresh" onclick={() => core.detach(status.refreshAll())}>↻</button>
      <button type="button" class="stack-git-icon-button" aria-label="Close git panel" title="Close" onclick={() => panel.closePanel()}><MaterialSymbolIcon name="close" /></button>
    </div>
  </div>

  <div class="stack-git-panel-row stack-git-panel-row--secondary">
    {#if core.status && (core.status.ahead != null || core.status.behind != null)}
      <span class="stack-git-upstream-pill" aria-label="Upstream status">
        {#if core.status.ahead || core.status.behind}
          {core.status.ahead ? `↑${core.status.ahead}` : ''}{core.status.ahead && core.status.behind ? ' ' : ''}{core.status.behind ? `↓${core.status.behind}` : ''}
        {:else}
          Synced
        {/if}
      </span>
    {/if}

    <div class="stack-git-sync-actions" aria-label="Git sync actions">
      <button type="button" class="stack-git-icon-button" disabled={!core.status || core.gitMutationBlocked} aria-label="Fetch" title="Fetch" onclick={() => core.detach(status.sync('fetch'))}>↓</button>
      <button type="button" class="stack-git-icon-button" disabled={!core.status || core.gitMutationBlocked} aria-label="Pull" title="Pull" onclick={() => core.detach(status.sync('pull'))}>⇣</button>
      <button type="button" class="stack-git-icon-button" disabled={!core.status || core.gitMutationBlocked} aria-label="Push" title="Push" onclick={() => core.detach(status.sync('push'))}>⇡</button>
    </div>

    <div class="stack-git-view-tabs" role="tablist" aria-label="Repository views">
      {#each tabs as tab (tab.view)}
        <button type="button" role="tab" aria-selected={core.activeView === tab.view} tabindex={core.activeView === tab.view ? 0 : -1} class={{ active: core.activeView === tab.view }} onclick={() => panel.handleTabChange(tab.view)}>{tab.label}</button>
      {/each}
    </div>
  </div>
</header>
