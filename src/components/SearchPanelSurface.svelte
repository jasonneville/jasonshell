<script lang="ts">
  import './SearchPanelSurface.css';
  import { onMount, tick, untrack } from 'svelte';
  import { iconSrc, markIconFailed } from '../lib/iconFailures.svelte';
  import { listenHere, subscribeAll } from '../ipc/subscriptions';
  import { createLatest } from '../lib/latest';
  import { IconButton, panelEnter, Select } from '../ui';
  import {
    getSearchPanelPayload,
    hideSearchPanel,
    readCenteredSearchPanelSize,
    resizeSearchPanel,
    SEARCH_PANEL_UPDATE_EVENT,
    writeCenteredSearchPanelSize,
    type SearchPanelPayload,
    type SearchPanelResult
  } from '../lib/searchPanel';
  import {
    applySearchPanelPayload,
    defaultSearchPanelViewState,
    shouldRevealSelectedResult
  } from '../lib/searchPanelState';
  import { createSearchPanelEmitter } from '../features/search/searchPanelEmits';
  import { setFolderDragPayload } from '../lib/folderDrag';
  import {
    buildVisibleSearchRows,
    implicitSearchSelectionIndex,
    quickCommandIdForResult,
    nextSearchPanelFallbackDelay,
    nextVisibleRowIndex,
    selectedVisibleRowIndex,
    searchVisibleRowIdentity,
    searchResultActionHints,
    type SearchVisibleRow,
    shouldContinueSearchPanelFallbackPolling
  } from '../features/search/searchUxState';

  let panelState = $state.raw(defaultSearchPanelViewState);
  let optimisticQueryDraft = $state<string | null>(null);
  const resultRows: Array<HTMLDivElement | undefined> = [];
  let queryInput = $state<HTMLInputElement | null>(null);
  const searchScopes = [
    { value: 'all', label: 'All' },
    { value: 'app', label: 'Apps' },
    { value: 'window', label: 'Windows' },
    { value: 'setting', label: 'Settings' },
    { value: 'folder', label: 'Folders' },
    { value: 'command', label: 'Commands' },
    { value: 'everything', label: 'Everything' }
  ];
  let searchScope = $state('all');
  let lastRevealedSelection = '';
  let fallbackTimer: number | null = null;
  let fallbackAttempt = 0;
  // Bumped on every payload event, hide and teardown so an older fallback poll cannot overwrite newer state.
  const fallbackPolls = createLatest();
  let fallbackToken = fallbackPolls.begin();
  let queryInputSequence = 0;
  let resizeDrag: {
    pointerId: number;
    startX: number;
    startY: number;
    startWidth: number;
    startHeight: number;
  } | null = null;
  const query = $derived(panelState.query);
  const displayedQuery = $derived(optimisticQueryDraft ?? query);
  const results = $derived(panelState.results);
  const selectedIndex = $derived(panelState.selectedIndex);
  const statusMessage = $derived(panelState.statusMessage);
  const presentation = $derived(panelState.presentation);
  // Filter after building so activation retains the supplied result index and record key.
  const visibleRows = $derived(buildVisibleSearchRows(results).filter((row) =>
    presentation !== 'centered' || searchScope === 'all' ||
    (searchScope === 'everything' ? row.result.providerId === 'everything' : row.result.kind === searchScope)
  ));
  const underlyingSelectedRowIndex = $derived(selectedVisibleRowIndex(visibleRows, selectedIndex));
  const interim = $derived(panelState.phase !== 'complete');
  // An interim payload that selects nothing is waiting for the user's chosen row, so nothing replaces it.
  const selectableResults = $derived(interim && selectedIndex < 0 ? [] : visibleRows.map((row) => row.result));
  // A scope can hide the selected row; the replacement must be one a plain Enter may activate.
  const selectedRowIndex = $derived(presentation === 'centered' && underlyingSelectedRowIndex < 0 && visibleRows.length
    ? implicitSearchSelectionIndex(selectableResults, interim) : underlyingSelectedRowIndex);
  const selectedRow = $derived(selectedRowIndex >= 0 ? visibleRows[selectedRowIndex] : null);
  const visibleStatusMessage = $derived(searchPanelStatusMessage(statusMessage, results.length));
  const emitToTopBar = createSearchPanelEmitter();

  // Reveal only when the selected row or row count changes; the reveal itself reads other state untracked.
  $effect(() => {
    const index = selectedRowIndex;
    const count = visibleRows.length;
    untrack(() => { void revealSelectedResult(index, count); });
  });

  function applyPayload(payload: SearchPanelPayload | null) {
    panelState = applySearchPanelPayload(panelState, payload);
    if (panelState.query === '' || optimisticQueryDraft === panelState.query) {
      optimisticQueryDraft = null;
    }
  }

  function restartFallbackToken() {
    fallbackToken = fallbackPolls.begin();
  }

  onMount(() => {
    const unsubscribe = subscribeAll([
      () => listenHere<SearchPanelPayload>(SEARCH_PANEL_UPDATE_EVENT, (event) => {
        restartFallbackToken();
        stopFallbackPolling();
        fallbackAttempt = 0;
        applyPayload(event.payload);
        if (shouldFocusCenteredQueryInput()) {
          void focusQueryInput();
        }
        scheduleFallbackPoll();
      })
    ]);
    scheduleFallbackPoll(0);

    return () => {
      fallbackPolls.retire();
      stopFallbackPolling();
      unsubscribe();
    };
  });

  function scheduleFallbackPoll(delay: number | null = nextSearchPanelFallbackDelay(fallbackAttempt)) {
    if (delay === null || fallbackTimer !== null) {
      return;
    }
    fallbackTimer = window.setTimeout(() => {
      fallbackTimer = null;
      const attempt = fallbackAttempt;
      const token = fallbackToken;
      fallbackAttempt += 1;
      void getSearchPanelPayload().then((payload) => {
        if (!fallbackPolls.isCurrent(token)) {
          return;
        }
        applyPayload(payload);
        if (shouldFocusCenteredQueryInput()) {
          void focusQueryInput();
        }
        if (
          shouldContinueSearchPanelFallbackPolling(
            attempt,
            Boolean(payload),
            Boolean(panelState.query || panelState.results.length)
          )
        ) {
          scheduleFallbackPoll();
        }
      }).catch(() => {
        if (!fallbackPolls.isCurrent(token)) {
          return;
        }
        if (
          shouldContinueSearchPanelFallbackPolling(
            attempt,
            false,
            Boolean(panelState.query || panelState.results.length)
          )
        ) {
          scheduleFallbackPoll();
        }
      });
    }, delay);
  }

  function stopFallbackPolling() {
    if (fallbackTimer !== null) {
      window.clearTimeout(fallbackTimer);
      fallbackTimer = null;
    }
  }

  function activateRow(row: SearchVisibleRow) {
    markPanelInteraction();
    emitToTopBar.activate(searchVisibleRowIdentity(row));
  }

  // Shift+Enter shows a Quick Commands row in its panel; every other row has nothing to reveal.
  function revealRow(row: SearchVisibleRow): boolean {
    if (quickCommandIdForResult(row.result) === null) {
      return false;
    }
    markPanelInteraction();
    emitToTopBar.activate({ ...searchVisibleRowIdentity(row), intent: 'reveal' });
    return true;
  }

  function updateQuery(event: Event) {
    const value = (event.currentTarget as HTMLInputElement).value;
    optimisticQueryDraft = value;
    announcePanelInteraction();
    queueQueryEmit(value);
  }

  async function clearCenteredSearch() {
    optimisticQueryDraft = '';
    announcePanelInteraction();
    queueQueryEmit('');
    await tick();
    queryInput?.focus({ preventScroll: true });
  }

  function handleQueryKeydown(event: KeyboardEvent) {
    if (isCtrlEnterHotkey(event)) {
      event.preventDefault();
      pinSelectedFolder();
      return;
    }
    if (!['ArrowDown', 'ArrowUp', 'Enter', 'Escape'].includes(event.key)) {
      return;
    }
    event.preventDefault();
    announcePanelInteraction();
    if (event.key === 'ArrowDown') {
      selectVisibleOffset(1);
      return;
    }
    if (event.key === 'ArrowUp') {
      selectVisibleOffset(-1);
      return;
    }
    if (event.key === 'Enter') {
      if (selectedRow) {
        if (event.shiftKey && revealRow(selectedRow)) return;
        activateRow(selectedRow);
        return;
      }
      if (presentation === 'centered') {
        return;
      }
    }
    if (event.key === 'Escape' && presentation === 'centered') {
      hideCenteredPanelImmediately();
      return;
    }
    emitToTopBar.key(event.key);
  }

  function selectRow(row: SearchVisibleRow) {
    markPanelInteraction();
    emitToTopBar.select(searchVisibleRowIdentity(row));
    void focusQueryInput();
  }

  function markPanelInteraction() {
    announcePanelInteraction();
  }

  function announcePanelInteraction() {
    emitToTopBar.interaction();
  }

  function isCtrlEnterHotkey(event: KeyboardEvent) {
    return event.key === 'Enter' && event.ctrlKey && !event.altKey && !event.metaKey;
  }

  function pinSelectedFolder() {
    if (!selectedRow?.result.path || selectedRow.result.kind !== 'folder') {
      return;
    }
    markPanelInteraction();
    emitToTopBar.pinFolder(selectedRow.result.path);
  }

  function selectVisibleOffset(direction: -1 | 1) {
    const nextIndex = nextVisibleRowIndex(visibleRows, selectedRowIndex, direction);
    if (nextIndex < 0) {
      return;
    }
    selectRow(visibleRows[nextIndex]);
  }

  function handleOptionKeydown(event: KeyboardEvent, row: SearchVisibleRow) {
    if (event.key === 'Enter') {
      event.preventDefault();
      if (event.shiftKey && revealRow(row)) return;
      activateRow(row);
    }
  }

  function startFolderDrag(event: DragEvent, result: SearchPanelResult) {
    if (result.kind !== 'folder' || !result.path || !event.dataTransfer) {
      return;
    }

    setFolderDragPayload(event.dataTransfer, [result.path], 'copy');
  }

  // Re-runs when the row's index changes, releasing the old slot first.
  function trackVisibleRow(index: number) {
    return (node: HTMLDivElement) => {
      resultRows[index] = node;
      return () => {
        if (resultRows[index] === node) {
          resultRows[index] = undefined;
        }
      };
    };
  }

  async function revealSelectedResult(index: number, resultCount: number) {
    const revealKey = `${index}:${resultCount}`;
    if (lastRevealedSelection === revealKey || !shouldRevealSelectedResult(index, resultCount)) {
      return;
    }

    lastRevealedSelection = revealKey;
    await tick();
    resultRows[index]?.scrollIntoView({ block: 'nearest' });
  }

  async function focusQueryInput() {
    await tick();
    queryInput?.focus({ preventScroll: true });
  }

  function shouldFocusCenteredQueryInput() {
    if (presentation !== 'centered' || !queryInput || document.activeElement === queryInput) {
      return false;
    }
    return !(document.activeElement instanceof HTMLElement && document.activeElement.closest('.search-panel'));
  }

  function hideCenteredPanelImmediately() {
    optimisticQueryDraft = null;
    queryInput?.blur();
    fallbackPolls.retire();
    stopFallbackPolling();
    void hideSearchPanel().catch(() => undefined);
    announcePanelInteraction();
    emitToTopBar.key('Escape');
  }

  function queueQueryEmit(value: string) {
    queryInputSequence += 1;
    emitToTopBar.query({ query: value, inputSequence: queryInputSequence });
  }

  function beginResize(event: PointerEvent) {
    if (presentation !== 'centered') {
      return;
    }
    event.preventDefault();
    const size = readCenteredSearchPanelSize();
    resizeDrag = {
      pointerId: event.pointerId,
      startX: event.clientX,
      startY: event.clientY,
      startWidth: size.width,
      startHeight: size.height
    };
    (event.currentTarget as HTMLElement).setPointerCapture(event.pointerId);
  }

  function updateResize(event: PointerEvent) {
    if (!resizeDrag || resizeDrag.pointerId !== event.pointerId) {
      return;
    }
    const size = writeCenteredSearchPanelSize({
      width: resizeDrag.startWidth + event.clientX - resizeDrag.startX,
      height: resizeDrag.startHeight + event.clientY - resizeDrag.startY
    });
    void resizeSearchPanel(size).catch(() => undefined);
  }

  function endResize(event: PointerEvent) {
    if (!resizeDrag || resizeDrag.pointerId !== event.pointerId) {
      return;
    }
    updateResize(event);
    resizeDrag = null;
  }

  function highlightParts(text: string, indexes?: number[]) {
    const selected = new Set<number>();
    for (let index = 0; index < (indexes?.length ?? 0); index += 2) {
      const start = indexes?.[index] ?? 0;
      const length = indexes?.[index + 1] ?? 0;
      for (let offset = 0; offset < length; offset += 1) {
        selected.add(start + offset);
      }
    }
    return Array.from(text).map((character, index) => ({
      character,
      highlighted: selected.has(index)
    }));
  }

  function searchPanelStatusMessage(message: string, resultCount: number) {
    const trimmed = message.trim();
    if (!trimmed) {
      return '';
    }
    if (resultCount > 0 && (trimmed === 'Showing search results' || trimmed === 'Search is ready')) {
      return '';
    }
    return trimmed;
  }
</script>

<svelte:window onmousedown={markPanelInteraction} />

<section
  class="search-panel"
  {@attach panelEnter()}
  aria-label="Search results"
  tabindex="-1"
>
  <header class="search-panel-header" class:search-panel-header-centered={presentation === 'centered'}>
    {#if presentation === 'centered'}
      <div class="search-panel-scope-capsule">
        <svg class="search-panel-lens" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" aria-hidden="true">
          <circle cx="10" cy="10" r="6.5" />
          <path d="m15 15 6 6" />
        </svg>
        <Select
          class="search-panel-scope"
          placeholder="Search scope"
          value={searchScope}
          options={searchScopes}
          restoreFocusOnClose={false}
          onchange={(value) => {
            searchScope = value;
            announcePanelInteraction();
          }}
        />
      </div>
      <input
        bind:this={queryInput}
        aria-activedescendant={selectedRow?.domId}
        aria-autocomplete="list"
        aria-controls="search-results"
        aria-describedby="search-status"
        aria-expanded={true}
        role="combobox"
        aria-label="Search Everything"
        autocomplete="off"
        class="search-panel-query"
        maxlength={4096}
        placeholder="What are you looking for?"
        value={displayedQuery}
        oninput={updateQuery}
        onkeydown={handleQueryKeydown}
      />
      {#if displayedQuery}
        <IconButton
          class="search-panel-clear-button"
          label="Clear search"
          onclick={() => void clearCenteredSearch()}
        >
          ×
        </IconButton>
      {/if}
    {:else}
      <strong>Search</strong>
      <span>{query || 'Everything files and folders'}</span>
    {/if}
    <kbd aria-hidden={presentation === 'centered' ? true : undefined}>{presentation === 'centered' ? '↵' : 'Enter opens'}</kbd>
  </header>

  <div
    id="search-status"
    class="search-panel-status"
    role="status"
    aria-live="polite"
    aria-atomic="true"
  >
    {visibleStatusMessage}
  </div>

  <div
    id="search-results"
    class="result-list"
    role="listbox"
    tabindex="-1"
    aria-label="Search results"
  >
    {#if visibleRows.length}
      {#each visibleRows as row, index (row.rowKey)}
        {@const result = row.result}
        {@const hints = searchResultActionHints(result)}
        <div
          id={row.domId}
          class:result-selected={index === selectedRowIndex}
          class="result-row"
          role="option"
          tabindex="-1"
          draggable={result.kind === 'folder' && !!result.path}
          aria-selected={index === selectedRowIndex}
          {@attach trackVisibleRow(index)}
          onclick={() => selectRow(row)}
          ondblclick={() => activateRow(row)}
          onkeydown={(event) => handleOptionKeydown(event, row)}
          ondragstart={(event) => startFolderDrag(event, result)}
        >
          <span class="result-icon" aria-hidden="true">
            {#if iconSrc(result.iconUrl)}
              <img src={iconSrc(result.iconUrl)} alt="" draggable="false" onerror={() => markIconFailed(result.iconUrl ?? '')} />
            {:else}
              {result.kind.slice(0, 1).toUpperCase()}
            {/if}
          </span>
          <span class="result-copy">
            <strong>
              {#each highlightParts(result.title, result.titleHighlightData) as part, partIndex (partIndex)}
                <span class:result-highlight={part.highlighted}>{part.character}</span>
              {/each}
            </strong>
            <small>
              {#each highlightParts(result.subtitle, result.subtitleHighlightData) as part, partIndex (partIndex)}
                <span class:result-highlight={part.highlighted}>{part.character}</span>
              {/each}
            </small>
          </span>
          <span class="result-actions">
            <span class="result-action-primary">{hints.primary}</span>
            {#if hints.secondary === 'Pin' && result.kind === 'folder' && result.path}
              <span class="pin-folder" aria-hidden="true">Pin</span>
              <span class="pin-folder-shortcut">Ctrl+Enter</span>
            {:else if hints.secondary}
              <span class="result-kind">{hints.secondary}</span>
            {:else}
              <span class="result-kind">{result.kind}</span>
            {/if}
          </span>
        </div>
      {/each}
    {:else if visibleStatusMessage === ''}
      <div class="empty-state surface-state info">No search results matched</div>
    {/if}
  </div>
  {#if presentation === 'centered'}
    <button
      type="button"
      class="search-resize-grip"
      aria-label="Resize search panel"
      onpointerdown={beginResize}
      onpointermove={updateResize}
      onpointerup={endResize}
      onpointercancel={endResize}
    ></button>
  {/if}
</section>
