<script lang="ts">
  import './CommandPanelSurface.css';
  import { onMount } from 'svelte';
  import { Button, IconButton, InlineStatus, panelEnter, panelExit, Tabs } from '../ui';
  import ContextMenu from './ContextMenu.svelte';
  import ContextMenuItem from './ContextMenuItem.svelte';
  import CommandEditorView from '../features/command-panel/CommandEditorView.svelte';
  import CommandInputRequest from '../features/command-panel/CommandInputRequest.svelte';
  import CommandList from '../features/command-panel/CommandList.svelte';
  import CommandRunList from '../features/command-panel/CommandRunList.svelte';
  import { CommandPanelController, type CommandPanelTab } from '../features/command-panel/commandPanelController.svelte';

  // Composition only: state and behaviour live in the controllers under src/features/command-panel.
  const panel = new CommandPanelController();
  const { reorder, history } = panel;
  onMount(() => panel.mount());

  const paneTabs = [
    { id: 'configuration', label: 'Configuration' },
    { id: 'previousRuns', label: 'Previous runs' }
  ] as const satisfies readonly { id: CommandPanelTab; label: string }[];
</script>

<svelte:window onclick={panel.dismissContextMenu} onkeydown={panel.dismissContextMenuOnEscape} />
<svelte:document onvisibilitychange={panel.handleVisibilityChange} />

<div
  bind:this={panel.panelElement}
  class="command-panel"
  {@attach panelEnter()}
  {@attach panelExit()}
  id="command-panel"
  role="dialog"
  tabindex="-1"
  aria-labelledby="command-panel-title"
  style={`--command-list-width: ${panel.listWidth}px; --quick-command-transcript-font-size: ${history.transcriptFontSize}px`}
  onscrollcapture={history.handleTranscriptScroll}
  onwheelcapture={history.markTranscriptScrollIntent}
  onpointerdowncapture={history.markTranscriptScrollIntent}
  onkeydowncapture={history.markTranscriptScrollIntent}
  onpointerupcapture={history.endTranscriptPointerScroll}
  onpointercancelcapture={history.endTranscriptPointerScroll}
  onpointermove={panel.resizeList}
  onpointerup={panel.stopListResize}
  onpointercancel={panel.cancelListResize}
>
  <header class="command-panel-header">
    <h1 id="command-panel-title">Quick Commands</h1>
    <IconButton label="Close quick commands" icon="close" class="command-panel-close-button" onclick={panel.closePanel} />
  </header>
  {#if panel.panelError}<InlineStatus tone="error">{panel.panelError}</InlineStatus>{/if}
  {#if history.pendingError}<InlineStatus tone="error">{history.pendingError}</InlineStatus>{/if}
  <p class="command-order-live-region" aria-live="polite" aria-atomic="true">{reorder.liveMessage}</p>
  <section class="command-panel-layout">
    <CommandList {panel} />
    <button class="command-list-resize-grip" type="button" aria-label="Resize saved commands pane" onpointerdown={panel.startListResize}></button>
    <section class="command-editor" aria-label="Command editor">
      <div class="command-pane-header">
        {#if panel.activeTab === 'previousRuns'}
          <IconButton label="Open artifact folder" icon="folder" class="command-icon-button command-artifact-open-button" disabled={panel.artifactOpenBusy || panel.structuralPending || !panel.selectedSavedCommand?.artifactLocation} onclick={() => void panel.openSelectedArtifactLocation()} />
        {:else}
          <div><p>Details</p><h2>{panel.editor.id ? panel.editor.label : 'New command'}</h2></div>
        {/if}
        <Tabs class="command-pane-tabs" label="Quick command panels" tabs={paneTabs} value={panel.activeTab} activation="manual" panelId={(id) => id === 'configuration' ? 'command-panel-configuration' : 'command-panel-previous-runs'} onchange={panel.selectPaneTab} />
      </div>
      <CommandInputRequest {panel} />
      {#if panel.activeTab === 'configuration'}
        <CommandEditorView {panel} />
      {:else}
        <CommandRunList {panel} />
      {/if}
    </section>
  </section>
  {#if panel.contextEntry}
    <ContextMenu bind:element={panel.contextMenuElement} className="command-context-menu" style={`left: ${panel.contextMenuPosition.x}px; top: ${panel.contextMenuPosition.y}px`}>
      <ContextMenuItem bind:element={panel.contextMenuFirstAction} icon="preview" onClick={panel.showHistory}>View output history</ContextMenuItem>
      <ContextMenuItem icon="drive_file_rename" onClick={panel.editContextEntry}>Edit command</ContextMenuItem>
      <ContextMenuItem icon="file_copy" onClick={panel.duplicateContextEntry}>Duplicate command</ContextMenuItem>
    </ContextMenu>
  {/if}
  {#if panel.deleteConfirmation}
    <!-- svelte-ignore a11y_click_events_have_key_events -->
    <div class="delete-confirm-backdrop" role="presentation" onclick={(event) => event.stopPropagation()}>
      <div bind:this={panel.deleteDialogElement} class="delete-confirm-dialog" role="alertdialog" tabindex="-1" aria-modal="true" aria-labelledby="command-delete-confirm-title" aria-describedby="command-delete-confirm-message" onkeydown={panel.handleDeleteConfirmationKeydown}>
        <h2 id="command-delete-confirm-title">Confirm Delete</h2>
        <p id="command-delete-confirm-message">Delete quick command “{panel.deleteConfirmation.label}”? This cannot be undone.</p>
        <div class="delete-confirm-actions">
          <Button size="lg" disabled={panel.deleteBusy} onclick={panel.cancelDeleteEntry}>Cancel</Button>
          <Button size="lg" variant="danger" class="danger" disabled={panel.deleteBusy} onclick={() => void panel.confirmDeleteEntry()}>Delete</Button>
        </div>
      </div>
    </div>
  {/if}
</div>
