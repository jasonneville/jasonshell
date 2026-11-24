<script lang="ts">
  import { AssetIcon, Button, EmptyState, IconButton, InlineStatus, Spinner } from '../../ui';
  import type { CommandPanelController } from './commandPanelController.svelte';

  let { panel }: { panel: CommandPanelController } = $props();
  // svelte-ignore state_referenced_locally
  const { reorder, history } = panel;

  const newIconUrl = new URL('../../assets/icons/add_24dp_E3E3E3_FILL0_wght400_GRAD0_opsz24.svg', import.meta.url).href;
  const deleteIconUrl = new URL('../../assets/icons/delete_24dp_E3E3E3_FILL0_wght400_GRAD0_opsz24.svg', import.meta.url).href;
</script>

<aside class="command-list" aria-label="Saved commands">
  <div class="command-list-header">
    <h2>Saved</h2>
    <IconButton label="Create command" class="command-create-button" onclick={panel.startNewEntry}>
      <AssetIcon class="command-new-icon" src={newIconUrl} />
    </IconButton>
  </div>
  {#if panel.loading}
    <InlineStatus class="command-list-state" tone="loading">Loading commands…</InlineStatus>
  {:else if !panel.entries.length}
    <EmptyState class="command-list-state" title="No quick commands saved." />
  {:else}
    <ul bind:this={panel.commandListElement} class:command-list-reordering={reorder.draggingId !== null} aria-label="Saved quick command order">
      {#each panel.entries as entry (entry.id)}
        {@const active = history.activeCommandIds.has(entry.id)}
        {@const stopping = history.isCommandStopping(entry.id)}
        <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
        <li
          data-selected={panel.editor.id === entry.id}
          data-command-id={entry.id}
          data-dragging={reorder.draggingId === entry.id}
          data-drop-target={reorder.dropTargetId === entry.id}
          oncontextmenu={(event) => panel.openContextMenu(event, entry)}
          onpointerdown={(event) => reorder.startPointerDrag(event, entry)}
          onpointermove={(event) => reorder.updatePointerDrag(event, entry)}
          onpointerup={(event) => reorder.finishPointerDrag(event)}
          onpointercancel={reorder.cancelPointerDrag}
          onlostpointercapture={reorder.cancelPointerDrag}
          onclickcapture={(event) => reorder.handleRowClick(event, entry)}
        >
          <div class="command-row">
            <button class="command-select" type="button" aria-label={`Edit ${entry.label}`} aria-keyshortcuts="Alt+ArrowUp Alt+ArrowDown Alt+Home Alt+End" onclick={() => panel.selectCommand(entry)} onkeydown={(event) => panel.commandRowKeydown(event, entry)}><strong>{entry.label}</strong></button>
            <button class="command-context-trigger" type="button" aria-label={`More options for ${entry.label}`} aria-haspopup="menu" onclick={(event) => { event.stopPropagation(); panel.selectCommand(entry); }} onkeydown={(event) => panel.openKeyboardContextMenu(event, entry)}></button>
            <!-- svelte-ignore a11y_no_static_element_interactions -->
            <div class="command-row-actions" onpointerdown={(event) => event.stopPropagation()}>
              {#if history.runningId === entry.id || active}<Spinner label={`${entry.label} is running`} />{/if}
              <Button
                variant="ghost"
                size="sm"
                class={`command-icon-button ${active || stopping ? 'command-stop-button' : 'command-run-button'}`}
                aria-label={stopping ? `${entry.label} is stopping` : active ? `Stop ${entry.label}` : `Run ${entry.label}`}
                disabled={Boolean(history.runningId || history.stoppingId === entry.id || stopping)}
                onclick={() => void (active ? history.stopEntry(entry.id) : history.runEntry(entry))}
              >{#if stopping}Stopping…{:else if active}<svg viewBox="0 0 16 16" aria-hidden="true"><rect x="3.5" y="3.5" width="9" height="9" /></svg>{:else}<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M4 2.5v11L13 8 4 2.5Z" /></svg>{/if}</Button>
              <IconButton size="sm" label={`Delete ${entry.label}`} class="command-icon-button command-delete-button" disabled={Boolean(history.runningId || panel.structuralPending || active)} onclick={(event) => void panel.deleteEntry(entry.id, event)}>
                <AssetIcon class="command-delete-icon" src={deleteIconUrl} />
              </IconButton>
            </div>
          </div>
        </li>
      {/each}
    </ul>
  {/if}
</aside>
