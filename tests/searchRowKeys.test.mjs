// FE-02 (docs/audits/2026-12-06-search-speed-accuracy-audit.md): the keyed each in SearchPanelSurface must key a row by
// its identity (recordKey ?? id), never by its array index, so a row keeps its DOM node when rows are inserted above it.
// The index stays in domId (aria-activedescendant / scroll target only).
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { buildVisibleSearchRows } from '../dist-tests/features/search/searchUxState.js';

const row = (id, recordKey, extra = {}) => ({ id, kind: 'file', title: id, subtitle: 'File', terms: id, priority: 50, recordKey, ...extra });
const keyOf = (rows, recordKey) => rows.find((entry) => entry.result.recordKey === recordKey)?.rowKey;

test('FE-02 a row keeps its rowKey when a row is inserted above it', () => {
  const before = buildVisibleSearchRows([row('file:a', 'rk:a'), row('file:b', 'rk:b'), row('file:c', 'rk:c')]);
  const after = buildVisibleSearchRows([row('file:new', 'rk:new', { priority: 99 }), row('file:a', 'rk:a'), row('file:b', 'rk:b'), row('file:c', 'rk:c')]);
  for (const recordKey of ['rk:a', 'rk:b', 'rk:c']) {
    assert.equal(keyOf(after, recordKey), keyOf(before, recordKey), `${recordKey} rowKey must not depend on its index`);
  }
});

test('FE-02 rows without a recordKey are keyed by id and stay stable across an insert above', () => {
  const plain = (id, priority = 50) => ({ id, kind: 'app', title: id, subtitle: 'App', terms: id, priority });
  const before = buildVisibleSearchRows([plain('app:a'), plain('app:b')]);
  const after = buildVisibleSearchRows([plain('app:new', 99), plain('app:a'), plain('app:b')]);
  const key = (rows, id) => rows.find((entry) => entry.result.id === id).rowKey;
  assert.equal(key(after, 'app:a'), key(before, 'app:a'));
  assert.equal(key(after, 'app:b'), key(before, 'app:b'));
});

test('FE-02 rowKey is unique even when two rows share a recordKey or id (Svelte throws on duplicate each keys)', () => {
  const rows = buildVisibleSearchRows([row('file:a', 'rk:dup'), row('file:a2', 'rk:dup'), row('file:a', 'rk:other')]);
  assert.equal(new Set(rows.map((entry) => entry.rowKey)).size, rows.length);
  const idOnly = buildVisibleSearchRows([
    { id: 'app:x', kind: 'app', title: 'X', subtitle: 'App', terms: 'x', priority: 5 },
    { id: 'app:x', kind: 'app', title: 'X again', subtitle: 'App', terms: 'x', priority: 4 }
  ]);
  assert.equal(new Set(idOnly.map((entry) => entry.rowKey)).size, idOnly.length);
});

test('FE-02 domId keeps the index (it is the aria-activedescendant / scroll target), rowKey does not embed it', () => {
  const rows = buildVisibleSearchRows([row('file:a', 'rk:a'), row('file:b', 'rk:b')]);
  for (const entry of rows) {
    assert.equal(entry.domId, `search-result-${entry.resultIndex}`);
    assert.notEqual(entry.rowKey, `${entry.resultIndex}:${entry.id}`, 'legacy index-prefixed key');
  }
});

test('FE-02 a real key that literally equals a suffixed duplicate key (a, a, a#2) still yields unique keys', () => {
  const rows = buildVisibleSearchRows([
    { id: 'a', kind: 'app', title: 'A1', subtitle: 'App', terms: 'a', priority: 9 },
    { id: 'a', kind: 'app', title: 'A2', subtitle: 'App', terms: 'a', priority: 8 },
    { id: 'x', recordKey: 'a#2', kind: 'app', title: 'A3', subtitle: 'App', terms: 'a', priority: 7 }
  ]);
  assert.equal(new Set(rows.map((entry) => entry.rowKey)).size, rows.length, rows.map((entry) => entry.rowKey).join(' | '));
  const reversed = buildVisibleSearchRows([
    { id: 'x', recordKey: 'a#2', kind: 'app', title: 'A3', subtitle: 'App', terms: 'a', priority: 9 },
    { id: 'a', kind: 'app', title: 'A1', subtitle: 'App', terms: 'a', priority: 8 },
    { id: 'a', kind: 'app', title: 'A2', subtitle: 'App', terms: 'a', priority: 7 }
  ]);
  assert.equal(new Set(reversed.map((entry) => entry.rowKey)).size, reversed.length, reversed.map((entry) => entry.rowKey).join(' | '));
});
