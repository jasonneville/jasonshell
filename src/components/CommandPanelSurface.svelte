<script lang="ts">
  import './CommandPanelSurface.css';
  import { onMount } from 'svelte';
  import { Button, IconButton, InlineStatus, panelEnter, panelExit, Tabs } from '../ui';
  import ContextMenu from './ContextMenu.svelte';
  import ContextMenuItem from './ContextMenuItem.svelte';
  import CommandEditorView from '../features/command-panel/CommandEditorView.svelte';
  import CommandInputRequest from '../features/command-panel/CommandInputRequest.svelte';
  import CommandList from '../features/command-panel/CommandList.svelte';
  import CommandOutputView from '../features/command-panel/CommandOutputView.svelte';
  import CommandRunList from '../features/command-panel/CommandRunList.svelte';
  import UnsavedChangesDialog from '../features/command-panel/UnsavedChangesDialog.svelte';
  import { CommandPanelController, type CommandPanelTab } from '../features/command-panel/commandPanelController.svelte';
  import { MovablePanelChrome, MovablePanelController, PanelGrabDots, PanelStateChip } from '../ui/movablePanel';
  import { listenPanelGeometryPlaced } from '../lib/panelGeometryIpc';
  import { subscribeAll } from '../ipc/subscriptions';

  // Composition only: state and behaviour live in the controllers under src/features/command-panel.
  const panel = new CommandPanelController();
  const { reorder, history } = panel;
  // The header is the move handle; Rust places the window and remembers the committed spot.
  const movable = new MovablePanelController();
  onMount(() => {
    const unmount = panel.mount();
    const unlisten = subscribeAll([() => listenPanelGeometryPlaced((geometry) => movable.applyPlaced(geometry))]);
    return () => {
      unlisten();
      movable.flush();
      unmount();
    };
  });

  function closePanel() {
    movable.flush();
    panel.closePanel();
  }

  function handleVisibilityChange() {
    // Hidden by Rust (toggle, blur): send a pending keyboard commit now.
    if (document.hidden) movable.flush();
    panel.handleVisibilityChange();
  }

  const paneTabs = [
    { id: 'output', label: 'Output' },
    { id: 'history', label: 'History' },
    { id: 'edit', label: 'Edit' }
  ] as const satisfies readonly { id: CommandPanelTab; label: string }[];

  const selected = $derived(panel.creatingNew ? null : panel.selectedSavedCommand);
  const selectedActive = $derived(selected ? history.activeCommandIds.has(selected.id) : false);
  const selectedStopping = $derived(selected ? history.isCommandStopping(selected.id) : false);
</script>

<svelte:window onclick={panel.menu.dismiss} onkeydown={panel.handleKeydown} />
<svelte:document onvisibilitychange={handleVisibilityChange} />

<div
  bind:this={panel.panelElement}
  class="command-panel"
  {@attach panelEnter()}
  {@attach panelExit()}
  {@attach movable.root}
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
  onpointermove={panel.resize.move}
  onpointerup={panel.resize.stop}
  onpointercancel={panel.resize.cancel}
>
  <header class="command-panel-header" {@attach movable.handle}>
    <PanelGrabDots />
    <h1 id="command-panel-title">Quick Commands</h1>
    <span class="command-panel-header-spacer" aria-hidden="true"></span>
    <PanelStateChip controller={movable} />
    <IconButton label="Close quick commands" icon="close" class="command-panel-close-button" onclick={closePanel} />
  </header>
  {#if panel.panelError}<InlineStatus tone="error">{panel.panelError}</InlineStatus>{/if}
  {#if history.pendingError}<InlineStatus tone="error">{history.pendingError}</InlineStatus>{/if}
  <!-- The panel's one polite live region: reorder moves, "Saved", "Run started". -->
  <p class="command-order-live-region" aria-live="polite" aria-atomic="true">{reorder.liveMessage || panel.announcement}</p>
  <section class="command-panel-layout">
    <CommandList {panel} />
    <!-- The in-panel list divider (not a window resize): named by its text, so it never reads as a window grip. -->
    <button class="command-list-resize-grip" type="button" onpointerdown={panel.resize.start}><span class="command-list-resize-grip-label">Resize saved commands pane</span></button>
    <section class="command-editor" aria-label="Command console">
      <div class="command-pane-header" inert={panel.runForm.isOpen}>
        <Tabs class="command-pane-tabs" label="Quick command panels" tabs={paneTabs} value={panel.activeTab} activation="manual" tabId={(id) => `command-tab-${id}`} panelId={(id) => `command-panel-${id}`} onchange={panel.selectPaneTab} />
        <div class="command-pane-actions">
          {#if panel.activeTab === 'history'}
            <IconButton label="Open artifact folder" icon="folder" class="command-icon-button command-artifact-open-button" disabled={panel.artifacts.openBusy || panel.structuralPending || !panel.selectedSavedCommand?.artifactLocation} onclick={() => void panel.artifacts.openSelectedLocation()} />
          {:else if panel.activeTab === 'output' && selected}
            <Button
              size="sm"
              variant={selectedActive ? 'secondary' : 'primary'}
              class="command-output-run-button"
              aria-label={selectedStopping ? 'Selected command is stopping' : selectedActive ? 'Stop selected command' : 'Run selected command'}
              disabled={Boolean(history.runningId || selectedStopping)}
              onclick={() => { if (!selected) return; if (selectedActive) void history.stopEntry(selected.id); else panel.requestRun(selected); }}
            >{#if selectedStopping}Stopping…{:else if selectedActive}<svg viewBox="0 0 16 16" aria-hidden="true"><rect x="3.5" y="3.5" width="9" height="9" /></svg>Stop{:else}<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M4 2.5v11L13 8 4 2.5Z" /></svg>Run{/if}</Button>
          {/if}
        </div>
      </div>
      <CommandInputRequest {panel} />
      {#if panel.activeTab === 'edit'}
        <CommandEditorView {panel} />
      {:else if panel.activeTab === 'history'}
        <CommandRunList {panel} />
      {:else}
        <CommandOutputView {panel} />
      {/if}
    </section>
  </section>
  {#if panel.menu.entry && panel.menu.kind === 'more'}
    <ContextMenu bind:element={panel.menu.element} className="command-context-menu" ariaLabel={`Actions for ${panel.menu.entry.label}`} style={`left: ${panel.menu.position.x}px; top: ${panel.menu.position.y}px`}>
      <ContextMenuItem bind:element={panel.menu.firstAction} icon="drive_file_rename" onClick={panel.menu.renameEntry}>Rename command</ContextMenuItem>
      <ContextMenuItem icon="file_copy" onClick={panel.menu.duplicateEntry}>Duplicate command</ContextMenuItem>
      <ContextMenuItem icon="delete" onClick={panel.menu.deleteEntry}>Delete command</ContextMenuItem>
    </ContextMenu>
  {:else if panel.menu.entry}
    <ContextMenu bind:element={panel.menu.element} className="command-context-menu" style={`left: ${panel.menu.position.x}px; top: ${panel.menu.position.y}px`}>
      <ContextMenuItem bind:element={panel.menu.firstAction} icon="preview" onClick={panel.menu.showHistory}>View output history</ContextMenuItem>
      <ContextMenuItem icon="drive_file_rename" onClick={panel.menu.editEntry}>Edit command</ContextMenuItem>
      <ContextMenuItem icon="file_copy" onClick={panel.menu.duplicateEntry}>Duplicate command</ContextMenuItem>
    </ContextMenu>
  {/if}
  {#if panel.navigationRequest}
    <UnsavedChangesDialog
      bind:element={panel.unsavedDialogElement}
      label={panel.editor.label.trim() || panel.selectedSavedCommand?.label || 'Untitled command'}
      busy={panel.navigationBusy}
      onkeep={panel.keepEditing}
      ondiscard={panel.discardAndContinue}
      onsave={() => void panel.saveAndContinue()}
      onkeydown={panel.handleUnsavedDialogKeydown}
    />
  {/if}
  {#if panel.deletion.deleteConfirmation}
    <!-- svelte-ignore a11y_click_events_have_key_events -->
    <div class="delete-confirm-backdrop" role="presentation" onclick={(event) => event.stopPropagation()}>
      <div bind:this={panel.deletion.dialogElement} class="delete-confirm-dialog" role="alertdialog" tabindex="-1" aria-modal="true" aria-labelledby="command-delete-confirm-title" aria-describedby="command-delete-confirm-message" onkeydown={panel.deletion.handleKeydown}>
        <h2 id="command-delete-confirm-title">Confirm Delete</h2>
        <p id="command-delete-confirm-message">Delete quick command “{panel.deletion.deleteConfirmation.label}”? This cannot be undone.</p>
        <div class="delete-confirm-actions">
          <Button size="lg" disabled={panel.deletion.busy} onclick={panel.deletion.cancel}>Cancel</Button>
          <Button size="lg" variant="danger" class="danger" disabled={panel.deletion.busy} onclick={() => void panel.deletion.confirm()}>Delete</Button>
        </div>
      </div>
    </div>
  {/if}
</div>
<MovablePanelChrome controller={movable} />
