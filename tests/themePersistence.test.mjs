import assert from 'node:assert/strict';
import test from 'node:test';
import { applyShellTheme, storedShellThemeId, SHELL_THEME_STORAGE_KEY } from '../dist-tests/lib/themes.js';
import { setUiStateClientForTests } from '../dist-tests/lib/uiState.js';
import { createFakeRust, memoryStorage, started } from './support/fakeRustUiState.mjs';

const CANONICAL_KEY = 'jasonshell.themes.v1';
function envelope(selectedId = 'nord', customThemes = []) {
  return { version: 1, revision: 'fixture:1', selectedId, customThemes };
}

test('fresh renderer hydrates canonical selection before consulting a stale legacy mirror', () => {
  const storage = memoryStorage([
    [CANONICAL_KEY, JSON.stringify(envelope('nord'))],
    [SHELL_THEME_STORAGE_KEY, 'dracula']
  ]);
  assert.equal(storedShellThemeId(storage), 'nord');
});

test('legacy selection remains readable when no canonical envelope exists', () => {
  const storage = memoryStorage([[SHELL_THEME_STORAGE_KEY, 'dracula']]);
  assert.equal(storedShellThemeId(storage), 'dracula');
});

test('missing canonical selection recovers to Base Dark, not a stale legacy selection', () => {
  const storage = memoryStorage([
    [CANONICAL_KEY, JSON.stringify(envelope('custom:deleted'))],
    [SHELL_THEME_STORAGE_KEY, 'dracula']
  ]);
  assert.equal(storedShellThemeId(storage), 'base-dark');
});

test('valid saved custom selection survives fresh hydration without builtin-ID normalization', async () => {
  const { getPresetThemePalette } = await import('../dist-tests/lib/themePalette.js');
  const palette = getPresetThemePalette('nord');
  const custom = {
    id: 'custom:fixture', label: 'Saved Nord', baseBuiltinId: 'nord', mode: 'dark',
    revision: 1, startingPalette: { ...palette }, palette: { ...palette, '--js-color-accent': '#123456' }
  };
  const storage = memoryStorage([
    [CANONICAL_KEY, JSON.stringify(envelope(custom.id, [custom]))],
    [SHELL_THEME_STORAGE_KEY, 'base-dark']
  ]);
  assert.equal(storedShellThemeId(storage), custom.id);
});

for (const [name, raw] of [
  ['malformed JSON', '{broken'],
  ['wrong envelope type', '[]'],
  ['future schema', JSON.stringify({ ...envelope('nord'), version: 999 })],
  ['over 1MiB including JSON whitespace', ' '.repeat(1024 * 1024) + JSON.stringify(envelope('nord'))]
]) {
  test(`${name} recovers safely and leaves stored bytes unchanged`, () => {
    const storage = memoryStorage([[CANONICAL_KEY, raw]]);
    assert.equal(storedShellThemeId(storage), 'base-dark');
    assert.equal(storage.values.get(CANONICAL_KEY), raw);
    assert.deepEqual(storage.writes, []);
  });
}

test('unavailable storage reads recover without throwing', () => {
  assert.equal(storedShellThemeId({ getItem() { throw new Error('denied'); }, setItem() { throw new Error('denied'); } }), 'base-dark');
});

async function rustWindow(options) {
  const rust = createFakeRust(options);
  const win = rust.window();
  setUiStateClientForTests(win.client);
  await started(win);
  return { rust, win };
}

test('applying a theme never persists; only a confirmed save does', async () => {
  const { rust, win } = await rustWindow();
  const documentElement = { dataset: { theme: 'nord' }, style: { colorScheme: 'dark' } };
  applyShellTheme('base-light', { documentElement });
  assert.equal(documentElement.dataset.theme, 'base-light');
  assert.equal(rust.state.saves, 0);
  assert.deepEqual(win.storage.writes, []);
});

test('a failed selection save rejects and leaves the confirmed selection untouched', async () => {
  const { persistThemeSelection, loadSavedThemeState } = await import('../dist-tests/lib/themePersistence.js');
  const { rust, win } = await rustWindow();
  await persistThemeSelection('nord');
  rust.state.failNextSave = Object.assign(new Error('disk full'), { code: 'io' });
  await assert.rejects(persistThemeSelection('dracula'), /disk full/);
  assert.equal(loadSavedThemeState().state.selectedId, 'nord');
  assert.equal(JSON.parse(win.storage.values.get(CANONICAL_KEY)).selectedId, 'nord', 'the first-paint cache only follows confirmed state');
});

test('a newer schema is read-only: saves are refused and nothing is mirrored', async () => {
  const { saveThemeState, emptyThemeState, loadSavedThemeState } = await import('../dist-tests/lib/themePersistence.js');
  const { win } = await rustWindow({ readOnly: 'UI state was saved by a newer version; existing data is protected' });
  assert.equal(loadSavedThemeState().readOnly, true);
  await assert.rejects(saveThemeState(emptyThemeState(), 'initial'), /newer|protected/i);
  assert.deepEqual(win.storage.writes, []);
});

test('one confirmed save publishes collection and selection together, then mirrors the first-paint cache', async () => {
  const { persistCustomTheme } = await import('../dist-tests/lib/themePersistence.js');
  const { createCustomTheme } = await import('../dist-tests/lib/themePalette.js');
  const { rust, win } = await rustWindow();
  const custom = createCustomTheme('nord', 'Custom', 'custom:fixture');
  const saved = await persistCustomTheme(custom, null);
  assert.equal(rust.state.saves, 1);
  assert.equal(rust.doc.sections.themes.value.selectedId, custom.id);
  assert.equal(rust.doc.sections.themes.value.customThemes[0].id, custom.id);
  assert.equal(saved.revision, '1');
  assert.deepEqual(JSON.parse(win.storage.values.get(CANONICAL_KEY)).customThemes.map((theme) => theme.id), [custom.id]);
  assert.equal(win.storage.values.get(SHELL_THEME_STORAGE_KEY), custom.id);
});

test('a first-paint cache failure does not negate a confirmed save', async () => {
  const { persistThemeSelection, loadSavedThemeState } = await import('../dist-tests/lib/themePersistence.js');
  const rust = createFakeRust();
  const storage = memoryStorage();
  storage.setItem = () => { throw new Error('legacy quota'); };
  const win = rust.window(storage);
  setUiStateClientForTests(win.client);
  await started(win);
  await persistThemeSelection('nord');
  assert.equal(loadSavedThemeState().state.selectedId, 'nord');
  assert.equal(rust.doc.sections.themes.value.selectedId, 'nord');
});

test('offline: nothing is saved, the first-paint cache keeps serving, and the failure is reported', async () => {
  const { persistThemeSelection, loadSavedThemeState } = await import('../dist-tests/lib/themePersistence.js');
  const rust = createFakeRust();
  rust.state.failLoads = true;
  const win = rust.window(memoryStorage([[CANONICAL_KEY, JSON.stringify(envelope('dracula'))]]));
  setUiStateClientForTests(win.client);
  await started(win);
  assert.equal(win.client.snapshot, null);
  assert.equal(loadSavedThemeState().state.selectedId, 'dracula');
  await assert.rejects(persistThemeSelection('nord'), /offline|not loaded|retry/i);
  assert.equal(rust.state.saves, 0);
});

test('stale envelope and record edit/delete revisions reject without writes', async () => {
  const { saveThemeState, persistCustomTheme, persistDeleteCustomTheme } = await import('../dist-tests/lib/themePersistence.js');
  const { createCustomTheme } = await import('../dist-tests/lib/themePalette.js');
  const { rust } = await rustWindow();
  const custom = createCustomTheme('nord', 'Custom', 'custom:fixture');
  const saved = await persistCustomTheme(custom, null);
  const savesBefore = rust.state.saves;
  await assert.rejects(saveThemeState(envelope('dracula'), 'outdated'), /changed|another window/i);
  await assert.rejects(persistCustomTheme(custom, null), /changed|deleted/i);
  await assert.rejects(persistDeleteCustomTheme(custom.id, 0), /changed|deleted/i);
  assert.equal(rust.state.saves, savesBefore);
  assert.equal(saved.customThemes[0].revision, 1);
});

test('two windows: the loser of a save race gets a stale error and already sees the winner', async () => {
  const { persistThemeSelection, loadSavedThemeState } = await import('../dist-tests/lib/themePersistence.js');
  const rust = createFakeRust();
  const first = rust.window();
  const second = rust.window();
  await started(first);
  await started(second);
  setUiStateClientForTests(second.client);
  // `first` wins while `second` still holds revision 0.
  await first.client.save('themes', envelope('nord'), 0);
  assert.equal(second.client.section('themes').revision, 1, 'the pushed snapshot already updated the loser');
  await persistThemeSelection('dracula');
  assert.equal(loadSavedThemeState().state.selectedId, 'dracula');
  assert.equal(rust.doc.sections.themes.revision, 2);
  await assert.rejects(first.client.save('themes', envelope('monokai'), 1), (error) => error.code === 'stale');
  assert.equal(rust.doc.sections.themes.value.selectedId, 'dracula');
});

test('editing retains baseline, increments record revision; active deletion selects Base Dark atomically', async () => {
  const { persistCustomTheme, persistDeleteCustomTheme } = await import('../dist-tests/lib/themePersistence.js');
  const { createCustomTheme } = await import('../dist-tests/lib/themePalette.js');
  const { rust } = await rustWindow();
  const first = (await persistCustomTheme(createCustomTheme('nord', 'Custom', 'custom:fixture'), null)).customThemes[0];
  const originalBaseline = structuredClone(first.startingPalette);
  const edited = { ...first, label: 'Edited', palette: { ...first.palette, '--js-color-accent': '#123456' } };
  const second = await persistCustomTheme(edited, first.revision);
  assert.equal(second.customThemes[0].revision, 2);
  assert.deepEqual(second.customThemes[0].startingPalette, originalBaseline);
  const savesBefore = rust.state.saves;
  const deleted = await persistDeleteCustomTheme(first.id, 2);
  assert.equal(deleted.selectedId, 'base-dark');
  assert.deepEqual(deleted.customThemes, []);
  assert.equal(rust.state.saves, savesBefore + 1, 'one write carries the deletion and the new selection');
  assert.equal(rust.doc.sections.themes.value.selectedId, 'base-dark');
});

test('inactive deletion preserves selection and unrelated custom records', async () => {
  const { persistCustomTheme, persistDeleteCustomTheme } = await import('../dist-tests/lib/themePersistence.js');
  const { createCustomTheme } = await import('../dist-tests/lib/themePalette.js');
  await rustWindow();
  await persistCustomTheme(createCustomTheme('nord', 'First', 'custom:first'), null);
  const second = await persistCustomTheme(createCustomTheme('dracula', 'Second', 'custom:second'), null);
  const result = await persistDeleteCustomTheme('custom:first', 1);
  assert.equal(result.selectedId, 'custom:second');
  assert.deepEqual(result.customThemes, second.customThemes.filter(theme => theme.id === 'custom:second'));
});

test('saved envelope rejects duplicates, oversized collection, invalid revision and malformed custom records', async () => {
  const { validateSavedThemeState } = await import('../dist-tests/lib/themePersistence.js');
  const { createCustomTheme } = await import('../dist-tests/lib/themePalette.js');
  const custom = createCustomTheme('nord', 'Custom', 'custom:fixture');
  assert.throws(() => validateSavedThemeState(envelope(custom.id, [custom, custom])), /Duplicate/i);
  assert.throws(() => validateSavedThemeState(envelope('nord', Array.from({ length: 101 }, (_, i) => ({ ...custom, id: `custom:${i}` })))), /100/);
  assert.throws(() => validateSavedThemeState({ ...envelope(), revision: '' }), /revision/i);
  assert.throws(() => validateSavedThemeState(envelope('nord', [{ ...custom, palette: {} }])));
});

// ---- themes envelope size cap: component slots make each custom theme ~3 KB larger (cap raised 512 KiB -> 1 MiB) ----
function paddedEnvelope(totalBytes) {
  const raw = JSON.stringify(envelope('custom:big', []));
  return raw + ' '.repeat(totalBytes - new TextEncoder().encode(raw).byteLength); // JSON allows trailing whitespace
}
async function bigEnvelopeStorage(totalBytes) {
  const { createCustomTheme } = await import('../dist-tests/lib/themePalette.js');
  const theme = createCustomTheme('nord', 'Big', 'custom:big');
  const raw = JSON.stringify(envelope(theme.id, [theme]));
  return memoryStorage([[CANONICAL_KEY, raw + ' '.repeat(totalBytes - new TextEncoder().encode(raw).byteLength)]]);
}

test('the themes envelope cap is 1 MiB and the 100-theme count cap is unchanged', async () => {
  const persistence = await import('../dist-tests/lib/themePersistence.js');
  assert.equal(persistence.MAX_THEME_STORAGE_BYTES, 1024 * 1024);
  assert.equal(persistence.MAX_CUSTOM_THEMES, 100);
  assert.ok(paddedEnvelope(1024).length === 1024);
});

test('an envelope above 512 KiB and at or below 1 MiB still loads', async () => {
  const { loadSavedThemeState } = await import('../dist-tests/lib/themePersistence.js');
  for (const bytes of [512 * 1024 + 1, 700 * 1024, 1024 * 1024]) {
    const loaded = loadSavedThemeState(await bigEnvelopeStorage(bytes));
    assert.equal(loaded.error, null, `${bytes} bytes`);
    assert.equal(loaded.readOnly, false, `${bytes} bytes`);
    assert.equal(loaded.state.customThemes.length, 1, `${bytes} bytes`);
  }
});

test('an envelope above 1 MiB is rejected read-only and leaves the stored bytes unchanged', async () => {
  const { loadSavedThemeState } = await import('../dist-tests/lib/themePersistence.js');
  const storage = await bigEnvelopeStorage(1024 * 1024 + 1);
  const before = storage.getItem(CANONICAL_KEY);
  const loaded = loadSavedThemeState(storage);
  assert.match(loaded.error ?? '', /exceed/i);
  assert.equal(loaded.readOnly, true);
  assert.equal(storage.getItem(CANONICAL_KEY), before);
});
