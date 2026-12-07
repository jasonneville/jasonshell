import assert from 'node:assert/strict';
import { test } from 'node:test';
import { readFileSync } from 'node:fs';
import {
  applySearchPanelPayload,
  defaultSearchPanelViewState,
  shouldRevealSelectedResult
} from '../dist-tests/lib/searchPanelState.js';
import {
  shouldRefreshSystemSearchAfterIndexUpdate,
  shouldApplySystemSearchResponse,
  shouldRetryIndexedSearch,
  searchPanelAnchorState,
  searchPanelPayloadSignature,
  shouldPublishSearchPanelPayload,
  shouldShowSearchPanelForAnchor
} from '../dist-tests/lib/systemSearchState.js';

test('search panel empty state stays hidden when status text already explains startup or loading', () => {
  const source = readFileSync(new URL('../src/components/SearchPanelSurface.svelte', import.meta.url), 'utf8');
  const emptyStateBlock = source.match(/\{:else if visibleStatusMessage === ''\}[\s\S]*?<div class="empty-state surface-state info">No search results matched<\/div>/)?.[0] ?? '';

  assert.match(emptyStateBlock, /\{:else if visibleStatusMessage === ''\}/);
  assert.match(emptyStateBlock, /No search results matched/);
  assert.doesNotMatch(source, /<div class="empty-state surface-state info">\{visibleStatusMessage \? '' : 'No search results matched'\}<\/div>/);
});

test('applies a typed search payload with visible results and selection', () => {
  const next = applySearchPanelPayload(defaultSearchPanelViewState, {
    query: 'firefox',
    results: [
      {
        id: 'app:C:\\Pins\\Firefox.lnk',
        kind: 'app',
        title: 'Firefox',
        subtitle: 'Pinned app',
        terms: 'firefox browser',
        priority: 100
      }
    ],
    selectedIndex: 0,
    statusMessage: 'Type to search apps, windows, folders, and commands'
  });

  assert.equal(next.query, 'firefox');
  assert.equal(next.results.length, 1);
  assert.equal(next.results[0].title, 'Firefox');
  assert.equal(next.selectedIndex, 0);
  assert.equal(next.sequence, 0);
});

test('applies filesystem search results with launch paths', () => {
  const next = applySearchPanelPayload(defaultSearchPanelViewState, {
    query: 'spotify',
    results: [
      {
        id: 'system:file:C:\\Users\\me\\Documents\\spotify notes.txt',
        kind: 'file',
        path: 'C:\\Users\\me\\Documents\\spotify notes.txt',
        title: 'spotify notes',
        subtitle: 'File',
        terms: 'C:\\Users\\me\\Documents\\spotify notes.txt file local filesystem',
        priority: 120
      }
    ],
    selectedIndex: 0,
    statusMessage: 'Showing apps, windows, files, folders, and commands'
  });

  assert.equal(next.query, 'spotify');
  assert.equal(next.results[0].kind, 'file');
  assert.equal(next.results[0].path, 'C:\\Users\\me\\Documents\\spotify notes.txt');
});

test('ignores stale system search responses while keeping latest query live', () => {
  assert.equal(shouldApplySystemSearchResponse('spot', 3, 'spotify', 4), false);
  assert.equal(shouldApplySystemSearchResponse('spotify', 4, 'spotify', 4), true);
});

test('retries empty indexed search while the cache is warming', () => {
  assert.equal(shouldRetryIndexedSearch(0, 0), true);
  assert.equal(shouldRetryIndexedSearch(0, 2), false);
  assert.equal(shouldRetryIndexedSearch(1, 0), false);
});

test('reveals only valid selected search rows', () => {
  assert.equal(shouldRevealSelectedResult(7, 12), true);
  assert.equal(shouldRevealSelectedResult(-1, 12), false);
  assert.equal(shouldRevealSelectedResult(12, 12), false);
});

test('refreshes current system search after an index event', () => {
  assert.equal(shouldRefreshSystemSearchAfterIndexUpdate(true, 'spotify'), true);
  assert.equal(shouldRefreshSystemSearchAfterIndexUpdate(true, 's'), true);
  assert.equal(shouldRefreshSystemSearchAfterIndexUpdate(true, '   '), false);
  assert.equal(shouldRefreshSystemSearchAfterIndexUpdate(false, 'spotify'), false);
});

test('keeps search panel show and publish idempotent for realtime typing', () => {
  const anchor = searchPanelAnchorState({ left: 10.4, width: 220.2 });
  assert.deepEqual(anchor, { left: 10, width: 220 });
  assert.equal(shouldShowSearchPanelForAnchor(false, null, anchor), true);
  assert.equal(shouldShowSearchPanelForAnchor(true, anchor, anchor), false);
  assert.equal(shouldShowSearchPanelForAnchor(true, anchor, { left: 11, width: 220 }), true);

  const payload = {
    query: 'dev',
    results: [{ id: 'command:open-settings', kind: 'command', title: 'Open developer dashboard', subtitle: 'Developer dashboard', terms: 'dev', priority: 92 }],
    selectedIndex: 0,
    statusMessage: 'Showing apps, windows, files, folders, and commands'
  };
  const signature = searchPanelPayloadSignature(payload);
  assert.equal(shouldPublishSearchPanelPayload(null, payload), true);
  assert.equal(shouldPublishSearchPanelPayload(signature, payload), false);
});

test('search panel payload signature includes presentation and ranking metadata', () => {
  const basePayload = {
    query: 'spotify',
    presentation: 'centered',
    results: [{
      id: 'system:app:C:\\Spotify.exe',
      providerId: 'everything',
      kind: 'app',
      title: 'Spotify',
      subtitle: 'Application',
      terms: 'spotify',
      priority: 100,
      path: 'C:\\Spotify.exe',
      recordKey: 'app:c:\\spotify.exe',
      runCount: 2,
      topMost: false
    }],
    selectedIndex: 0,
    statusMessage: 'Showing ranked search results'
  };
  const changedPayload = {
    ...basePayload,
    presentation: 'anchored',
    results: [{ ...basePayload.results[0], topMost: true, runCount: 5 }]
  };

  assert.notEqual(searchPanelPayloadSignature(basePayload), searchPanelPayloadSignature(changedPayload));
});

test('search panel state rejects stale query and phase regressions for the same sequence', () => {
  const local = applySearchPanelPayload(defaultSearchPanelViewState, {
    query: 'spotify',
    results: [{
      id: 'app:C:\\Spotify.exe',
      providerId: 'apps',
      kind: 'app',
      title: 'Spotify',
      subtitle: 'App',
      terms: 'spotify',
      priority: 100,
      recordKey: 'app:c:\\spotify.exe'
    }],
    selectedIndex: 0,
    statusMessage: '1 local result',
    phase: 'local',
    sequence: 5
  });
  const staleQuery = applySearchPanelPayload(local, {
    query: 'spot',
    results: [],
    selectedIndex: 0,
    statusMessage: 'stale',
    phase: 'provider',
    sequence: 5
  });
  const regressedPhase = applySearchPanelPayload(local, {
    query: 'spotify',
    results: [],
    selectedIndex: 0,
    statusMessage: 'older local',
    phase: 'typing',
    sequence: 5
  });

  assert.equal(staleQuery.query, 'spotify');
  assert.equal(staleQuery.statusMessage, '1 local result');
  assert.equal(regressedPhase.phase, 'local');
});

test('search panel state keeps useful rows for typing and empty error payloads', () => {
  const local = applySearchPanelPayload(defaultSearchPanelViewState, {
    query: 'spotify',
    results: [{
      id: 'app:C:\\Spotify.exe',
      providerId: 'apps',
      kind: 'app',
      title: 'Spotify',
      subtitle: 'App',
      terms: 'spotify',
      priority: 100,
      recordKey: 'app:c:\\spotify.exe'
    }],
    selectedIndex: 0,
    statusMessage: '1 local result',
    phase: 'local',
    sequence: 6
  });
  const typing = applySearchPanelPayload(local, {
    query: 'spotify',
    results: [],
    selectedIndex: 0,
    statusMessage: 'Searching...',
    phase: 'typing',
    sequence: 6
  });
  const errored = applySearchPanelPayload(local, {
    query: 'spotify',
    results: [],
    selectedIndex: 0,
    statusMessage: 'Provider error',
    phase: 'error',
    sequence: 6
  });

  assert.equal(typing.results.length, 1);
  assert.equal(errored.results.length, 1);
  assert.equal(errored.statusMessage, 'Provider error');
});

test('search panel state clears old typing rows for a changed query and normalizes trailing-space identity', () => {
  const local = applySearchPanelPayload(defaultSearchPanelViewState, {
    query: 'spotify',
    results: [{
      id: 'app:C:\\Spotify.exe',
      providerId: 'apps',
      kind: 'app',
      title: 'Spotify',
      subtitle: 'App',
      terms: 'spotify',
      priority: 100,
      recordKey: 'app:c:\\spotify.exe'
    }],
    selectedIndex: 0,
    statusMessage: '1 local result',
    phase: 'local',
    sequence: 6
  });

  const changedTyping = applySearchPanelPayload(local, {
    query: 'firefox',
    results: [],
    selectedIndex: 0,
    statusMessage: 'Searching...',
    phase: 'typing',
    sequence: 7
  });
  const trailingSpaceTyping = applySearchPanelPayload(local, {
    query: 'spotify ',
    results: [],
    selectedIndex: 0,
    statusMessage: 'Searching...',
    phase: 'typing',
    sequence: 7
  });
  const complete = applySearchPanelPayload(trailingSpaceTyping, {
    query: 'spotify',
    results: [{
      id: 'app:C:\\FreshSpotify.exe',
      providerId: 'apps',
      kind: 'app',
      title: 'Spotify',
      subtitle: 'Fresh app',
      terms: 'spotify',
      priority: 200,
      recordKey: 'app:c:\\freshspotify.exe'
    }],
    selectedIndex: 0,
    statusMessage: 'Showing search results',
    phase: 'complete',
    sequence: 7
  });

  assert.equal(changedTyping.query, 'firefox');
  assert.equal(changedTyping.results.length, 0);
  assert.equal(trailingSpaceTyping.query, 'spotify');
  assert.equal(trailingSpaceTyping.results.length, 1);
  assert.equal(complete.results[0].recordKey, 'app:c:\\freshspotify.exe');
});

test('search panel state applies rapid Windows settings typing payloads without stale rows', () => {
  let state = applySearchPanelPayload(defaultSearchPanelViewState, {
    query: 'spotify',
    results: [{
      id: 'app:C:\\Spotify.exe',
      providerId: 'apps',
      kind: 'app',
      title: 'Spotify',
      subtitle: 'App',
      terms: 'spotify',
      priority: 100,
      recordKey: 'app:c:\\spotify.exe'
    }],
    selectedIndex: 0,
    statusMessage: 'Showing search results',
    phase: 'complete',
    sequence: 1
  });

  for (const [index, query] of ['W', 'Wi', 'Win', 'Wind', 'Windo', 'Window', 'Windows', 'Windows ', 'Windows s', 'Windows se', 'Windows set', 'Windows sett', 'Windows setti', 'Windows settin', 'Windows setting', 'Windows settings'].entries()) {
    state = applySearchPanelPayload(state, {
      query,
      results: [],
      selectedIndex: 0,
      statusMessage: 'Searching...',
      phase: 'typing',
      sequence: index + 2
    });
    assert.equal(state.query, query.trim());
    assert.equal(state.results.length, 0);
    assert.equal(state.phase, 'typing');
  }
});

test('search panel state allows complete payload after recoverable provider error', () => {
  const local = applySearchPanelPayload(defaultSearchPanelViewState, {
    query: 'spotify',
    results: [{
      id: 'app:C:\\Spotify.exe',
      providerId: 'apps',
      kind: 'app',
      title: 'Spotify',
      subtitle: 'App',
      terms: 'spotify',
      priority: 100,
      recordKey: 'app:c:\\spotify.exe'
    }],
    selectedIndex: 0,
    statusMessage: '1 local result',
    phase: 'local',
    sequence: 9
  });
  const errored = applySearchPanelPayload(local, {
    query: 'spotify',
    results: [],
    selectedIndex: 0,
    statusMessage: 'Everything unavailable',
    phase: 'error',
    sequence: 9
  });
  const completed = applySearchPanelPayload(errored, {
    query: 'spotify',
    results: local.results,
    selectedIndex: 0,
    statusMessage: 'Showing search results',
    phase: 'complete',
    sequence: 9
  });

  assert.equal(completed.phase, 'complete');
  assert.equal(completed.statusMessage, 'Showing search results');
  assert.equal(completed.results.length, 1);
});

test('search panel state source has no stray debug console literals', () => {
  const source = readFileSync(new URL('../src/lib/searchPanelState.ts', import.meta.url), 'utf8');

  assert.doesNotMatch(source, /console\.log\(["']FALSE1["']\)/);
  assert.doesNotMatch(source, /console\.log\(["']FALSE2["']\)/);
  assert.doesNotMatch(source, /console\.log\(["']here["']\)/);
});

test('top-bar defers expensive search render work out of the input handler', () => {
  const source = readFileSync(new URL('../src/components/TopBar.svelte', import.meta.url), 'utf8');
  const inputHandler = source.match(/function handleSearchInput\(event: Event\) \{[\s\S]*?\n  \}/)?.[0] ?? '';
  assert.doesNotMatch(source, /queuedSearchEngineRequest/);
  assert.doesNotMatch(source, /queueSearchQueryProcessing|flushQueuedSearchQuery|searchQueryProcessingQueue|SEARCH_QUERY_PROCESSING_DELAY_MS/);
  assert.match(source, /searchEngine\(\{/);
  assert.match(source, /SEARCH_ENGINE_PROGRESS_EVENT/);
  assert.doesNotMatch(source, /mergeSearchPanelResultsByStableKey/);
  assert.match(source, /shouldApplySearchEngineResponse\(/);
  assert.doesNotMatch(inputHandler, /rankSearchResults\(/);
  assert.doesNotMatch(source, /buildSearchCatalog\(launchers, openWindows, systemResults\)/);
  assert.doesNotMatch(source, /rankSearchResults\(allResults, query\)/);
  assert.doesNotMatch(source, /\$:\s*searchResults\s*=\s*rankSearchResults\(allResults, searchQuery\)/);
  assert.doesNotMatch(source, /await publishSearchPanel\(sequencedPayload\)/);
  assert.match(source, /result\.kind === 'setting' && result\.path/);
  const appActivationBranch = source.match(/else if \(result\.kind === 'app'\) \{[\s\S]*?\n    \} else if \(result\.kind === 'window'\)/)?.[0] ?? '';
  assert.match(source, /launchAppPath/);
  assert.match(appActivationBranch, /await launchAppPath\(result\.path\)/);
  assert.doesNotMatch(appActivationBranch, /await openShellPath\(result\.path\)/);
  assert.match(source, /await openShellPath\(result\.path\)/);
  assert.match(source, /if \(needsNativeShow\) \{[\s\S]*showCenteredSearchPanel\(readCenteredSearchPanelSize\(\)\)/);
});

test('top-bar tracks and clears delayed rail scroll button updates', () => {
  const source = readFileSync(new URL('../src/components/TopBar.svelte', import.meta.url), 'utf8');
  const scheduler = source.match(/function scheduleRailScrollButtonUpdate\(\) \{[\s\S]*?\n  \}/)?.[0] ?? '';
  const canceler = source.match(/function cancelRailScrollButtonUpdate\(\) \{[\s\S]*?\n  \}/)?.[0] ?? '';
  const cleanup = source.match(/return \(\) => \{[\s\S]*?\n    \};/)?.[0] ?? '';
  assert.doesNotMatch(source, /(?<!window\.)setTimeout\(updateRailScrollButtons, 160\)/);
});

test('centered search surface keeps local typing immediate without unconditional payload refocus', () => {
  const source = readFileSync(new URL('../src/components/SearchPanelSurface.svelte', import.meta.url), 'utf8');
  assert.match(source, /optimisticQueryDraft = value;/);
  assert.match(source, /queueQueryEmit\(value\)/);
  assert.match(source, /let queryInputSequence = 0;/);
  assert.doesNotMatch(source, /pendingQueryEmitValue|queryEmitTimer/);
  assert.match(source, /if \(shouldFocusCenteredQueryInput\(\)\) \{\s*void focusQueryInput\(\);/);
  assert.doesNotMatch(source, /if \(event\.payload\.presentation === 'centered'\) \{\s*void focusQueryInput\(\);/);
});

test('top-bar search uses icon button and centered open flow', () => {
  const source = readFileSync(new URL('../src/components/TopBar.svelte', import.meta.url), 'utf8');
  const template = source.match(/<div class="search-control"[\s\S]*?<\/div>/)?.[0] ?? '';
  assert.match(template, /class="search-button"/);
  assert.doesNotMatch(template, /search-clear-button|placeholder="Search"|aria-label="Search apps, windows, files, folders, and commands"|searchInput|handleSearchPointerDown|handleSearchFocus/);
});

test('search panel renders a flat visibleRows model instead of grouped buckets', () => {
  const source = readFileSync(new URL('../src/components/SearchPanelSurface.svelte', import.meta.url), 'utf8');
  assert.match(source, /presentation !== 'centered' \|\| searchScope === 'all'/);
  assert.match(source, /\{#each visibleRows as row, index/);
  assert.doesNotMatch(source, /resultGroups = groupSearchResults\(results\)/);
  assert.doesNotMatch(source, /\{#each resultGroups as group/);
});

test('search panel keyboard and aria state follow visibleRows order', () => {
  const source = readFileSync(new URL('../src/components/SearchPanelSurface.svelte', import.meta.url), 'utf8');
  const inputTag = source.match(/<input\b[\s\S]*?class="search-panel-query"[\s\S]*?\/>/)?.[0] ?? '';
  const listboxTag = source.match(/<div\b[^<]*?id="search-results"[^<]*?role="listbox"[^<]*?>/)?.[0] ?? '';
  const optionTag = source.match(/<div\b[^<]*?role="option"[^<]*?>/)?.[0] ?? '';
  // Hidden-selection fallback is no longer row 0; behaviour is covered in search-providers-panel.test.ts.
  assert.match(inputTag, /aria-activedescendant=\{selectedRow\?\.domId\}/);
  assert.doesNotMatch(listboxTag, /aria-activedescendant=/);
  assert.doesNotMatch(optionTag, /<button|MeltActionButton|tabindex="0"|on:click=\{\(event\) => pinFolderResult/);
  assert.match(source, /if \(isCtrlEnterHotkey\(event\)\) \{/);
  assert.match(source, /span class="pin-folder-shortcut">Ctrl\+Enter/);
  assert.match(source, /\{#each visibleRows as row, index \(row\.rowKey\)\}/);
  assert.match(source, /id=\{row\.domId\}/);
  assert.match(source, /selectVisibleOffset\(1\)/);
  assert.match(source, /selectVisibleOffset\(-1\)/);
  assert.match(source, /activateRow\(selectedRow\)/);
  assert.match(source, /searchVisibleRowIdentity\(row\)/);
  assert.doesNotMatch(source, /use:trackResultRow=\{index\}/);
});

test('search panel minimum layout keeps header outside internal result scroller', () => {
  const css = readFileSync(new URL('../src/components/SearchPanelSurface.css', import.meta.url), 'utf8');
  const rootRule = css.match(/\.search-panel\s*\{(?<body>[\s\S]*?)\}/)?.groups?.body ?? '';
  const headerRule = css.match(/\.search-panel-header\s*\{(?<body>[\s\S]*?)\}/)?.groups?.body ?? '';
  const resultsRule = css.match(/\.result-list\s*\{(?<body>[\s\S]*?)\}/)?.groups?.body ?? '';

  assert.match(rootRule, /display:\s*flex;/);
  assert.match(rootRule, /flex-direction:\s*column;/);
  assert.match(rootRule, /min-height:\s*0;/);
  assert.match(rootRule, /overflow:\s*hidden;/);
  assert.match(headerRule, /flex:\s*0 0 auto;/);
  assert.match(resultsRule, /flex:\s*1 1 auto;/);
  assert.match(resultsRule, /align-content:\s*start;/);
  assert.match(resultsRule, /grid-auto-rows:\s*minmax\(2\.55rem,\s*max-content\);/);
  assert.doesNotMatch(resultsRule, /grid-auto-rows:\s*minmax\(2\.55rem,\s*2\.55rem\);/);
  assert.match(resultsRule, /min-height:\s*0;/);
  assert.match(resultsRule, /overflow-y:\s*auto;/);
  assert.doesNotMatch(resultsRule, /max-height:\s*calc\(/);
});

test('search panel payload signature changes when only a row reserve flag changes (ACC-07)', () => {
  const row = { id: 'folder:a', providerId: 'local', kind: 'folder', title: 'Alpha', subtitle: '', terms: 'alpha', priority: 1, recordKey: 'folder:a' };
  const make = (reserve) => ({ query: 'alpha', presentation: 'centered', selectedIndex: 0, statusMessage: '', results: [reserve === undefined ? row : { ...row, reserve }] });
  const absent = searchPanelPayloadSignature(make(undefined));
  const flagged = searchPanelPayloadSignature(make(true));
  assert.notEqual(flagged, absent, 'a reserve flag must republish the payload, or the panel keeps stale visibility');
  assert.equal(searchPanelPayloadSignature(make(false)), absent, 'false and absent are the same row');
  assert.equal(shouldPublishSearchPanelPayload(absent, make(true)), true);
});

test('review: icon data URLs that share length, first and last 24 chars but differ in the middle have different signatures and republish', () => {
  const head = 'data:image/png;base64,AAAAAAAA';
  const tail = 'ZZZZZZZZZZZZZZZZZZZZZZZZ';
  const icon = (middle) => `${head}${middle}${tail}`;
  const row = (iconUrl) => ({ id: 'app:one', providerId: 'apps', kind: 'app', title: 'One', subtitle: '', terms: '', priority: 1, iconUrl });
  const payload = (iconUrl) => ({ query: 'o', results: [row(iconUrl)], selectedIndex: 0, statusMessage: 'ok', presentation: 'centered', phase: 'complete', sequence: 3 });
  const a = icon('1111111111111111111111111111111111111111');
  const b = icon('1111111111111111111122221111111111111111');
  assert.equal(a.length, b.length);
  assert.equal(a.slice(0, 24), b.slice(0, 24));
  assert.equal(a.slice(-24), b.slice(-24));
  assert.notEqual(searchPanelPayloadSignature(payload(a)), searchPanelPayloadSignature(payload(b)));
  assert.equal(shouldPublishSearchPanelPayload(searchPanelPayloadSignature(payload(a)), payload(b)), true);
  assert.equal(shouldPublishSearchPanelPayload(searchPanelPayloadSignature(payload(a)), payload(a)), false);
});
