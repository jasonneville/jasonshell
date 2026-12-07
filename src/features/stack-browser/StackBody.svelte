<script lang="ts">
  import { untrack } from 'svelte';
  import MeltActionButton from '../../components/melt/MeltActionButton.svelte';
  import StackDetailsGrid from './StackDetailsGrid.svelte';
  import StackSpreadView from './StackSpreadView.svelte';
  import type { StackPopup } from './popupHub.svelte';

  let { popup }: { popup: StackPopup } = $props();
  // svelte-ignore state_referenced_locally
  const { core, panes, exit, git, spread, viewport } = popup;

  // Details re-measures its rows when a view switch or an Auto flip brings it back.
  $effect(() => {
    if (spread.resolved === 'details') untrack(() => viewport.updateSoon());
  });
</script>

{#if core.editorPath}
  {#if panes.EditorPane}
    {@const Editor = panes.EditorPane}
    <Editor bind:this={panes.textEditor} path={core.editorPath} onDirtyChange={exit.handleDirtyChange} onDismiss={exit.requestClose} onSaved={git.editorSaved} />
  {:else if panes.editorError}
    <div class="empty-stack surface-state error" role="alert" tabindex="-1" {@attach panes.focusPlaceholder}>
      <span>Couldn't load the editor. Loading failed.</span>
      <MeltActionButton onClick={panes.loadEditorPane}>Retry</MeltActionButton>
    </div>
  {:else}
    <div class="empty-stack surface-state loading" role="status" aria-label="Loading editor…" tabindex="-1" {@attach panes.focusPlaceholder}>Loading editor…</div>
  {/if}
{:else if core.gitStatusPopupOpen}
  {#if panes.GitPane}
    {@const GitPanel = panes.GitPane}
    <GitPanel
      bind:this={panes.gitPanel}
      folderPath={core.currentPath}
      initialStatus={null}
      initialChangeFilter={git.popupFilter}
      onClose={git.closeStatusPopup}
      onRefresh={git.panelRefresh}
    />
  {:else if panes.gitError}
    <div class="empty-stack surface-state error" role="alert">
      <span>Couldn't load the Git panel. Loading failed.</span>
      <MeltActionButton onClick={panes.loadGitPane}>Retry</MeltActionButton>
    </div>
  {:else}
    <div class="empty-stack surface-state loading" role="status" aria-label="Loading Git panel…">Loading Git panel…</div>
  {/if}
{:else}
  <!-- Auto measures this host; it wraps whichever view is shown. -->
  <div class="stack-view-host" data-stack-view-host {@attach spread.observeHost}>
    {#if spread.resolved === 'spread'}
      <StackSpreadView {popup} />
    {:else if spread.resolved === 'pending'}
      <!-- Auto has not decided yet (host unmeasured or the first folder still loading): neither view flashes. -->
      <div class="empty-stack surface-state loading stack-view-pending" role="status">Loading folder...</div>
    {:else}
      <StackDetailsGrid {popup} />
    {/if}
  </div>
{/if}
