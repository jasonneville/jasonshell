import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import {
  IPC_COMMANDS
} from '../dist-tests/ipc/commands.js';
import {
  isCenteredSearchSurfaceContract
} from '../dist-tests/lib/searchPanel.js';

test('centered search command is registered in the frontend IPC map', () => {
  assert.equal(IPC_COMMANDS.showCenteredSearchPanel, 'show_centered_search_panel');
  assert.equal(IPC_COMMANDS.resizeSearchPanel, undefined, 'the live-resize command is replaced by set_panel_geometry');
});

test('top bar opens configured centered search from focus and typing without Ctrl+K reliance', () => {
  const source = readFileSync(new URL('../src/components/TopBar.svelte', import.meta.url), 'utf8');
  assert.match(source, /followShellSettings/);
  assert.match(source, /searchModeFromSettings\(settings\.ui\.searchMode\)/);
  assert.doesNotMatch(source, /function handleSearchFocus\(\)/);
  assert.doesNotMatch(source, /on:focus=\{handleSearchFocus\}/);
  assert.doesNotMatch(source, /Ctrl K/);
});

test('top-bar direct input path publishes lightweight pending state and queues deferred search work', () => {
  const source = readFileSync(new URL('../src/components/TopBar.svelte', import.meta.url), 'utf8');
  const inputHandler = source.match(/function handleSearchInput\(event: Event\) \{[\s\S]*?\n  \}/)?.[0] ?? '';
  assert.doesNotMatch(inputHandler, /queueSearchQueryProcessing/);
  assert.doesNotMatch(inputHandler, /applySearchQuery\(/);
  assert.doesNotMatch(inputHandler, /queueSearchPanelPublish\(/);
  assert.doesNotMatch(inputHandler, /openConfiguredPanel\(/);
  assert.doesNotMatch(inputHandler, /showSearchPanel\(/);
  assert.doesNotMatch(inputHandler, /showCenteredSearchPanel\(/);
  assert.doesNotMatch(inputHandler, /searchEngine\(/);
  assert.doesNotMatch(inputHandler, /buildVisibleSearchRows\(/);
  assert.doesNotMatch(inputHandler, /nextProgressiveSearchResultSet\(/);
  assert.doesNotMatch(inputHandler, /mergeSearchPanelResultsByStableKey\(/);

  assert.doesNotMatch(source, /let queuedSearchQueryTimer: number \| null = null;/);
  assert.doesNotMatch(source, /const SEARCH_QUERY_PROCESSING_DELAY_MS = 16;/);
  assert.doesNotMatch(source, /queueSearchQueryProcessing|flushQueuedSearchQuery|searchQueryProcessingQueue/);
});

test('centered search surface contract accepts screen-center combobox payloads', () => {
  assert.equal(isCenteredSearchSurfaceContract({
    label: 'search-panel',
    mode: 'centeredHotkey',
    requestId: 'req-1',
    query: 'plan',
    sequence: 10,
    anchor: 'screenCenter',
    closeReasons: ['escape', 'outsideClick', 'focusLoss', 'activation'],
    accessibility: {
      role: 'combobox',
      listboxId: 'search-results',
      activeOptionId: 'search-result-0'
    }
  }), true);
});

test('search panel surface owns centered input and movable-panel wiring (no private resize grip)', () => {
  const source = readFileSync(new URL('../src/components/SearchPanelSurface.svelte', import.meta.url), 'utf8');
  assert.match(source, /emitToTopBar\.query\(/);
  assert.match(source, /emitToTopBar\.key\(/);
  assert.match(source, /class="search-panel-query"/);
  assert.doesNotMatch(source, /search-resize-grip|resizeSearchPanel|writeCenteredSearchPanelSize/);
  assert.match(source, /MovablePanelChrome/);
});

test('centered search surface input owns combobox popup and status description', () => {
  const source = readFileSync(new URL('../src/components/SearchPanelSurface.svelte', import.meta.url), 'utf8');
  const inputTag = source.match(/<input\b[\s\S]*?class="search-panel-query"[\s\S]*?\/>/)?.[0] ?? '';
  const listboxTag = source.match(/<div\b[^<]*?id="search-results"[^<]*?role="listbox"[^<]*?>/)?.[0] ?? '';

  assert.match(inputTag, /role="combobox"/);
  assert.match(inputTag, /aria-autocomplete="list"/);
  assert.match(inputTag, /aria-expanded=\{true\}/);
  assert.match(inputTag, /aria-controls="search-results"/);
  assert.match(inputTag, /aria-activedescendant=\{selectedRow\?\.domId\}/);
  assert.match(inputTag, /aria-describedby="search-status"/);
  assert.match(source, /id="search-results"/);
  assert.match(source, /id="search-status"/);
  assert.match(listboxTag, /role="listbox"/);
  assert.match(listboxTag, /tabindex="-1"/);
  assert.doesNotMatch(listboxTag, /aria-activedescendant=/);
  assert.equal((inputTag.match(/aria-activedescendant=/g) ?? []).length, 1);
  assert.equal((listboxTag.match(/aria-activedescendant=/g) ?? []).length, 0);
});

test('centered search surface keeps listbox options non-tabbable and pin control out of tab flow', () => {
  const source = readFileSync(new URL('../src/components/SearchPanelSurface.svelte', import.meta.url), 'utf8');
  const optionTag = source.match(/<div\b[^<]*?role="option"[^<]*?>/)?.[0] ?? '';

  assert.match(optionTag, /role="option"/);
  assert.match(optionTag, /tabindex="-1"/);
  assert.match(optionTag, /aria-selected=\{index === selectedRowIndex\}/);
  assert.doesNotMatch(optionTag, /<button|MeltActionButton|on:click=\{\(event\) => pinFolderResult/);
  assert.doesNotMatch(optionTag, /tabindex="0"/);
});

test('centered search surface keeps selection and activation focus on the input', () => {
  const source = readFileSync(new URL('../src/components/SearchPanelSurface.svelte', import.meta.url), 'utf8');
  const queryHandler = source.match(/function handleQueryKeydown\(event: KeyboardEvent\) \{[\s\S]*?\n  \}/)?.[0] ?? '';

  assert.match(source, /function focusQueryInput\(\)/);
  assert.match(source, /selectRow\(row\)/);
  assert.match(source, /activateRow\(row\)/);
  assert.match(source, /isCtrlEnterHotkey\(event\)/);
  assert.match(source, /pinSelectedFolder\(\)/);
  assert.match(source, /void focusQueryInput\(\);/);
  assert.match(queryHandler, /if \(isCtrlEnterHotkey\(event\)\) \{/);
  assert.match(queryHandler, /if \(event\.key === 'ArrowDown'\)/);
  assert.match(queryHandler, /if \(event\.key === 'ArrowUp'\)/);
  assert.match(queryHandler, /if \(event\.key === 'Enter'\)/);
  assert.match(queryHandler, /if \(event\.key === 'Escape' && presentation === 'centered'\)/);
});

test('centered search surface targets top-bar explicitly for cross-window search intents', () => {
  const source = readFileSync(new URL('../src/components/SearchPanelSurface.svelte', import.meta.url), 'utf8');
  const queryEmit = source.match(/function queueQueryEmit\(value: string\) \{[\s\S]*?\n  \}/)?.[0] ?? '';
  assert.match(source, /let queryInputSequence = 0;/);
  assert.match(source, /const emitToTopBar = createSearchPanelEmitter\(undefined,/);
  assert.match(source, /queueQueryEmit\(value\)/);
  assert.match(queryEmit, /queryInputSequence \+= 1;/);
  assert.match(queryEmit, /query: value/);
  assert.match(queryEmit, /inputSequence: queryInputSequence/);
});

test('centered search surface keeps a local optimistic query draft while backend search catches up', () => {
  const source = readFileSync(new URL('../src/components/SearchPanelSurface.svelte', import.meta.url), 'utf8');
  assert.doesNotMatch(source, /let pendingQueryEmitValue: string \| null = null;/);
  assert.doesNotMatch(source, /let queryEmitTimer: number \| null = null;/);
  assert.match(source, /optimisticQueryDraft = value;/);
  assert.match(source, /value=\{displayedQuery\}/);
  assert.match(source, /if \(panelState\.query === '' \|\| optimisticQueryDraft === panelState\.query\) \{/);
  const queryEmit = source.match(/function queueQueryEmit\(value: string\) \{[\s\S]*?\n  \}/)?.[0] ?? '';
  assert.match(queryEmit, /function queueQueryEmit\(value: string\) \{/);
  assert.doesNotMatch(queryEmit, /window\.setTimeout|pendingQueryEmitValue|queryEmitTimer|queuedValue/);
});

test('centered search surface hides immediately on escape and only refocuses when panel focus is elsewhere', () => {
  const source = readFileSync(new URL('../src/components/SearchPanelSurface.svelte', import.meta.url), 'utf8');
  const hideHandler = source.match(/function hideCenteredPanelImmediately\(\) \{[\s\S]*?\n  \}/)?.[0] ?? '';
  assert.match(source, /import \{\s*getSearchPanelPayload,\s*hideSearchPanel,/);
  assert.match(hideHandler, /queryInput\?\.blur\(\);/);
  assert.match(hideHandler, /void hideSearchPanel\(\)\.catch\(\(\) => undefined\);/);
  assert.match(source, /function shouldFocusCenteredQueryInput\(\) \{/);
  assert.match(source, /document\.activeElement === queryInput/);
  assert.match(source, /document\.activeElement instanceof HTMLElement && document\.activeElement\.closest\('\.search-panel'\)/);
  assert.doesNotMatch(source, /if \(event\.payload\.presentation === 'centered'\) \{\s*void focusQueryInput\(\);/);
});
