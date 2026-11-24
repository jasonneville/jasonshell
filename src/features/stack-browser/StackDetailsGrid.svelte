<script lang="ts">
  import MeltActionButton from '../../components/melt/MeltActionButton.svelte';
  import { iconSrc, markIconFailed } from '../../lib/iconFailures.svelte';
  import { stackFileIconForEntry } from '../../lib/stackFileIcons';
  import { formatStackSize, type StackSortColumn } from '../../lib/stackPopupState';
  import { formatStackModified, stackAttributeLabels, stackGitStatusFromIndex } from '../../lib/stackRowDisplay';
  import { stackGitStatusLabel, stackGitStatusSymbol } from './gitBadges';
  import type { StackPopup } from './popupHub.svelte';

  let { popup }: { popup: StackPopup } = $props();
  // svelte-ignore state_referenced_locally
  const { core, listing, viewport, selection, menus, drag, git, routing } = popup;

  const columns: Array<{ column: StackSortColumn; label: string; colindex: number }> = [
    { column: 'name', label: 'Name', colindex: 1 },
    { column: 'type', label: 'Type', colindex: 2 },
    { column: 'size', label: 'Size', colindex: 3 },
    { column: 'modified', label: 'Modified', colindex: 4 }
  ];
  const marqueeRect = $derived(selection.marqueeRect);
</script>

<div
  class="details-table"
  class:marquee-selecting={!!selection.marquee}
  role="grid"
  aria-label="Folder details"
  aria-busy={core.loadingPath ? 'true' : 'false'}
  aria-rowcount={core.visibleEntries.length + 1}
  aria-colcount="4"
  tabindex="0"
  bind:this={core.dom.detailsGrid}
  oncontextmenu={menus.handleBackgroundContextMenu}
  ondragover={(event) => drag.handleDropOver(event)}
  ondrop={(event) => void drag.handleDrop(event, core.currentPath)}
>
  <div class="details-header" role="row" aria-rowindex="1">
    {#each columns as { column, label, colindex } (column)}
      {@const header = listing.sortHeaders[column]}
      <MeltActionButton class={header.className} role="columnheader" ariaColindex={colindex} ariaSort={header.ariaSort} onClick={() => listing.sortBy(column)}><span>{label}</span><span class="sort-indicator" aria-hidden="true">{header.indicator}</span></MeltActionButton>
    {/each}
  </div>

  {#if core.visibleEntries.length}
    {@const virtual = viewport.virtualWindow}
    <div
      class="details-body"
      class:marquee-selecting={!!selection.marquee}
      role="rowgroup"
      bind:this={core.dom.detailsBody}
      {@attach viewport.restoreCheckpoint}
      data-stack-marquee-start="body"
      onscroll={viewport.handleScroll}
    >
      {#if virtual.beforeHeight}
        <div class="virtual-spacer" data-stack-marquee-start="spacer" style={`height:${virtual.beforeHeight}px`} aria-hidden="true"></div>
      {/if}
      {#each virtual.rows as virtualRow (virtualRow.item.id)}
        {@const entry = virtualRow.item}
        {@const fileIcon = stackFileIconForEntry(entry)}
        {@const gitEntryStatus = stackGitStatusFromIndex(git.statusIndex, entry)}
        {@const attributeLabels = stackAttributeLabels(entry)}
        {@const entrySelected = core.selectedPathSet.has(entry.path)}
        <button
          class:selected={entrySelected}
          class:local-drop-target={drag.localDropTargetPath === entry.path}
          class:subdued={entry.isHidden || entry.isSystem}
          class:readonly={entry.isReadonly}
          class:linked={entry.isSymlink || entry.isReparsePoint}
          class:retained={core.hasRetainedRows}
          class:git-added={gitEntryStatus === 'added'}
          class:git-modified={gitEntryStatus === 'modified'}
          class:git-deleted={gitEntryStatus === 'deleted'}
          class:git-untracked={gitEntryStatus === 'untracked'}
          class:git-conflicted={gitEntryStatus === 'conflict'}
          data-git-status={gitEntryStatus ?? undefined}
          type="button"
          role="row"
          aria-rowindex={virtualRow.index + 2}
          aria-selected={entrySelected}
          aria-disabled={core.hasRetainedRows}
          disabled={core.hasRetainedRows}
          data-stack-entry-path={entry.path}
          onclick={(event) => selection.selectFromMouse(event, entry)}
          ondblclick={() => void routing.activateEntry(entry)}
          oncontextmenu={(event) => menus.handleRowContextMenu(event, entry)}
          onpointerdown={(event) => drag.begin(event, entry)}
          ondragover={(event) => drag.handleDropOver(event, entry)}
          ondrop={(event) => entry.entryType === 'Folder' && void drag.handleDrop(event, entry.path)}
        >
          <span role="gridcell" aria-colindex="1" title={entry.path}>
            <span
              class={`stack-entry-icon stack-entry-icon-${fileIcon.kind}`}
              aria-label={fileIcon.label}
              title={fileIcon.label}
            >
              {#if iconSrc(entry.iconUrl)}
                <img src={iconSrc(entry.iconUrl)} alt="" aria-hidden="true" draggable="false" onerror={() => markIconFailed(entry.iconUrl ?? '')} />
              {:else}
                <span class="stack-entry-icon-shape" aria-hidden="true"></span>
              {/if}
            </span>
            <span>{entry.name}</span>
            {#if attributeLabels.length}
              <span class="item-badges" aria-label={attributeLabels.join(', ')}>
                {#each attributeLabels as label (label)}
                  <span>{label}</span>
                {/each}
              </span>
            {/if}
            {#if gitEntryStatus}
              <span class={`git-status-badge git-status-${gitEntryStatus}`} aria-label={stackGitStatusLabel(gitEntryStatus)} title={stackGitStatusLabel(gitEntryStatus)}>{stackGitStatusSymbol(gitEntryStatus)}</span>
            {/if}
          </span>
          <span role="gridcell" aria-colindex="2">{entry.typeLabel}</span>
          <span role="gridcell" aria-colindex="3">{formatStackSize(entry.size)}</span>
          <span role="gridcell" aria-colindex="4">{formatStackModified(entry.modifiedMs)}</span>
        </button>
      {/each}
      {#if virtual.afterHeight}
        <div class="virtual-spacer" data-stack-marquee-start="spacer" style={`height:${virtual.afterHeight}px`} aria-hidden="true"></div>
      {/if}
      {#if marqueeRect}
        <div
          class="stack-marquee-rect"
          style={`left:${marqueeRect.left}px;top:${marqueeRect.top}px;width:${marqueeRect.width}px;height:${marqueeRect.height}px`}
          aria-hidden="true"
        ></div>
      {/if}
    </div>
  {:else}
    <div class="empty-stack surface-state" class:loading={!!core.loadingPath} class:info={!core.loadingPath} role="status">{core.loadingPath ? 'Loading folder...' : core.view.statusMessage}</div>
  {/if}
</div>

<style>
  button.local-drop-target {
    background: var(--js-color-selected);
    outline: 2px solid var(--js-color-accent-border);
    outline-offset: -2px;
    cursor: move;
  }
</style>
