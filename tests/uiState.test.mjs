import assert from 'node:assert/strict';
import test from 'node:test';
import {
  FIRST_PAINT_KEYS, UiStateClient, isStaleError, mirrorToFirstPaintCache, readStringList, saveStringList
} from '../dist-tests/lib/uiState.js';
import { collectLocalMigration } from '../dist-tests/lib/uiStateMigration.js';
import { createFakeRust, memoryStorage, started } from './support/fakeRustUiState.mjs';

const themes = (selectedId, custom = []) => ({ version: 1, revision: 'x', selectedId, customThemes: custom });

test('each accepted change fires every listener exactly once, in the saving window too', async () => {
  const rust = createFakeRust();
  const saver = rust.window();
  const watcher = rust.window();
  await started(saver);
  await started(watcher);
  const savers = [];
  const watchers = [];
  saver.client.subscribe((snapshot, changed) => savers.push([snapshot.revision, [...changed]]));
  watcher.client.subscribe((snapshot, changed) => watchers.push([snapshot.revision, [...changed]]));

  await saver.client.save('themes', themes('nord'), 0);
  await saver.client.save('preferences', { fontId: 'inter' }, 0);

  assert.deepEqual(savers, [[1, ['themes']], [2, ['preferences']]]);
  assert.deepEqual(watchers, savers);
});

test('a stale or duplicate revision is dropped and never rolls a window back', async () => {
  const rust = createFakeRust();
  const win = rust.window();
  await started(win);
  await rust.window().client.save('themes', themes('nord'), 0);
  const current = win.client.snapshot;
  assert.equal(current.revision, 1);
  const seen = [];
  win.client.subscribe(() => seen.push('fired'));
  assert.equal(win.client.accept(structuredClone(current)), false, 'the event racing the save result is a duplicate');
  assert.equal(win.client.accept({ ...structuredClone(current), revision: 0, themes: { revision: 0, value: null } }), false);
  assert.deepEqual(seen, []);
  assert.equal(win.client.section('themes').value.selectedId, 'nord');
});

test('a section save made against an old revision is rejected with the stale code', async () => {
  const rust = createFakeRust();
  const first = rust.window();
  const second = rust.window();
  await started(first);
  await started(second);
  await first.client.save('themes', themes('nord'), 0);
  await assert.rejects(second.client.save('themes', themes('dracula'), 0), (error) => isStaleError(error));
  assert.equal(rust.doc.sections.themes.value.selectedId, 'nord');
  assert.equal(second.client.section('themes').revision, 1, 'the loser already holds the winner via the pushed snapshot');
});

test('first paint: the cache is written only from Rust-confirmed state', async () => {
  const rust = createFakeRust();
  const win = rust.window();
  assert.deepEqual(win.storage.writes, [], 'nothing is cached before a confirmed snapshot');
  await started(win);
  assert.deepEqual(win.storage.writes, [], 'an empty store writes nothing');
  await win.client.save('themes', themes('monokai'), 0);
  await win.client.save('controlOrder', ['terminal', 'tray'], 0);
  assert.equal(JSON.parse(win.storage.values.get(FIRST_PAINT_KEYS.themes)).selectedId, 'monokai');
  assert.equal(win.storage.values.get(FIRST_PAINT_KEYS.themeId), 'monokai');
  assert.deepEqual(JSON.parse(win.storage.values.get(FIRST_PAINT_KEYS.controlOrder)), ['terminal', 'tray']);
  rust.state.failNextSave = Object.assign(new Error('boom'), { code: 'io' });
  const writes = win.storage.writes.length;
  await assert.rejects(win.client.save('themes', themes('nord'), 1), /boom/);
  assert.equal(win.storage.writes.length, writes, 'a failed save never touches the cache');
});

test('read-only snapshots are never mirrored', () => {
  const storage = memoryStorage();
  mirrorToFirstPaintCache({ readOnly: true, preferences: { revision: 1, value: { a: 1 } } }, new Set(['preferences']), storage);
  assert.deepEqual(storage.writes, []);
});

test('offline: load fails, the window keeps its first-paint values, and a later push recovers it', async () => {
  const rust = createFakeRust();
  rust.state.failLoads = true;
  const win = rust.window(memoryStorage([[FIRST_PAINT_KEYS.controlOrder, JSON.stringify(['snip', 'terminal'])]]));
  const warned = [];
  const original = console.warn;
  console.warn = (...args) => warned.push(args);
  try {
    await started(win);
  } finally { console.warn = original; }
  assert.equal(win.client.snapshot, null);
  assert.deepEqual(readStringList('controlOrder', win.client), ['snip', 'terminal']);
  assert.equal(warned.length, 1);
  await assert.rejects(saveStringList('controlOrder', ['tray'], win.client), /offline/);

  rust.state.failLoads = false;
  await rust.window().client.save('controlOrder', ['mic'], 0);
  assert.deepEqual(readStringList('controlOrder', win.client), ['mic'], 'the pushed event brings an offline window back');
});

test('migration seeds an empty store once from localStorage, validated, and never deletes the originals', async () => {
  const entries = [
    [FIRST_PAINT_KEYS.preferences, JSON.stringify({ fontId: 'inter', dateFormat: 'yyyy-MM-dd', rogue: 'dropped' })],
    [FIRST_PAINT_KEYS.themes, JSON.stringify({ version: 1, revision: 'old-uuid', selectedId: 'nord', customThemes: [] })],
    [FIRST_PAINT_KEYS.launcherOrder, JSON.stringify(['a.lnk', 'b.lnk'])],
    [FIRST_PAINT_KEYS.controlOrder, JSON.stringify(['snip', 'terminal', 'bogus'])]
  ];
  const rust = createFakeRust();
  const writer = rust.window(memoryStorage(entries));
  const reader = rust.window(memoryStorage());
  await started(reader);
  await started(writer, () => collectLocalMigration(writer.storage));

  assert.equal(rust.doc.sections.preferences.value.fontId, 'inter');
  assert.equal('rogue' in rust.doc.sections.preferences.value, false);
  assert.equal(rust.doc.sections.themes.value.selectedId, 'nord');
  assert.deepEqual(rust.doc.sections.launcherOrder.value, ['a.lnk', 'b.lnk']);
  assert.equal(rust.doc.sections.controlOrder.value[0], 'snip');
  assert.equal(rust.doc.sections.controlOrder.value.includes('bogus'), false);
  assert.equal(rust.state.migrations, 1);
  assert.equal(rust.doc.revision, 1, 'one document revision for the whole seed');
  for (const [key, value] of entries) assert.equal(writer.storage.values.get(key) !== undefined, true, `${key} survives`);
  assert.equal(reader.client.section('preferences').value.fontId, 'inter', 'other windows receive the seed as one change');

  // A second writer with different local values changes nothing: first writer wins.
  const rival = rust.window(memoryStorage([[FIRST_PAINT_KEYS.preferences, JSON.stringify({ fontId: 'aptos' })]]));
  await started(rival, () => collectLocalMigration(rival.storage));
  assert.equal(rust.doc.sections.preferences.value.fontId, 'inter');
  assert.equal(rust.state.migrations, 1, 'a populated store is not even offered a migration');
});

test('migration collects nothing when localStorage holds nothing usable', () => {
  assert.equal(collectLocalMigration(memoryStorage()), null);
  assert.equal(collectLocalMigration(memoryStorage([
    [FIRST_PAINT_KEYS.preferences, '{not json'],
    [FIRST_PAINT_KEYS.themes, '{"version":99}'],
    [FIRST_PAINT_KEYS.launcherOrder, '[1,2]']
  ])), null);
  assert.equal(collectLocalMigration(null), null);
});

test('legacy selected-theme key alone migrates as a selection', () => {
  const request = collectLocalMigration(memoryStorage([['jasonshell.theme', 'dracula']]));
  assert.equal(request.themes.selectedId, 'dracula');
  assert.deepEqual(request.themes.customThemes, []);
});

test('order lists are written only when they changed, and a lost race retries once', async () => {
  const rust = createFakeRust();
  const win = rust.window();
  const other = rust.window();
  await started(win);
  await started(other);
  await saveStringList('launcherOrder', ['a', 'b'], win.client);
  await saveStringList('launcherOrder', ['a', 'b'], win.client);
  assert.equal(rust.state.saves, 1, 'an unchanged list is not written again');

  // The other window wins; this window's cached revision is out of date for one call.
  await other.client.save('launcherOrder', ['x'], 1);
  const real = win.client.section.bind(win.client);
  let calls = 0;
  win.client.section = (name) => (name === 'launcherOrder' && calls++ === 0 ? { revision: 1, value: ['a', 'b'] } : real(name));
  await saveStringList('launcherOrder', ['b', 'a'], win.client);
  assert.deepEqual(rust.doc.sections.launcherOrder.value, ['b', 'a']);
  assert.equal(rust.doc.sections.launcherOrder.revision, 3);
});

test('a window that stops following hears nothing further', async () => {
  const rust = createFakeRust();
  const win = rust.window();
  const stop = await started(win);
  const seen = [];
  win.client.subscribe(() => seen.push(1));
  stop();
  await rust.window().client.save('themes', themes('nord'), 0);
  assert.deepEqual(seen, []);
});

test('UiStateClient reports a listener that throws without breaking the others', async () => {
  const rust = createFakeRust();
  const win = rust.window();
  await started(win);
  const original = console.error;
  console.error = () => {};
  const seen = [];
  win.client.subscribe(() => { throw new Error('bad listener'); });
  win.client.subscribe(() => seen.push('ok'));
  try { await win.client.save('themes', themes('nord'), 0); } finally { console.error = original; }
  assert.deepEqual(seen, ['ok']);
  assert.ok(win.client instanceof UiStateClient);
});

test('App.svelte installs the preference sync without a callback: changes must still paint the document', async () => {
  const { installShellPreferencesSync } = await import('../dist-tests/lib/shellPreferences.js');
  const { setUiStateClientForTests } = await import('../dist-tests/lib/uiState.js');
  const original = Object.getOwnPropertyDescriptor(globalThis, 'document');
  const documentElement = { dataset: {}, style: { setProperty() {} } };
  Object.defineProperty(globalThis, 'document', { configurable: true, value: { documentElement, head: null } });
  const rust = createFakeRust();
  const win = rust.window();
  setUiStateClientForTests(win.client);
  try {
    await started(win);
    const stop = installShellPreferencesSync();
    await rust.window().client.save('preferences', { strongFocusRing: true, compactDensity: true }, 0);
    assert.equal(documentElement.dataset.shellFocus, 'strong');
    assert.equal(documentElement.dataset.shellDensity, 'compact');
    stop();
  } finally {
    setUiStateClientForTests(null);
    if (original) Object.defineProperty(globalThis, 'document', original); else delete globalThis.document;
  }
});

test('an order saved before the migration attempt waits for it, so the local copy is not stranded', async () => {
  const rust = createFakeRust();
  const win = rust.window(memoryStorage([[FIRST_PAINT_KEYS.controlOrder, JSON.stringify(['snip', 'terminal'])]]));
  const stop = win.client.start(() => collectLocalMigration(win.storage));
  // The top bar saves its (default) order on boot without waiting for anything.
  const early = saveStringList('controlOrder', ['terminal', 'command', 'tray', 'mic', 'sound', 'snip'], win.client);
  await early;
  await win.client.whenSettled();
  assert.deepEqual(rust.state.order.slice(0, 2), ['migrate', 'save:controlOrder'], 'migration first, then the order write');
  assert.equal(rust.doc.sections.controlOrder.value[0], 'terminal', 'the explicit later save still wins (CAS on the migrated revision)');
  assert.equal(rust.doc.sections.controlOrder.revision, 2);
  stop();
});

test('an untouched default order never creates an absent section', async () => {
  const DEFAULT = ['terminal', 'command', 'tray', 'mic', 'sound', 'snip'];
  const rust = createFakeRust();
  const win = rust.window();
  await started(win, () => collectLocalMigration(win.storage));
  await saveStringList('controlOrder', DEFAULT, win.client, { skipWhenAbsentAndEqualTo: DEFAULT });
  assert.equal(rust.state.saves, 0);
  assert.equal(rust.doc.sections.controlOrder.revision, 0);
  await saveStringList('controlOrder', ['snip', ...DEFAULT.slice(0, 5)], win.client, { skipWhenAbsentAndEqualTo: DEFAULT });
  assert.equal(rust.state.saves, 1, 'a real change is saved');
});

test('the first loads fail, then Rust recovers: bounded retries, and the migration is still attempted', async () => {
  const rust = createFakeRust();
  rust.state.failFirstLoads = 2;
  const win = rust.window(memoryStorage([[FIRST_PAINT_KEYS.launcherOrder, JSON.stringify(['a.lnk'])]]), [1, 1, 1]);
  const warn = console.warn; console.warn = () => {};
  try { await started(win, () => collectLocalMigration(win.storage)); } finally { console.warn = warn; }
  assert.ok(win.client.snapshot, 'the window recovered');
  assert.deepEqual(rust.doc.sections.launcherOrder.value, ['a.lnk']);
});

test('when Rust never answers the load, the migration is still attempted once the window can reach it', async () => {
  const rust = createFakeRust();
  rust.state.failLoads = true;
  const win = rust.window(memoryStorage([[FIRST_PAINT_KEYS.launcherOrder, JSON.stringify(['a.lnk'])]]), [1]);
  const warn = console.warn; console.warn = () => {};
  try { await started(win, () => collectLocalMigration(win.storage)); } finally { console.warn = warn; }
  assert.equal(win.client.snapshot?.launcherOrder?.revision, 1, 'migrate answered even though load never did');
  assert.deepEqual(rust.doc.sections.launcherOrder.value, ['a.lnk']);
});

test('a failed migration is retried, and a populated section is never offered again', async () => {
  const rust = createFakeRust();
  rust.state.failMigrations = 1;
  const win = rust.window(memoryStorage([[FIRST_PAINT_KEYS.preferences, JSON.stringify({ fontId: 'inter' })]]), [1, 1]);
  await started(win, () => collectLocalMigration(win.storage));
  assert.equal(rust.doc.sections.preferences.value.fontId, 'inter');
  assert.equal(rust.state.migrations, 2);
});

test('one bad section does not block the good ones, and the skipped section can still migrate later', async () => {
  const rust = createFakeRust();
  const win = rust.window(memoryStorage());
  await started(win, () => ({ preferences: { fontId: 'inter' }, themes: { version: 99 }, launcherOrder: null, controlOrder: ['snip'] }));
  assert.equal(rust.doc.sections.preferences.value.fontId, 'inter');
  assert.deepEqual(rust.doc.sections.controlOrder.value, ['snip']);
  assert.equal(rust.doc.sections.themes.revision, 0);
  const { getUiStateNotice } = await import('../dist-tests/lib/uiState.js');
  assert.match(getUiStateNotice() ?? '', /themes/);
});

test('a document with a section already present is offered only its absent sections', async () => {
  const rust = createFakeRust();
  await rust.window().client.save('controlOrder', ['mic'], 0);
  const win = rust.window(memoryStorage([[FIRST_PAINT_KEYS.preferences, JSON.stringify({ fontId: 'inter' })], [FIRST_PAINT_KEYS.controlOrder, JSON.stringify(['snip'])]]));
  await started(win, () => collectLocalMigration(win.storage));
  assert.equal(rust.doc.sections.preferences.value.fontId, 'inter', 'the store was not empty, yet the absent section migrated');
  assert.deepEqual(rust.doc.sections.controlOrder.value, ['mic'], 'the present section was left alone');
});

test('legacy launcher keys over the Rust cap are dropped one by one instead of failing the section', () => {
  const request = collectLocalMigration(memoryStorage([[FIRST_PAINT_KEYS.launcherOrder, JSON.stringify(['ok.lnk', 'x'.repeat(2000)])]]));
  assert.deepEqual(request.launcherOrder, ['ok.lnk']);
});

test('themes with some invalid records migrate individually and report how many were skipped', async () => {
  const { createCustomTheme } = await import('../dist-tests/lib/themePalette.js');
  const good = createCustomTheme('nord', 'Good', 'custom:good');
  const raw = JSON.stringify({ version: 1, revision: 'old', selectedId: 'custom:good', customThemes: [good, { ...good, id: 'custom:bad', palette: {} }, 'junk'] });
  const request = collectLocalMigration(memoryStorage([[FIRST_PAINT_KEYS.themes, raw]]));
  assert.deepEqual(request.themes.customThemes.map((theme) => theme.id), ['custom:good']);
  assert.equal(request.themes.selectedId, 'custom:good');
  assert.match(request.notes.themes, /2 saved themes .* skipped/);
});

test('unreadable or newer-schema local themes are never offered and their bytes survive a later selection', async () => {
  const { persistThemeSelection, loadSavedThemeState } = await import('../dist-tests/lib/themePersistence.js');
  const { setUiStateClientForTests } = await import('../dist-tests/lib/uiState.js');
  for (const raw of ['{broken', JSON.stringify({ version: 9, selectedId: 'nord', customThemes: [] })]) {
    const rust = createFakeRust();
    const win = rust.window(memoryStorage([[FIRST_PAINT_KEYS.themes, raw]]));
    setUiStateClientForTests(win.client);
    try {
      await started(win, () => collectLocalMigration(win.storage));
      assert.equal(rust.doc.sections.themes.revision, 0, 'nothing salvageable is offered');
      const shown = loadSavedThemeState();
      assert.equal(shown.readOnly, true);
      assert.ok(shown.error);
      await assert.rejects(persistThemeSelection('nord'));
      assert.equal(win.storage.values.get(FIRST_PAINT_KEYS.themes), raw, 'the original bytes survive');
    } finally { setUiStateClientForTests(null); }
  }
});

test('the first mirror over a differing local value keeps the original once, in key.pre-rust', async () => {
  const { persistThemeSelection } = await import('../dist-tests/lib/themePersistence.js');
  const { setUiStateClientForTests } = await import('../dist-tests/lib/uiState.js');
  const original = JSON.stringify({ version: 1, revision: 'old', selectedId: 'dracula', customThemes: [], note: 'user data' });
  const rust = createFakeRust();
  const win = rust.window(memoryStorage([[FIRST_PAINT_KEYS.themes, original]]));
  setUiStateClientForTests(win.client);
  try {
    await started(win); // no migration source: the section stays absent in Rust
    await persistThemeSelection('nord');
    assert.equal(win.storage.values.get(FIRST_PAINT_KEYS.themes + '.pre-rust'), original);
    assert.equal(JSON.parse(win.storage.values.get(FIRST_PAINT_KEYS.themes)).selectedId, 'nord');
    await persistThemeSelection('monokai');
    assert.equal(win.storage.values.get(FIRST_PAINT_KEYS.themes + '.pre-rust'), original, 'the backup is never overwritten');
  } finally { setUiStateClientForTests(null); }
});

test('an edit made by an older build after a rollback is backed up before the next mirror, newest first', async () => {
  const rust = createFakeRust();
  const storage = memoryStorage();
  const key = FIRST_PAINT_KEYS.controlOrder;
  const first = rust.window(storage);
  await started(first);
  await first.client.save('controlOrder', ['terminal'], 0);
  await first.client.save('controlOrder', ['mic'], 1);
  assert.equal(storage.values.has(key + '.foreign-1'), false, 'our own mirrors are never treated as foreign');
  for (const edit of ['["a"]', '["b"]', '["c"]', '["d"]']) {
    storage.setItem(key, edit); // the older build
    await started(rust.window(storage)); // the next boot mirrors Rust's value again
    assert.equal(storage.values.get(key), '["mic"]');
    assert.equal(storage.values.get(key + '.foreign-1'), edit);
  }
  assert.equal(storage.values.get(key + '.foreign-3'), '["b"]');
  assert.equal(storage.values.has(key + '.foreign-4'), false, 'bounded');
});

test('a migration notice raised in another window is kept until dismissed', async () => {
  const { getUiStateNotice, setUiStateNotice } = await import('../dist-tests/lib/uiState.js');
  const original = Object.getOwnPropertyDescriptor(globalThis, 'window');
  const storage = memoryStorage();
  Object.defineProperty(globalThis, 'window', { configurable: true, value: { localStorage: storage } });
  try {
    setUiStateNotice(null);
    storage.setItem('jasonshell.ui-state.notice', 'one theme was skipped'); // the top bar migrated first
    assert.equal(getUiStateNotice(), 'one theme was skipped');
    setUiStateNotice(null);
    assert.equal(getUiStateNotice(), null);
  } finally {
    if (original) Object.defineProperty(globalThis, 'window', original); else delete globalThis.window;
  }
});

test('two quick theme selections are written one after the other and the last one wins', async () => {
  const { persistThemeSelection, loadSavedThemeState } = await import('../dist-tests/lib/themePersistence.js');
  const { setUiStateClientForTests } = await import('../dist-tests/lib/uiState.js');
  const rust = createFakeRust();
  const win = rust.window();
  setUiStateClientForTests(win.client);
  try {
    await started(win);
    await Promise.all([persistThemeSelection('nord'), persistThemeSelection('dracula')]);
    assert.equal(loadSavedThemeState().state.selectedId, 'dracula');
    assert.equal(rust.doc.sections.themes.revision, 2);
  } finally { setUiStateClientForTests(null); }
});

test('if the backup cannot be written the cache is not overwritten', async () => {
  const original = JSON.stringify(['legacy']);
  const storage = memoryStorage([[FIRST_PAINT_KEYS.controlOrder, original]]);
  const set = storage.setItem;
  storage.setItem = (key, value) => { if (key.endsWith('.pre-rust')) throw new Error('quota'); set(key, value); };
  const rust = createFakeRust();
  const win = rust.window(storage);
  await started(win);
  await win.client.save('controlOrder', ['terminal'], 0);
  assert.equal(storage.values.get(FIRST_PAINT_KEYS.controlOrder), original);
});

test('themes absent in Rust keep showing the first-paint themes instead of Base Dark', async () => {
  const { loadSavedThemeState } = await import('../dist-tests/lib/themePersistence.js');
  const { setUiStateClientForTests } = await import('../dist-tests/lib/uiState.js');
  const rust = createFakeRust();
  const win = rust.window(memoryStorage([[FIRST_PAINT_KEYS.themes, JSON.stringify({ version: 1, revision: 'old', selectedId: 'dracula', customThemes: [] })]]));
  setUiStateClientForTests(win.client);
  try {
    await started(win);
    const shown = loadSavedThemeState();
    assert.equal(shown.state.selectedId, 'dracula');
    assert.equal(shown.readOnly, false);
    assert.equal(shown.state.revision, 'initial');
  } finally { setUiStateClientForTests(null); }
});

test('a newer-schema Rust store is read-only but still shows the cached theme', async () => {
  const { loadSavedThemeState } = await import('../dist-tests/lib/themePersistence.js');
  const { setUiStateClientForTests } = await import('../dist-tests/lib/uiState.js');
  const rust = createFakeRust({ readOnly: 'UI state was saved by a newer version; existing data is protected' });
  const win = rust.window(memoryStorage([[FIRST_PAINT_KEYS.themes, JSON.stringify({ version: 1, revision: 'old', selectedId: 'dracula', customThemes: [] })]]));
  setUiStateClientForTests(win.client);
  try {
    await started(win);
    const shown = loadSavedThemeState();
    assert.equal(shown.readOnly, true);
    assert.equal(shown.state.selectedId, 'dracula');
  } finally { setUiStateClientForTests(null); }
});

test('saving a theme before any snapshot waits for the load and uses the fresh revision', async () => {
  const { persistThemeSelection } = await import('../dist-tests/lib/themePersistence.js');
  const { setUiStateClientForTests } = await import('../dist-tests/lib/uiState.js');
  const rust = createFakeRust();
  await rust.window().client.save('themes', themes('dracula'), 0);
  const win = rust.window();
  setUiStateClientForTests(win.client);
  try {
    assert.equal(win.client.snapshot, null);
    await persistThemeSelection('nord');
    assert.equal(rust.doc.sections.themes.value.selectedId, 'nord');
    assert.equal(rust.doc.sections.themes.revision, 2);
  } finally { setUiStateClientForTests(null); }
});

test('legacy migration salvages a themes envelope between 512 KiB and 1 MiB (cap raised with component slots)', async () => {
  const { createCustomTheme } = await import('../dist-tests/lib/themePalette.js');
  const good = createCustomTheme('nord', 'Kept', 'custom:kept');
  // One malformed record makes the envelope fail whole-validation, so migration takes the salvage path.
  const raw = JSON.stringify(themes('custom:kept', [good, { id: 'custom:bad' }]));
  const pad = (bytes) => raw + ' '.repeat(bytes - new TextEncoder().encode(raw).byteLength);
  for (const bytes of [512 * 1024 + 1, 700 * 1024, 1024 * 1024]) {
    const request = collectLocalMigration(memoryStorage([[FIRST_PAINT_KEYS.themes, pad(bytes)]]));
    assert.ok(request?.themes, `${bytes} bytes salvaged`);
    assert.deepEqual(request.themes.customThemes.map((theme) => theme.id), ['custom:kept'], `${bytes} bytes`);
    assert.equal(request.themes.selectedId, 'custom:kept');
    assert.match(request.notes?.themes ?? '', /1 saved theme/, `${bytes} bytes reports the skipped record`);
  }
  // Above 1 MiB the data is left entirely alone.
  assert.equal(collectLocalMigration(memoryStorage([[FIRST_PAINT_KEYS.themes, pad(1024 * 1024 + 1)]])), null);
});
