<script lang="ts">
  import './SearchPanelSurface.css';
  import { onMount, tick, untrack } from 'svelte';
  import { iconSrc, markIconFailed } from '../lib/iconFailures.svelte';
  import { listenHere, subscribeAll } from '../ipc/subscriptions';
  import { createLatest } from '../lib/latest';
  import { highlightRuns } from '../lib/searchHighlight';
  import { EVENTS } from '../ipc/events.js';
  import type { RunSearchResultActionResponse, SearchActionRequest } from '../ipc/bindings.js';
  import { Button, IconButton, panelEnter, panelExit, Select } from '../ui';
  import {
    getSearchPanelPayload,
    hideSearchPanel,
    readCenteredSearchPanelSize,
    resizeSearchPanel,
    SEARCH_PANEL_SELECTION_EVENT,
    SEARCH_PANEL_UPDATE_EVENT,
    writeCenteredSearchPanelSize,
    type CenteredSearchPanelSize,
    type SearchPanelPayload,
    type SearchPanelResult,
    type SearchPanelSelection
  } from '../lib/searchPanel';
  import { searchPanelPayloadSignature } from '../lib/systemSearchState';
  import {
    applySearchPanelPayload,
    defaultSearchPanelViewState,
    shouldRevealSelectedResult,
    withoutClipboardRows
  } from '../lib/searchPanelState';
  import type { ActionPanelTarget } from '../features/search/actionPanel.svelte';
  import SearchActionPanel from '../features/search/SearchActionPanel.svelte';
  import SearchResultGlyph from '../features/search/SearchResultGlyph.svelte';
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
    searchResultKindLabel,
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
    { value: 'clipboard', label: 'Clipboard' },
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
    last: CenteredSearchPanelSize | null;
  } | null = null;
  let actionTarget = $state.raw<ActionPanelTarget | null>(null);
  // An interim payload may omit the bound row for a moment; nothing runs until it is back.
  let actionTargetPresent = $state(true);
  let actionNotice = $state('');
  // Sequence of the search that supplied the rows on screen: a typing payload keeps the older rows.
  let resultSequence = $state(0);
  // An action the top bar never answers (it closed, the relay dropped) must not leave the panel busy forever.
  const ACTION_ANSWER_TIMEOUT_MS = 15_000;
  const pendingActions = new Map<string, { settle: (response: RunSearchResultActionResponse) => void; timer: number }>();
  const query = $derived(panelState.query);
  const displayedQuery = $derived(optimisticQueryDraft ?? query);
  const results = $derived(panelState.results);
  const selectedIndex = $derived(panelState.selectedIndex);
  const statusMessage = $derived(panelState.statusMessage);
  const presentation = $derived(panelState.presentation);
  // Filter after building so activation retains the supplied result index and record key.
  // Reserve rows (beyond the top-N cut) appear only in a specific scope of the centered panel.
  const scopedPanel = $derived(presentation === 'centered' && searchScope !== 'all');
  const visibleRows = $derived(buildVisibleSearchRows(results, { includeReserve: scopedPanel }).filter((row) =>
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
  // A relay the top bar never received: shown until the next live update proves the channel works again.
  let relayFailed = $state(false);
  const visibleStatusMessage = $derived(
    actionNotice || (relayFailed ? 'Search unavailable' : searchPanelStatusMessage(statusMessage, results.length))
  );
  const emitToTopBar = createSearchPanelEmitter(undefined, (error) => {
    console.error('[jasonshell] search panel query relay failed', error);
    relayFailed = true;
  }, () => { relayFailed = false; });
  // Signature of the last payload applied (live or polled); an unchanged poll is not re-applied.
  let lastAppliedSignature: string | null = null;

  // Reveal only when the selected row or row count changes; the reveal itself reads other state untracked.
  $effect(() => {
    const index = selectedRowIndex;
    const count = visibleRows.length;
    untrack(() => { void revealSelectedResult(index, count); });
  });

  function applyPayload(payload: SearchPanelPayload | null) {
    lastAppliedSignature = payload ? searchPanelPayloadSignature(payload) : lastAppliedSignature;
    const previousQuery = panelState.query.trim();
    panelState = applySearchPanelPayload(panelState, payload);
    if (panelState.phase !== 'typing') {
      resultSequence = panelState.sequence;
    }
    syncActionPanel(panelState.query.trim() !== previousQuery);
    if (panelState.query === '' || optimisticQueryDraft === panelState.query) {
      optimisticQueryDraft = null;
    }
  }

  function restartFallbackToken() {
    fallbackToken = fallbackPolls.begin();
  }

  onMount(() => {
    const unsubscribe = subscribeAll([
      () => listenHere<{ requestId: string; response: RunSearchResultActionResponse }>(EVENTS.searchPanelActionResult, ({ payload }) => {
        const pending = pendingActions.get(payload.requestId);
        if (!pending) return;
        window.clearTimeout(pending.timer);
        pendingActions.delete(payload.requestId);
        pending.settle(payload.response);
      }),
      // Highlight-only change: applied only to the payload it was made for and to the row it names.
      () => listenHere<SearchPanelSelection>(SEARCH_PANEL_SELECTION_EVENT, ({ payload }) => {
        const row = payload ? panelState.results[payload.index] : undefined;
        if (
          !row ||
          payload.sequence !== panelState.sequence ||
          (row.recordKey ?? undefined) !== (payload.recordKey ?? undefined) ||
          payload.index === panelState.selectedIndex
        ) return;
        panelState = { ...panelState, selectedIndex: payload.index };
      }),
      () => listenHere<SearchPanelPayload>(SEARCH_PANEL_UPDATE_EVENT, (event) => {
        restartFallbackToken();
        stopFallbackPolling();
        fallbackAttempt = 0;
        relayFailed = false;
        // The panel was emptied (closed): a failed query relay must not be replayed into the next open.
        if (!event.payload?.query?.trim()) {
          // Only a failed relay awaiting its retry is dropped; a query still in flight (fast retype) is kept.
          emitToTopBar.cancelPendingQueryRetry();
          needsRearm = true;
        }
        applyPayload(event.payload);
        if (shouldFocusCenteredQueryInput()) {
          void focusQueryInput();
        }
        // The live channel works for this open: the fallback poll is not rescheduled.
      })
    ]);
    scheduleFallbackPoll(0);
    // The shell hides this window the moment it loses focus: clipboard previews do not stay in memory.
    const dropClipboardRows = () => {
      panelState = withoutClipboardRows(panelState);
      // The shell hides this window on blur: a failed query relay awaiting its retry must not reopen search.
      emitToTopBar.cancelPendingQueryRetry();
      needsRearm = true;
    };
    window.addEventListener('blur', dropClipboardRows);

    return () => {
      window.removeEventListener('blur', dropClipboardRows);
      dropPendingActions();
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
        const firstPayload = payload !== null && lastAppliedSignature === null;
        if (!payload || lastAppliedSignature !== searchPanelPayloadSignature(payload)) {
          applyPayload(payload);
          // Only the payload that opens the panel focuses the input; later polls must not steal focus.
          if (firstPayload && shouldFocusCenteredQueryInput()) {
            void focusQueryInput();
          }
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

  // The shell shows and hides this window without remounting it: each show is a new open and re-arms the poll.
  let needsRearm = false;
  function rearmFallbackPolling() {
    if (!needsRearm || document.visibilityState === 'hidden') return;
    needsRearm = false;
    lastAppliedSignature = null;
    fallbackAttempt = 0;
    restartFallbackToken();
    stopFallbackPolling();
    scheduleFallbackPoll(0);
  }

  function stopFallbackPolling() {
    if (fallbackTimer !== null) {
      window.clearTimeout(fallbackTimer);
      fallbackTimer = null;
    }
  }

  // The input is ahead of the controller (optimistic draft): the rows on screen belong to an earlier query.
  function rowsLagDraft() {
    return displayedQuery.trim() !== query.trim();
  }

  function activateRow(row: SearchVisibleRow) {
    if (rowsLagDraft()) return;
    markPanelInteraction();
    emitToTopBar.activate(searchVisibleRowIdentity(row));
  }

  // Shift+Enter shows a Quick Commands row in its panel; every other row has nothing to reveal.
  function revealRow(row: SearchVisibleRow): boolean {
    if (quickCommandIdForResult(row.result) === null) {
      return false;
    }
    if (rowsLagDraft()) return true;
    markPanelInteraction();
    emitToTopBar.activate({ ...searchVisibleRowIdentity(row), intent: 'reveal' });
    return true;
  }

  function updateQuery(event: Event) {
    const input = event.currentTarget as HTMLInputElement;
    if (actionTarget) {
      input.value = displayedQuery;
      return;
    }
    const value = input.value;
    actionNotice = '';
    optimisticQueryDraft = value;
    // The query goes first: it is the relay whose failure is reported and retried.
    queueQueryEmit(value);
    announcePanelInteraction();
  }

  async function clearCenteredSearch() {
    optimisticQueryDraft = '';
    announcePanelInteraction();
    queueQueryEmit('');
    await tick();
    queryInput?.focus({ preventScroll: true });
  }

  // ---- Ctrl+K action panel -----------------------------------------------------------------

  function handleActionHotkey(event: KeyboardEvent) {
    if (event.defaultPrevented || event.key.toLowerCase() !== 'k') return;
    if (!event.ctrlKey || event.altKey || event.metaKey || event.shiftKey) return;
    event.preventDefault();
    if (!event.repeat) toggleActions(focusedRow(event.target) ?? selectedRow);
  }

  function focusedRow(target: EventTarget | null): SearchVisibleRow | null {
    const id = target instanceof Element ? target.closest('.result-row')?.id : undefined;
    return visibleRows.find((row) => row.domId === id) ?? null;
  }

  function toggleActions(row: SearchVisibleRow | null) {
    if (actionTarget) {
      closeActions();
      return;
    }
    const recordKey = row?.result.recordKey;
    if (!row || !recordKey) return;
    actionNotice = '';
    actionTargetPresent = true;
    actionTarget = { resultId: row.id, recordKey, resultIndex: row.resultIndex, title: row.result.title };
    announcePanelInteraction();
  }

  function closeActions(message?: string | null) {
    const target = actionTarget;
    if (!target) return;
    actionTarget = null;
    dropPendingActions();
    actionNotice = message ?? '';
    void restoreFocusAfterActions(target);
  }

  async function restoreFocusAfterActions(target: ActionPanelTarget) {
    await tick();
    if (queryInput) queryInput.focus({ preventScroll: true });
    else resultRows[visibleRows.findIndex((row) => isActionTarget(row.result, target))]?.focus({ preventScroll: true });
  }

  function isActionTarget(result: SearchPanelResult, target: ActionPanelTarget) {
    return result.id === target.resultId && result.recordKey === target.recordKey;
  }

  /** Follow the bound row by identity through streaming payloads; another query or a lost row ends the panel. */
  function syncActionPanel(queryChanged: boolean) {
    if (queryChanged) actionNotice = '';
    const target = actionTarget;
    if (!target) return;
    if (queryChanged) {
      closeActions();
      return;
    }
    actionTargetPresent = panelState.results.some((result) => isActionTarget(result, target));
    if (!actionTargetPresent && panelState.phase === 'complete') {
      closeActions('Result is no longer available');
    }
  }

  function dropPendingActions() {
    for (const pending of pendingActions.values()) window.clearTimeout(pending.timer);
    pendingActions.clear();
  }

  function runAction(request: SearchActionRequest): Promise<RunSearchResultActionResponse> {
    return new Promise((resolve, reject) => {
      const forget = () => {
        const pending = pendingActions.get(request.requestId);
        if (pending) window.clearTimeout(pending.timer);
        pendingActions.delete(request.requestId);
      };
      const timer = window.setTimeout(() => {
        pendingActions.delete(request.requestId);
        reject(new Error('The action did not answer in time'));
      }, ACTION_ANSWER_TIMEOUT_MS);
      pendingActions.set(request.requestId, { settle: resolve, timer });
      emitToTopBar.action(request).catch((error) => {
        forget();
        reject(error);
      });
    });
  }

  function handleQueryKeydown(event: KeyboardEvent) {
    if (actionTarget) {
      if (['ArrowDown', 'ArrowUp', 'Enter', 'Escape'].includes(event.key)) {
        event.preventDefault();
        if (event.key === 'Escape' && !event.repeat) closeActions();
      }
      return;
    }
    // Held down since dismissing the action panel: that press is spent.
    if (event.key === 'Escape' && event.repeat) {
      event.preventDefault();
      return;
    }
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
    if (!selectedRow?.result.path || selectedRow.result.kind !== 'folder' || rowsLagDraft()) {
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
    emitToTopBar.cancelQuery();
    needsRearm = true;
    fallbackPolls.retire();
    stopFallbackPolling();
    void hideSearchPanel().catch(() => undefined);
    announcePanelInteraction();
    emitToTopBar.key('Escape');
  }

  function queueQueryEmit(value: string) {
    queryInputSequence += 1;
    emitToTopBar.query({
      query: value,
      inputSequence: queryInputSequence,
      ...(searchScope === 'clipboard' ? { scope: 'clipboard' as const } : {})
    });
  }

  function changeScope(value: string) {
    // Every other scope filters the rows already here; clipboard history is only searched on request.
    const requery = (value === 'clipboard') !== (searchScope === 'clipboard');
    searchScope = value;
    announcePanelInteraction();
    if (requery) queueQueryEmit(displayedQuery);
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
      startHeight: size.height,
      last: null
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
    resizeDrag.last = size;
    void resizeSearchPanel(size).catch(() => undefined);
  }

  /** Rust owns the stored size: commit what the user last saw, once, and only if the drag moved. */
  function endResize(event: PointerEvent) {
    if (!resizeDrag || resizeDrag.pointerId !== event.pointerId) {
      return;
    }
    const size = resizeDrag.last;
    resizeDrag = null;
    if (size) void resizeSearchPanel({ ...size, commit: true }).catch(() => undefined);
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

<svelte:window onmousedown={markPanelInteraction} onkeydown={handleActionHotkey} onfocus={rearmFallbackPolling} />
<svelte:document onvisibilitychange={rearmFallbackPolling} />

<section
  class="search-panel"
  class:search-panel-docked={presentation === 'anchored'}
  {@attach panelEnter()}
  {@attach panelExit()}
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
          onchange={changeScope}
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

  <div class="search-panel-body">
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
          {@const icon = iconSrc(result.iconUrl)}
          {@const titleRuns = highlightRuns(result.title, result.titleHighlightData)}
          {@const subtitleRuns = highlightRuns(result.subtitle, result.subtitleHighlightData)}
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
              {#if icon}
                <img src={icon} alt="" draggable="false" onerror={() => markIconFailed(result.iconUrl ?? '')} />
              {:else}
                <SearchResultGlyph {result} />
              {/if}
            </span>
            <span class="result-copy">
              <strong>
                {#each titleRuns as run, runIndex (runIndex)}{#if run.highlighted}<mark class="result-highlight" role="presentation">{run.text}</mark>{:else}{run.text}{/if}{/each}
              </strong>
              <small>
                {#each subtitleRuns as run, runIndex (runIndex)}{#if run.highlighted}<mark class="result-highlight" role="presentation">{run.text}</mark>{:else}{run.text}{/if}{/each}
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
                <span class="result-kind">{searchResultKindLabel(result)}</span>
              {/if}
              {#if presentation === 'anchored' && index === selectedRowIndex && result.recordKey}
                <!-- Mouse affordance only: keyboard users press Ctrl+K itself, so it stays out of the tab order and the tree. -->
                <Button
                  variant="ghost"
                  size="sm"
                  class="result-more"
                  data-search-actions-trigger
                  tabindex={-1}
                  aria-hidden="true"
                  onclick={(event) => {
                    event.stopPropagation();
                    toggleActions(row);
                  }}
                >Ctrl+K</Button>
              {/if}
            </span>
          </div>
        {/each}
      {:else if visibleStatusMessage === ''}
        <div class="empty-state surface-state info">No search results matched</div>
      {/if}
    </div>
    {#if actionTarget}
      {#key actionTarget}
        <SearchActionPanel
          target={actionTarget}
          sequence={resultSequence}
          available={actionTargetPresent}
          onclose={closeActions}
          onrun={runAction}
        />
      {/key}
    {/if}
  </div>
  {#if presentation === 'centered' && visibleRows.length}
    <footer class="search-panel-footer">
      <span class="search-panel-footer-hint">
        {#if selectedRow}{searchResultActionHints(selectedRow.result).primary}<kbd>Enter</kbd>{/if}
      </span>
      <Button
        variant="ghost"
        size="sm"
        data-search-actions-trigger
        aria-haspopup="dialog"
        aria-expanded={actionTarget !== null}
        disabled={!selectedRow?.result.recordKey && !actionTarget}
        onclick={() => toggleActions(selectedRow)}
      >
        Actions <kbd>Ctrl+K</kbd>
      </Button>
    </footer>
  {/if}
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
