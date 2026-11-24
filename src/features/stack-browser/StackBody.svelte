<script lang="ts">
  import MeltActionButton from '../../components/melt/MeltActionButton.svelte';
  import StackDetailsGrid from './StackDetailsGrid.svelte';
  import type { StackPopup } from './popupHub.svelte';

  let { popup }: { popup: StackPopup } = $props();
  // svelte-ignore state_referenced_locally
  const { core, panes, exit, git } = popup;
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
  <StackDetailsGrid {popup} />
{/if}
