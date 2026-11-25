// Tier 3 item 3 hardening: clipboard rows are previews of copied text. The panel's view state drops them on demand and a
// payload that empties the list (history purged) replaces them even though it carries the same sequence.
import assert from 'node:assert/strict';
import test from 'node:test';
import { applySearchPanelPayload, defaultSearchPanelViewState, withoutClipboardRows } from '../dist-tests/lib/searchPanelState.js';

const clip = { id: 'clipboard:c-1', kind: 'clipboard', providerId: 'clipboard', title: 'hunter2 preview', subtitle: 'Clipboard', terms: '', priority: 0 };
const file = { id: 'everything:a', kind: 'file', providerId: 'everything', title: 'report.docx', subtitle: '', terms: '', priority: 0 };
const state = (results, extra = {}) => ({ ...defaultSearchPanelViewState, query: 'clip x', sequence: 9, phase: 'complete', selectedIndex: 0, results, ...extra });

test('a view state without clipboard rows is returned unchanged (same object)', () => {
  const current = state([file]);
  assert.equal(withoutClipboardRows(current), current);
  const empty = state([]);
  assert.equal(withoutClipboardRows(empty), empty);
});

test('any clipboard row empties the list and the selection, keeping the query and sequence', () => {
  const next = withoutClipboardRows(state([file, clip]));
  assert.deepEqual(next.results, []);
  assert.equal(next.selectedIndex, -1);
  assert.equal(next.query, 'clip x');
  assert.equal(next.sequence, 9);
});

test('a row counts as clipboard by kind or by provider', () => {
  assert.deepEqual(withoutClipboardRows(state([{ ...file, kind: 'clipboard' }])).results, []);
  assert.deepEqual(withoutClipboardRows(state([{ ...file, providerId: 'clipboard' }])).results, []);
});

test('the input state is not mutated', () => {
  const current = state([clip]);
  const snapshot = structuredClone(current);
  withoutClipboardRows(current);
  assert.deepEqual(current, snapshot);
});

test('the purge payload (same query and sequence, complete, no rows) replaces a shown clipboard list', () => {
  const shown = state([clip], { phase: 'local' });
  const purged = applySearchPanelPayload(shown, { query: 'clip x', sequence: 9, phase: 'complete', presentation: 'centered', selectedIndex: -1, statusMessage: 'Clipboard history was cleared', results: [] });
  assert.deepEqual(purged.results, []);
  assert.equal(purged.selectedIndex, -1);
  assert.equal(purged.phase, 'complete');
});

test('a late interim payload for the purged search cannot bring the rows back', () => {
  const purged = state([], { phase: 'complete', selectedIndex: -1 });
  const late = applySearchPanelPayload(purged, { query: 'clip x', sequence: 9, phase: 'local', presentation: 'centered', selectedIndex: 0, statusMessage: '', results: [clip] });
  assert.deepEqual(late.results, [], 'a lower phase of the same search is refused');
});
