// FE-01 panel-side state rules (stale-while-revalidate). The top-bar half (do not publish/clear to []) is covered by
// tests/components/search-stale-while-revalidate.test.ts and the browser journey. These are regression guards that must stay
// GREEN after the fix: the panel never blanks on a late typing payload, and clears on an empty query.
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { applySearchPanelPayload, defaultSearchPanelViewState } from '../dist-tests/lib/searchPanelState.js';

const rows = (...ids) => ids.map((id) => ({ id, kind: 'file', title: id, subtitle: 'File', terms: id, priority: 1, recordKey: `rk:${id}` }));
const payload = (changes) => ({ query: 'no', results: rows('a', 'b'), selectedIndex: 0, statusMessage: '', presentation: 'centered', phase: 'complete', sequence: 1, ...changes });

const shown = applySearchPanelPayload(defaultSearchPanelViewState, payload({}));

test('FE-01 a typing payload for the new query that carries the previous rows keeps them visible', () => {
  const next = applySearchPanelPayload(shown, payload({ query: 'not', phase: 'typing', sequence: 2, results: shown.results, statusMessage: 'Searching...' }));
  assert.deepEqual(next.results.map((r) => r.id), ['a', 'b']);
  assert.equal(next.query, 'not');
  assert.equal(next.phase, 'typing');
});

test('FE-01 the first non-typing payload of the new sequence replaces the stale rows', () => {
  const typing = applySearchPanelPayload(shown, payload({ query: 'not', phase: 'typing', sequence: 2, results: shown.results }));
  const local = applySearchPanelPayload(typing, payload({ query: 'not', phase: 'local', sequence: 2, results: rows('x', 'y', 'z') }));
  assert.deepEqual(local.results.map((r) => r.id), ['x', 'y', 'z']);
});

test('FE-01 a typing payload of an older sequence cannot overwrite newer rows', () => {
  const next = applySearchPanelPayload(shown, payload({ query: 'n', phase: 'typing', sequence: 0, results: [] }));
  assert.equal(next, shown);
});

test('FE-01 clearing the query empties the list immediately', () => {
  const next = applySearchPanelPayload(shown, payload({ query: '', phase: 'complete', sequence: 2, results: [], statusMessage: 'Search is ready' }));
  assert.deepEqual(next.results, []);
});
