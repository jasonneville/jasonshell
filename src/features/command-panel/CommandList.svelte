<script lang="ts">
  import { AssetIcon, Button, EmptyState, IconButton, InlineStatus, Input, Select, Spinner } from '../../ui';
  import type { QuickCommandEntry } from '../../lib/quickCommands';
  import type { CommandPanelController } from './commandPanelController.svelte';

  let { panel }: { panel: CommandPanelController } = $props();
  // svelte-ignore state_referenced_locally
  const { reorder, history } = panel;

  const newIconUrl = new URL('../../assets/icons/add_24dp_E3E3E3_FILL0_wght400_GRAD0_opsz24.svg', import.meta.url).href;
  const deleteIconUrl = new URL('../../assets/icons/delete_24dp_E3E3E3_FILL0_wght400_GRAD0_opsz24.svg', import.meta.url).href;

  const draftLabel = $derived(panel.editor.label.trim() || 'Untitled command');
  // Under 400px the row list gives way to this Select (CSS container query); the draft is never one of its labels.
  const pickerValue = $derived(panel.creatingNew || !panel.editor.id ? '' : panel.editor.id);
  const pickerOptions = $derived([
    ...(pickerValue ? [] : [{ value: '', label: panel.creatingNew ? 'New command (unsaved)' : 'Choose a command' }]),
    ...panel.entries.map((entry) => ({ value: entry.id, label: entry.label }))
  ]);
  const pickerRenaming = $derived(panel.renameInPicker && panel.renamingId ? panel.entries.find((entry) => entry.id === panel.renamingId) ?? null : null);
  const pick = (id: string) => {
    const entry = panel.entries.find((item) => item.id === id);
    if (entry) panel.selectCommand(entry);
  };
</script>

{#snippet renameBox(entry: QuickCommandEntry)}
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div class="command-rename" onpointerdown={(event) => event.stopPropagation()}>
    <Input
      class="command-rename-input"
      size="sm"
      aria-label={`Rename ${entry.label}`}
      value={panel.renameDraft}
      maxlength={96}
      spellcheck="false"
      oninput={(event) => { panel.renameDraft = event.currentTarget.value; }}
      onkeydown={panel.handleRenameKeydown}
      onblur={panel.handleRenameBlur}
    />
  </div>
{/snippet}

<aside class="command-list" aria-label="Saved commands" inert={panel.runForm.isOpen}>
  <div class="command-list-header">
    <h2>Saved</h2>
    <IconButton label="Create command" class="command-create-button" onclick={panel.startNewEntry}>
      <AssetIcon class="command-new-icon" src={newIconUrl} />
    </IconButton>
  </div>
  <!-- Under 400px (container query) the row list gives way to this Select; More actions carries the row actions. -->
  <div class="command-list-picker">
    {#if pickerRenaming}
      {@render renameBox(pickerRenaming)}
    {:else}
      <Select native label="Command" value={pickerValue} options={pickerOptions} disabled={!panel.entries.length} aria-keyshortcuts="Control+E" onchange={pick} />
    {/if}
    <IconButton
      label="More actions"
      class="command-icon-button command-more-button"
      aria-haspopup="menu"
      aria-expanded={panel.menu.entry !== null && panel.menu.kind === 'more'}
      disabled={!panel.selectedSavedCommand || panel.creatingNew || Boolean(pickerRenaming)}
      onclick={panel.menu.openMoreMenu}
    ><svg viewBox="0 0 16 16" aria-hidden="true"><circle cx="3.5" cy="8" r="1.4" /><circle cx="8" cy="8" r="1.4" /><circle cx="12.5" cy="8" r="1.4" /></svg></IconButton>
  </div>
  {#if panel.loading}
    <InlineStatus class="command-list-state" tone="loading">Loading commands…</InlineStatus>
  {:else if !panel.entries.length && !panel.creatingNew}
    <EmptyState class="command-list-state" title="No quick commands saved." />
  {:else}
    <ul bind:this={panel.commandListElement} class:command-list-reordering={reorder.draggingId !== null} aria-label="Saved quick command order">
      {#each panel.entries as entry (entry.id)}
        {@const active = history.activeCommandIds.has(entry.id)}
        {@const stopping = history.isCommandStopping(entry.id)}
        {@const renaming = panel.renamingId === entry.id && !panel.renameInPicker}
        <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
        <li
          data-selected={!panel.creatingNew && panel.editor.id === entry.id}
          data-command-id={entry.id}
          data-dragging={reorder.draggingId === entry.id}
          data-drop-target={reorder.dropTargetId === entry.id}
          data-active={active}
          oncontextmenu={(event) => panel.menu.openContextMenu(event, entry)}
          onpointerdown={(event) => reorder.startPointerDrag(event, entry)}
          onpointermove={(event) => reorder.updatePointerDrag(event, entry)}
          onpointerup={(event) => reorder.finishPointerDrag(event)}
          onpointercancel={reorder.cancelPointerDrag}
          onlostpointercapture={reorder.cancelPointerDrag}
          onclickcapture={(event) => reorder.handleRowClick(event, entry)}
        >
          <div class="command-row">
            {#if renaming}
              {@render renameBox(entry)}
            {:else}
              <button class="command-select" type="button" aria-label={entry.label} aria-keyshortcuts="Enter F2 Control+E Alt+ArrowUp Alt+ArrowDown Alt+Home Alt+End" onclick={() => panel.selectCommand(entry)} onkeydown={(event) => panel.commandRowKeydown(event, entry)}><strong>{entry.label}</strong></button>
            {/if}
            <button class="command-context-trigger" type="button" aria-label={`More options for ${entry.label}`} aria-haspopup="menu" onclick={(event) => { event.stopPropagation(); panel.selectCommand(entry); }} onkeydown={(event) => panel.menu.openKeyboardContextMenu(event, entry)}></button>
            <!-- svelte-ignore a11y_no_static_element_interactions -->
            <div class="command-row-actions" onpointerdown={(event) => event.stopPropagation()}>
              {#if history.runningId === entry.id || active}<Spinner label={`${entry.label} is running`} />{/if}
              <Button
                variant="ghost"
                size="sm"
                class={`command-icon-button ${active || stopping ? 'command-stop-button' : 'command-run-button'}`}
                aria-label={stopping ? `${entry.label} is stopping` : active ? `Stop ${entry.label}` : `Run ${entry.label}`}
                disabled={Boolean(history.runningId || history.stoppingId === entry.id || stopping)}
                onclick={() => { if (active) void history.stopEntry(entry.id); else panel.requestRun(entry); }}
              >{#if stopping}Stopping…{:else if active}<svg viewBox="0 0 16 16" aria-hidden="true"><rect x="3.5" y="3.5" width="9" height="9" /></svg>{:else}<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M4 2.5v11L13 8 4 2.5Z" /></svg>{/if}</Button>
              <IconButton size="sm" label={`Delete ${entry.label}`} class="command-icon-button command-delete-button" disabled={Boolean(history.runningId || panel.structuralPending || active)} onclick={(event) => void panel.deletion.deleteEntry(entry.id, event)}>
                <AssetIcon class="command-delete-icon" src={deleteIconUrl} />
              </IconButton>
            </div>
          </div>
        </li>
      {/each}
      {#if panel.creatingNew}
        <li class="command-draft-row" data-command-id="" data-selected="true" data-draft="true">
          <div class="command-row"><span class="command-draft-label">{draftLabel}</span></div>
        </li>
      {/if}
    </ul>
    <p class="command-list-hint" aria-hidden="true">Enter runs · F2 renames · Ctrl+E edits</p>
  {/if}
</aside>
