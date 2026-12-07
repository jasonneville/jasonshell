<script lang="ts">
  import { untrack } from 'svelte';
  import { iconSrc, markIconFailed } from '../../lib/iconFailures.svelte';
  import { stackFileIconForEntry } from '../../lib/stackFileIcons';
  import { formatStackSize } from '../../lib/stackPopupState';
  import { formatStackModified, stackAttributeLabels, stackGitStatusFromIndex } from '../../lib/stackRowDisplay';
  import { stackSpreadNameSegments } from '../../lib/stackSpreadLayout';
  import { stackGitStatusLabel, stackGitStatusSymbol } from './gitBadges';
  import type { StackPopup } from './popupHub.svelte';
  import { SpreadHoverCard } from './spreadHoverCard.svelte';

  let { popup }: { popup: StackPopup } = $props();
  // svelte-ignore state_referenced_locally
  const { core, spread, selection, menus, drag, git, routing, listing } = popup;

  const SORT_OPTIONS = [
    { column: 'name', label: 'Name' },
    { column: 'type', label: 'Type' },
    { column: 'size', label: 'Size' },
    { column: 'modified', label: 'Modified' }
  ] as const;

  const hoverCard = new SpreadHoverCard(core);

  const marqueeRect = $derived(selection.marqueeRect);
  const total = $derived(core.entries.length);
  const shown = $derived(core.visibleEntries.length);
  const countLabel = $derived(spread.filtered ? `${shown} of ${total} items` : `${total} ${total === 1 ? 'item' : 'items'}`);
  const lead = $derived.by(() => {
    const path = core.view.selectedPath;
    if (!path || !core.selectedPathSet.has(path)) return null;
    return core.visibleEntries.find((entry) => entry.path === path) ?? null;
  });
  // Single tab stop (roving tabindex): the lead cell when rendered, else the first rendered cell; the grid
  // itself when no cell can take it (empty, no match, retained rows).
  const rovingPath = $derived.by(() => {
    if (core.hasRetainedRows) return null;
    const columns = spread.columns;
    if (lead && columns.some((column) => column.items.some((item) => item.entry.path === lead.path))) return lead.path;
    return columns[0]?.items[0]?.entry.path ?? null;
  });

  // A different folder starts at the first column.
  $effect.pre(() => {
    const path = core.currentPath;
    spread.syncFolder(path);
  });
  // Becoming the shown view (toggle or Auto flip) drops hidden selections / takes the top match under a filter.
  $effect(() => {
    untrack(() => spread.activated());
  });
</script>

<div class="stack-spread">
  <div
    class="stack-spread-body"
    class:marquee-selecting={!!selection.marquee}
    role="grid"
    aria-label="Folder items"
    aria-busy={core.loadingPath ? 'true' : 'false'}
    aria-multiselectable="true"
    aria-rowcount={spread.layout.rowsPerColumn}
    aria-colcount={spread.layout.columnCount}
    tabindex={rovingPath === null ? 0 : -1}
    data-stack-marquee-start="body"
    bind:this={core.dom.detailsGrid}
    {@attach (node: HTMLDivElement) => { core.dom.detailsBody = node; return () => { if (core.dom.detailsBody === node) core.dom.detailsBody = null; }; }}
    {@attach spread.observeBody}
    {@attach hoverCard.track}
    onscroll={spread.handleScroll}
    oncontextmenu={menus.handleBackgroundContextMenu}
    ondragover={(event) => drag.handleDropOver(event)}
    ondrop={(event) => void drag.handleDrop(event, core.currentPath)}
  >
    {#if spread.beforeWidth}
      <div class="virtual-spacer stack-spread-spacer" data-stack-marquee-start="spacer" style={`width:${spread.beforeWidth}px`} aria-hidden="true"></div>
    {/if}
    {#each spread.columns as column (column.index)}
      <div class="stack-spread-column" role="presentation" style={`width:${column.width}px`}>
        {#each column.items as { entry, index } (entry.id)}
          {@const fileIcon = stackFileIconForEntry(entry)}
          {@const isFolder = entry.entryType === 'Folder'}
          {@const gitEntryStatus = stackGitStatusFromIndex(git.statusIndex, entry)}
          {@const attributeLabels = stackAttributeLabels(entry)}
          {@const entrySelected = core.selectedPathSet.has(entry.path)}
          {@const cellDisabled = core.hasRetainedRows}
          {@const name = stackSpreadNameSegments(entry.name, core.searchQuery, isFolder)}
          <div class="stack-spread-row" role="row" aria-rowindex={(index % spread.layout.rowsPerColumn) + 1}>
            <!-- Cells are gridcells, not buttons: keyboard selection/activation lives at window level (shortcuts/spread controllers). -->
            <!-- svelte-ignore a11y_click_events_have_key_events -->
            <div
              class={`stack-spread-cell stack-spread-kind-${fileIcon.kind}`}
              class:folder={isFolder}
              class:selected={entrySelected}
              class:local-drop-target={drag.localDropTargetPath === entry.path}
              class:subdued={entry.isHidden || entry.isSystem}
              class:readonly={entry.isReadonly}
              class:linked={entry.isSymlink || entry.isReparsePoint}
              class:retained={cellDisabled}
              data-kind={isFolder ? 'folder' : 'file'}
              data-git-status={gitEntryStatus ?? undefined}
              data-stack-entry-path={entry.path}
              role="gridcell"
              tabindex={cellDisabled ? undefined : entry.path === rovingPath ? 0 : -1}
              aria-selected={entrySelected}
              aria-rowindex={(index % spread.layout.rowsPerColumn) + 1}
              aria-colindex={Math.floor(index / spread.layout.rowsPerColumn) + 1}
              aria-disabled={cellDisabled ? 'true' : undefined}
              onclick={(event) => { if (!cellDisabled) spread.selectFromMouse(event, entry); }}
              ondblclick={() => { if (!cellDisabled) void routing.activateEntry(entry); }}
              oncontextmenu={(event) => { if (cellDisabled) event.preventDefault(); else menus.handleRowContextMenu(event, entry); }}
              onpointerdown={(event) => { if (!cellDisabled) drag.begin(event, entry); }}
              ondragover={(event) => { if (!cellDisabled) drag.handleDropOver(event, entry); }}
              ondrop={(event) => { if (!cellDisabled && isFolder) void drag.handleDrop(event, entry.path); }}
            >
              <span class={`stack-entry-icon stack-entry-icon-${fileIcon.kind}`} aria-hidden="true">
                {#if iconSrc(entry.iconUrl)}
                  <img src={iconSrc(entry.iconUrl)} alt="" draggable="false" onerror={() => markIconFailed(entry.iconUrl ?? '')} />
                {:else}
                  <span class="stack-entry-icon-shape"></span>
                {/if}
              </span>
              <span class="stack-spread-name">
                <span class="stack-spread-name-head">{#each name.head as part, i (i)}{#if part.match}<mark class:ext={part.ext}>{part.text}</mark>{:else if part.ext}<span class="ext">{part.text}</span>{:else}{part.text}{/if}{/each}</span>{#if name.tail.length}<span class="stack-spread-name-tail">{#each name.tail as part, i (i)}{#if part.match}<mark class:ext={part.ext}>{part.text}</mark>{:else if part.ext}<span class="ext">{part.text}</span>{:else}{part.text}{/if}{/each}</span>{/if}
              </span>
              {#if attributeLabels.length}
                <span class="item-badges" aria-label={attributeLabels.join(', ')}>
                  {#each attributeLabels as label (label)}
                    <span>{label}</span>
                  {/each}
                </span>
              {/if}
              {#if gitEntryStatus}
                <span class={`git-status-badge git-status-${gitEntryStatus}`} aria-label={stackGitStatusLabel(gitEntryStatus)}>{stackGitStatusSymbol(gitEntryStatus)}</span>
              {/if}
            </div>
          </div>
        {/each}
      </div>
    {/each}
    {#if spread.afterWidth}
      <div class="virtual-spacer stack-spread-spacer" data-stack-marquee-start="spacer" style={`width:${spread.afterWidth}px`} aria-hidden="true"></div>
    {/if}
    {#if marqueeRect}
      <div
        class="stack-marquee-rect"
        style={`left:${marqueeRect.left}px;top:${marqueeRect.top}px;width:${marqueeRect.width}px;height:${marqueeRect.height}px`}
        aria-hidden="true"
      ></div>
    {/if}
  </div>

  {#if !shown}
    <div class="empty-stack surface-state stack-spread-empty" class:loading={!!core.loadingPath} class:info={!core.loadingPath}>
      {core.loadingPath ? 'Loading folder...' : spread.filtered ? 'No items match the search' : core.view.statusMessage}
    </div>
  {/if}

  <!-- One shared pointer-only card for the hovered cell (no native titles on cells); outside the grid, never focusable. -->
  {#if hoverCard.entry}
    {@const hovered = hoverCard.entry}
    {@const hoveredSize = hovered.entryType === 'Folder' ? '' : formatStackSize(hovered.size)}
    {@const hoveredModified = formatStackModified(hovered.modifiedMs)}
    {@const hoveredAttributes = stackAttributeLabels(hovered)}
    {@const hoveredGit = stackGitStatusFromIndex(git.statusIndex, hovered)}
    {#key hovered.path}
      <!-- pointer-events inline as well: the card must never take the pointer, even before styles load. -->
      <div class="stack-spread-hovercard" aria-hidden="true" style:pointer-events="none" {@attach hoverCard.place}>
        <div class="stack-spread-hovercard-name">{hovered.name}</div>
        <dl class="stack-spread-hovercard-rows">
          <dt>Type</dt>{' '}<dd>{hovered.typeLabel}</dd>
          {#if hoveredSize}<dt>Size</dt>{' '}<dd class="num">{hoveredSize}</dd>{/if}
          {#if hoveredModified}<dt>Modified</dt>{' '}<dd class="num">{hoveredModified}</dd>{/if}
          {#if hoveredAttributes.length}<dt>Attributes</dt>{' '}<dd>{hoveredAttributes.join(', ')}</dd>{/if}
        </dl>
        {#if hoveredGit}<div class={`stack-spread-hovercard-git git-status-${hoveredGit}`}>{stackGitStatusLabel(hoveredGit)} in Git</div>{/if}
      </div>
    {/key}
  {/if}

  <!-- Information about the lead item (or the count); a plain strip, not a shortcut legend. The Sort by bar sits at its
       end: Spread has no column headers, and this keeps the grid height (rows come from the scroller) unchanged. -->
  <div class="stack-spread-inspector">
    <div class="stack-spread-inspector-info">
    {#if lead}
      {@const leadIcon = stackFileIconForEntry(lead)}
      {@const leadGit = stackGitStatusFromIndex(git.statusIndex, lead)}
      {@const leadSize = formatStackSize(lead.size)}
      {@const leadModified = formatStackModified(lead.modifiedMs)}
      <span class={`stack-entry-icon stack-entry-icon-${leadIcon.kind}`} aria-hidden="true"><span class="stack-entry-icon-shape"></span></span>
      <span class="stack-spread-inspector-name" title={lead.path}>{lead.name}</span>
      <span>{lead.typeLabel}</span>
      {#if leadSize}<span class="stack-spread-inspector-sep" aria-hidden="true"></span><span class="stack-spread-inspector-num">{leadSize}</span>{/if}
      {#if leadModified}<span class="stack-spread-inspector-sep" aria-hidden="true"></span><span class="stack-spread-inspector-num">Modified {leadModified}</span>{/if}
      {#if leadGit}<span class="stack-spread-inspector-sep" aria-hidden="true"></span><span class={`stack-spread-inspector-git git-status-${leadGit}`}>{stackGitStatusLabel(leadGit)} in Git</span>{/if}
      {#if core.selectedPaths.length > 1}<span class="stack-spread-inspector-count">{core.selectedPaths.length} selected</span>{/if}
    {:else}
      <span class="stack-spread-inspector-num">{countLabel}</span>
      {#if core.selectedPaths.length}<span class="stack-spread-inspector-count">{core.selectedPaths.length} selected</span>{/if}
    {/if}
    </div>
    <div class="stack-spread-sort" role="group" aria-label="Sort by">
      <span class="stack-spread-sort-label" aria-hidden="true">Sort</span>
      {#each SORT_OPTIONS as { column, label } (column)}
        {@const header = listing.sortHeaders[column]}
        <button
          type="button"
          class="stack-spread-sort-button"
          aria-pressed={core.view.sortColumn === column}
          aria-label={header.active ? `${label}, ${header.ariaSort}` : undefined}
          title={header.active ? `Sorted by ${label.toLowerCase()}, ${header.ariaSort}` : `Sort by ${label.toLowerCase()}`}
          onclick={() => spread.sortBy(column)}
        >{label}{#if header.indicator}<span class="sort-indicator" aria-hidden="true">{header.indicator}</span>{/if}</button>
      {/each}
    </div>
  </div>

  <div class="stack-spread-live" role="status" aria-live="polite">{spread.filtered ? `${shown} of ${total} items` : ''}</div>
</div>
