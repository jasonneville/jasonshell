// Tier 3 item 3 (R5, renderer half): search usage and the centered panel size move into Rust-owned UI state
// (`searchUsage`, `searchPanel` sections). localStorage stays a first-paint cache in the LEGACY shapes so a rollback to an
// older build still reads it. Behavioural (fake Rust store from tests/support/fakeRustUiState.mjs mirroring ui_state.rs).
import assert from 'node:assert/strict';
import test from 'node:test';
import { FIRST_PAINT_KEYS, UI_STATE_SECTIONS } from '../dist-tests/lib/uiState.js';
import { collectLocalMigration } from '../dist-tests/lib/uiStateMigration.js';
import { DEFAULT_CENTERED_SEARCH_PANEL_SIZE, readCenteredSearchPanelSize } from '../dist-tests/lib/searchPanel.js';
import { createFakeRust, memoryStorage, started } from './support/fakeRustUiState.mjs';

const LEGACY_USAGE_KEY = 'jasonshell.search.usage';
const LEGACY_PANEL_KEY = 'jasonshell.search.centeredPanelSize';

test('the first-paint keys are the legacy localStorage keys and both sections are known to the client', () => {
  assert.equal(FIRST_PAINT_KEYS.searchUsage, LEGACY_USAGE_KEY);
  assert.equal(FIRST_PAINT_KEYS.searchPanel, LEGACY_PANEL_KEY);
  assert.ok(UI_STATE_SECTIONS.includes('searchUsage'));
  assert.ok(UI_STATE_SECTIONS.includes('searchPanel'));
});

// ---- migration --------------------------------------------------------------------------------

test('migration wraps the legacy usage map and panel size in their versioned shapes', () => {
  const storage = memoryStorage([
    [LEGACY_USAGE_KEY, JSON.stringify({ 'app:code': 3, 'folder:work': 1 })],
    [LEGACY_PANEL_KEY, JSON.stringify({ width: 800, height: 600 })]
  ]);
  const request = collectLocalMigration(storage);
  assert.deepEqual(request.searchUsage, { version: 1, counts: { 'app:code': 3, 'folder:work': 1 } });
  assert.deepEqual(request.searchPanel, { version: 1, width: 800, height: 600 });
});

test('migration salvages valid usage entries and drops the rest instead of losing the whole map', () => {
  const huge = 'k'.repeat(257);
  const storage = memoryStorage([[LEGACY_USAGE_KEY, JSON.stringify({
    good: 2, zero: 0, negative: -4, fractional: 1.5, text: 'x', nested: { a: 1 }, nothing: null, [huge]: 1, '': 1, overflow: 5_000_000
  })]]);
  const { searchUsage } = collectLocalMigration(storage);
  assert.deepEqual(searchUsage, { version: 1, counts: { good: 2, overflow: 1_000_000 } });
});

test('migration never emits {n,d} object entries: they are kept as plain counts or dropped, so the request stays valid', () => {
  const storage = memoryStorage([[LEGACY_USAGE_KEY, JSON.stringify({
    legacy: 4, decayed: { n: 5, d: 20_000 }, alsoDecayed: { n: 2, d: 1 }
  })]]);
  const request = collectLocalMigration(storage);
  const counts = request?.searchUsage?.counts ?? {};
  assert.equal(counts.legacy, 4, 'plain numeric entries survive');
  for (const [key, value] of Object.entries(counts)) {
    assert.ok(Number.isInteger(value) && value >= 1 && value <= 1_000_000, `${key} must be a valid plain count, got ${JSON.stringify(value)}`);
  }
  const onlyDecayed = collectLocalMigration(memoryStorage([[LEGACY_USAGE_KEY, JSON.stringify({ decayed: { n: 5, d: 20_000 } })]]));
  const kept = onlyDecayed?.searchUsage?.counts ?? {};
  for (const value of Object.values(kept)) assert.ok(Number.isInteger(value) && value >= 1);
});

test('migration keeps at most 1000 usage keys, preferring the most used', () => {
  const counts = {};
  for (let index = 0; index < 1500; index += 1) counts[`k${String(index).padStart(4, '0')}`] = index < 1000 ? 1 : 2;
  const { searchUsage } = collectLocalMigration(memoryStorage([[LEGACY_USAGE_KEY, JSON.stringify(counts)]]));
  const kept = Object.keys(searchUsage.counts);
  assert.equal(kept.length, 1000);
  assert.equal(kept.filter((key) => searchUsage.counts[key] === 2).length, 500, 'all the heavier entries survive the cap');
});

test('migration clamps an out-of-range legacy panel size and ignores unusable ones', () => {
  const clamp = (raw) => collectLocalMigration(memoryStorage([[LEGACY_PANEL_KEY, raw]]))?.searchPanel ?? null;
  assert.deepEqual(clamp(JSON.stringify({ width: 5000, height: 10 })), { version: 1, width: 1200, height: 320 });
  assert.deepEqual(clamp(JSON.stringify({ width: 100.4, height: 899.6 })), { version: 1, width: 420, height: 900 });
  for (const bad of ['not json', JSON.stringify({ width: 'x', height: 500 }), JSON.stringify([800, 600]), JSON.stringify({ width: 800 }), 'null']) {
    assert.equal(clamp(bad), null, bad);
  }
});

test('nothing usable in localStorage collects no search sections', () => {
  const request = collectLocalMigration(memoryStorage([[LEGACY_USAGE_KEY, '{broken'], [LEGACY_PANEL_KEY, '[]']]));
  assert.equal(request?.searchUsage ?? null, null);
  assert.equal(request?.searchPanel ?? null, null);
});

test('end to end: the first writer seeds Rust, a rival changes nothing and the originals are never deleted', async () => {
  const entries = [
    [LEGACY_USAGE_KEY, JSON.stringify({ 'app:code': 4 })],
    [LEGACY_PANEL_KEY, JSON.stringify({ width: 900, height: 700 })]
  ];
  const rust = createFakeRust();
  const writer = rust.window(memoryStorage(entries));
  await started(writer, () => collectLocalMigration(writer.storage));
  assert.deepEqual(rust.doc.sections.searchUsage.value, { version: 1, counts: { 'app:code': 4 } });
  assert.deepEqual(rust.doc.sections.searchPanel.value, { version: 1, width: 900, height: 700 });
  for (const [key, value] of entries) assert.equal(writer.storage.values.get(key), value, `${key} survives byte for byte`);

  const rival = rust.window(memoryStorage([[LEGACY_PANEL_KEY, JSON.stringify({ width: 500, height: 400 })]]));
  await started(rival, () => collectLocalMigration(rival.storage));
  assert.deepEqual(rust.doc.sections.searchPanel.value, { version: 1, width: 900, height: 700 });
  assert.equal(rust.state.migrations, 1, 'a populated store is not even offered a migration');
});

// ---- first-paint mirror keeps the legacy shapes (rollback safety) -----------------------------

test('a confirmed save is mirrored into localStorage in the legacy shapes an older build reads', async () => {
  const rust = createFakeRust();
  const win = rust.window(memoryStorage());
  await started(win);
  await win.client.save('searchUsage', { version: 1, counts: { 'app:code': 2 } }, 0);
  await win.client.save('searchPanel', { version: 1, width: 640, height: 480 }, 0);
  assert.deepEqual(JSON.parse(win.storage.values.get(LEGACY_USAGE_KEY)), { 'app:code': 2 });
  assert.deepEqual(JSON.parse(win.storage.values.get(LEGACY_PANEL_KEY)), { width: 640, height: 480 });
});

test('a foreign legacy value is backed up before the mirror overwrites it', async () => {
  const foreign = JSON.stringify({ width: 777, height: 555 });
  const rust = createFakeRust();
  const win = rust.window(memoryStorage([[LEGACY_PANEL_KEY, foreign]]));
  await started(win);
  await win.client.save('searchPanel', { version: 1, width: 640, height: 480 }, 0);
  assert.equal(win.storage.values.get(`${LEGACY_PANEL_KEY}.pre-rust`), foreign);
});

test('an empty store mirrors nothing and never deletes a legacy value', async () => {
  const rust = createFakeRust();
  const win = rust.window(memoryStorage([[LEGACY_USAGE_KEY, JSON.stringify({ a: 1 })]]));
  await started(win);
  assert.deepEqual(win.storage.writes, []);
  assert.equal(win.storage.values.get(LEGACY_USAGE_KEY), JSON.stringify({ a: 1 }));
});

// ---- readers ----------------------------------------------------------------------------------

test('the panel size comes from Rust when confirmed, else from the first-paint cache, else the default', async () => {
  const rust = createFakeRust();
  const win = rust.window(memoryStorage([[LEGACY_PANEL_KEY, JSON.stringify({ width: 800, height: 600 })]]));
  assert.deepEqual(readCenteredSearchPanelSize(win.client), { width: 800, height: 600 }, 'offline: first-paint cache');
  await started(win);
  await rust.window().client.save('searchPanel', { version: 1, width: 1000, height: 650 }, 0);
  await win.client.load();
  assert.deepEqual(readCenteredSearchPanelSize(win.client), { width: 1000, height: 650 }, 'Rust wins once confirmed');
  const bare = rust.window(memoryStorage());
  assert.deepEqual(readCenteredSearchPanelSize(bare.client), DEFAULT_CENTERED_SEARCH_PANEL_SIZE);
});

test('a hostile first-paint panel size is clamped, never trusted', () => {
  const rust = createFakeRust();
  const win = rust.window(memoryStorage([[LEGACY_PANEL_KEY, JSON.stringify({ width: 99999, height: -5 })]]));
  assert.deepEqual(readCenteredSearchPanelSize(win.client), { width: 1200, height: 320 });
});

// The renderer no longer reads or ranks by usage (src/lib/searchUsage.ts and searchRanking.ts were removed): Rust owns the book and
// the ranking boost (src-tauri/src/search/usage*.rs tests). What stays here is the migration and the legacy-shaped first-paint mirror.
