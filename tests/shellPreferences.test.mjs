import postcss from 'postcss';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { setUiStateClientForTests } from '../dist-tests/lib/uiState.js';
import { createFakeRust, memoryStorage, started } from './support/fakeRustUiState.mjs';
import {
  SHELL_FONT_OPTIONS,
  STACK_EDITOR_FONT_OPTIONS,
  SHELL_PREFERENCES_STORAGE_KEY,
  addShellPreferencesChangeListener,
  applyShellPreferences,
  defaultShellPreferences,
  injectCustomFontStylesheets,
  installGoogleFontPreference,
  formatShellDate,
  formatShellTime,
  installShellPreferencesSync,
  normalizeShellPreferences,
  overlayPendingShellPreferences,
  patchShellPreferences,
  parseGoogleFontLink,
  setShellPreferences,
  shellFontById,
  shellFontOptions,
  stackEditorFontById
} from '../dist-tests/lib/shellPreferences.js';

const appCss = readFileSync(new URL('../src/app.css', import.meta.url), 'utf8');
const googleSansCodeCss = readFileSync(new URL('../src/assets/fonts/google-sans-code/google-fonts.css', import.meta.url), 'utf8');
const mainSource = readFileSync(new URL('../src/main.ts', import.meta.url), 'utf8');

test('the default shell font prefers the platform variable font and every bundled option is a real local file', () => {
  assert.equal(defaultShellPreferences.fontId, 'shell-default');
  // Windows 10 has no Segoe UI Variable, so the bundled variable font must come next.
  assert.match(shellFontById('shell-default').stack, /^'Segoe UI Variable Text', 'Google Sans', /);
  const tokens = postcss.parse(readFileSync(new URL('../src/ui/tokens.css', import.meta.url), 'utf8'));
  let cssDefault;
  tokens.walkDecls('--js-font-sans', (decl) => { cssDefault = decl.value; });
  assert.equal(cssDefault, shellFontById('shell-default').stack);
  const faces = [];
  postcss.parse(appCss).walkAtRules('font-face', (rule) => {
    const face = {};
    rule.walkDecls((decl) => { face[decl.prop] = decl.value; });
    const file = face.src.match(/url\('([^']+)'\)/)[1];
    const url = file.startsWith('@') ? new URL(`../node_modules/${file}`, import.meta.url) : new URL(file, new URL('../src/app.css', import.meta.url));
    assert.equal(readFileSync(url).subarray(0, 4).toString('latin1'), 'wOF2', file);
    faces.push({ family: face['font-family'].replaceAll("'", ''), weight: face['font-weight'], file });
  });
  // A weight range means a real axis; two faces sharing one file would fake weights.
  for (const family of ['Open Sans', 'Google Sans', 'Google Sans Code']) {
    const own = faces.filter((face) => face.family === family);
    assert.ok(own.length && own.every(({ weight }) => /^\d+ \d+$/.test(weight)), family);
    assert.equal(new Set(own.map(({ file }) => file)).size, own.length, family);
  }
  assert.equal(shellFontById('open-sans').label, 'Open Sans');
  assert.equal(shellFontById('google-sans').label, 'Google Sans');
  assert.equal(shellFontById('google-sans-code').label, 'Google Sans Code');
  assert.ok(SHELL_FONT_OPTIONS.length >= 7);
  assert.match(googleSansCodeCss, /font-family: 'Google Sans Code'/);
  assert.match(shellFontById('google-sans').stack, /Google Sans/);
  assert.match(shellFontById('google-sans').stack, /Open Sans/);
  assert.match(shellFontById('google-sans-code').stack, /Google Sans Code/);
  assert.ok(mainSource.indexOf('applyShellPreferences(storedShellPreferences())') < mainSource.indexOf('mount(App'));
});

test('normalizes shell preferences and applies dataset plus CSS font variables', () => {
  const documentElement = {
    dataset: {},
    styleValues: new Map(),
    style: {
      setProperty(name, value) {
        documentElement.styleValues.set(name, value);
      }
    }
  };
  const storage = memoryStorage();
  const preferences = applyShellPreferences(
    {
      fontId: 'aptos',
      dateFormat: 'yyyy-MM-dd',
      compactDensity: true,
      strongFocusRing: true,
      reducedTransparency: true,
      showSearchShortcutHint: false
    },
    { documentElement }
  );

  assert.equal(preferences.fontId, 'aptos');
  assert.deepEqual(preferences.customFonts, []);
  assert.equal(preferences.dateFormat, 'yyyy-MM-dd');
  assert.equal(preferences.showSeconds, true);
  assert.equal(documentElement.dataset.shellDensity, 'compact');
  assert.equal(documentElement.dataset.shellFocus, 'strong');
  assert.equal(documentElement.dataset.shellTransparency, 'reduced');
  assert.match(documentElement.styleValues.get('--js-font-sans'), /Aptos/);
  assert.deepEqual(storage.writes, [], 'applying paints only; Rust owns persistence');

  assert.deepEqual(normalizeShellPreferences({ fontId: 'missing', dateFormat: '' }), defaultShellPreferences);
});

test('Stack editor font is independent, defaults safely, and persists as a stable option id', () => {
  assert.equal(defaultShellPreferences.stackEditorFontId, 'google-sans-code');
  assert.deepEqual(
    STACK_EDITOR_FONT_OPTIONS.map(({ id }) => id),
    ['google-sans-code', 'cascadia-code', 'cascadia-mono', 'consolas', 'monospace']
  );
  assert.equal(normalizeShellPreferences({ fontId: 'aptos' }).stackEditorFontId, 'google-sans-code');
  assert.equal(normalizeShellPreferences({ stackEditorFontId: 'invalid' }).stackEditorFontId, 'google-sans-code');
  assert.equal(stackEditorFontById('cascadia-code').stack, "'Cascadia Code', 'Cascadia Mono', Consolas, monospace");

  const preferences = applyShellPreferences(
    { fontId: 'aptos', stackEditorFontId: 'consolas' },
    { documentElement: { dataset: {}, style: { setProperty() {} } } }
  );
  assert.equal(preferences.fontId, 'aptos');
  assert.equal(preferences.stackEditorFontId, 'consolas');
});

test('parses and installs strict https fonts.google.com links as custom CSS2 font preferences', async () => {
  const parsedSpecimen = parseGoogleFontLink('https://fonts.google.com/specimen/Open+Sans?query=open');
  assert.equal(parsedSpecimen.label, 'Open Sans');
  assert.equal(parsedSpecimen.cssUrl, 'https://fonts.googleapis.com/css2?family=Open%2BSans&display=swap');
  assert.match(parsedSpecimen.id, /^google-font:/);
  assert.match(parsedSpecimen.stack, /'Open Sans'/);

  const parsedFamily = parseGoogleFontLink('https://fonts.google.com/?family=Roboto:wght@400;700&display=swap');
  assert.equal(parsedFamily.label, 'Roboto');
  assert.equal(parsedFamily.cssUrl, 'https://fonts.googleapis.com/css2?family=Roboto%3Awght%40400%3B700&display=swap');

  assert.equal(parseGoogleFontLink('http://fonts.google.com/specimen/Roboto'), null);
  assert.equal(parseGoogleFontLink('https://fonts.googleapis.com/css2?family=Roboto'), null);
  assert.equal(parseGoogleFontLink('https://example.com/specimen/Roboto'), null);
  assert.equal(parseGoogleFontLink('https://user@fonts.google.com/specimen/Roboto'), null);
  assert.equal(parseGoogleFontLink('https://user:pass@fonts.google.com/specimen/Roboto'), null);
  assert.equal(parseGoogleFontLink('https://fonts.google.com/?query=Roboto'), null);

  const rust = createFakeRust();
  const win = rust.window();
  setUiStateClientForTests(win.client);
  await started(win);
  try {
    const preferences = await installGoogleFontPreference('https://fonts.google.com/specimen/Roboto', defaultShellPreferences);
    assert.equal(preferences.customFonts.length, 1);
    assert.equal(preferences.fontId, preferences.customFonts[0].id);
    assert.equal(shellFontById(preferences.fontId, preferences.customFonts).label, 'Roboto');
    assert.ok(shellFontOptions(preferences.customFonts).some((font) => font.label === 'Roboto'));
    assert.equal(rust.doc.sections.preferences.value.customFonts[0].label, 'Roboto');
  } finally {
    setUiStateClientForTests(null);
  }
});

test('injects one safe stylesheet link per custom Google Fonts CSS URL', () => {
  const appended = [];
  const removed = [];
  const existing = {
    attributes: { 'data-jasonshell-custom-google-font': 'https://fonts.googleapis.com/css2?family=Old&display=swap' },
    getAttribute(name) {
      return this.attributes[name] ?? null;
    },
    remove() {
      removed.push(this);
    }
  };
  const documentLike = {
    querySelectorAll(selector) {
      assert.equal(selector, 'link[data-jasonshell-custom-google-font]');
      return [existing];
    },
    createElement(tagName) {
      assert.equal(tagName, 'link');
      return {
        attributes: {},
        rel: '',
        href: '',
        setAttribute(name, value) {
          this.attributes[name] = value;
        }
      };
    },
    head: {
      appendChild(node) {
        appended.push(node);
      }
    }
  };

  injectCustomFontStylesheets([
    parseGoogleFontLink('https://fonts.google.com/specimen/Roboto'),
    { label: 'Bad', cssUrl: 'https://evil.example/font.css', id: 'google-font:bad', stack: 'Bad' }
  ], documentLike);

  assert.equal(removed.length, 1);
  assert.equal(appended.length, 1);
  assert.equal(appended[0].rel, 'stylesheet');
  assert.equal(appended[0].href, 'https://fonts.googleapis.com/css2?family=Roboto&display=swap');
  assert.equal(appended[0].attributes['data-jasonshell-custom-google-font'], appended[0].href);
});

test('formats custom date strings and clock options for the top bar', () => {
  const date = new Date('2026-04-28T18:05:09');
  assert.equal(formatShellDate(date, 'yyyy-MM-dd'), '2026-04-28');
  assert.match(formatShellDate(date, 'EEE, MMM d'), /, .* 28/);
  assert.doesNotMatch(formatShellTime(date, { ...defaultShellPreferences, showSeconds: false }), /:09/);
});

test('preferences follow the Rust-owned value once per change, in every window, until cleanup', async () => {
  const originalDocument = Object.getOwnPropertyDescriptor(globalThis, 'document');
  const documentElement = { dataset: {}, style: { setProperty() {} } };
  Object.defineProperty(globalThis, 'document', { configurable: true, value: { documentElement, head: null } });
  const rust = createFakeRust();
  rust.doc.sections.preferences = { revision: 1, value: { fontId: 'open-sans' } };
  rust.doc.revision = 1;
  const mine = rust.window(memoryStorage([[SHELL_PREFERENCES_STORAGE_KEY, JSON.stringify({ fontId: 'inter' })]]));
  const other = rust.window();
  setUiStateClientForTests(mine.client);
  try {
    const seen = [];
    const cleanup = installShellPreferencesSync((preferences) => seen.push(preferences));
    assert.equal(seen[0].fontId, 'inter', 'first paint comes from the cache before Rust answers');
    await started(mine);
    await started(other);
    assert.equal(seen.at(-1).fontId, 'open-sans', 'the confirmed Rust value replaces the cache');
    const afterLoad = seen.length;

    const localChanges = [];
    const removeLocal = addShellPreferencesChangeListener((preferences) => localChanges.push(preferences));
    await other.client.save('preferences', { fontId: 'cascadia', stackEditorFontId: 'cascadia-mono', compactDensity: true }, 1);
    assert.equal(seen.length, afterLoad + 1);
    assert.equal(seen.at(-1).fontId, 'cascadia');
    assert.equal(seen.at(-1).compactDensity, true);
    assert.equal(documentElement.dataset.shellDensity, 'compact');
    assert.equal(localChanges.length, 1);
    assert.equal(localChanges[0].stackEditorFontId, 'cascadia-mono');

    await setShellPreferences({ fontId: 'open-sans', stackEditorFontId: 'cascadia-code' });
    assert.equal(rust.doc.sections.preferences.value.stackEditorFontId, 'cascadia-code');
    assert.equal(localChanges.length, 2, 'the saving window hears its own change once');
    assert.equal(seen.length, afterLoad + 2);
    removeLocal();

    cleanup();
    await other.client.save('preferences', { fontId: 'inter' }, 3);
    assert.equal(seen.length, afterLoad + 2, 'a disposed sync no longer follows');
    assert.equal(localChanges.length, 2);
  } finally {
    setUiStateClientForTests(null);
    if (originalDocument) Object.defineProperty(globalThis, 'document', originalDocument); else delete globalThis.document;
  }
});

async function twoWindows() {
  const rust = createFakeRust();
  const mine = rust.window();
  const other = rust.window();
  setUiStateClientForTests(mine.client);
  await started(mine);
  await started(other);
  return { rust, mine, other };
}

test('a lost compare-and-swap re-applies only the patch to the reloaded value (a stale whole object is never replayed)', async () => {
  const { rust, mine, other } = await twoWindows();
  try {
    await other.client.save('preferences', { fontId: 'inter', dateFormat: 'yyyy' }, 0);
    // This window still believes revision 0 (it has not heard the change yet).
    const real = mine.client.section.bind(mine.client);
    let first = true;
    mine.client.section = (name) => (name === 'preferences' && first ? (first = false, { revision: 0, value: null }) : real(name));
    const saved = await patchShellPreferences({ compactDensity: true });
    assert.equal(saved.compactDensity, true);
    assert.equal(saved.fontId, 'inter', "the other window's change survives");
    assert.equal(saved.dateFormat, 'yyyy');
    assert.equal(rust.doc.sections.preferences.value.fontId, 'inter');
    assert.equal(rust.doc.sections.preferences.value.compactDensity, true);
  } finally { setUiStateClientForTests(null); }
});

test('overlapping patches to different fields coalesce into one lane and none is lost', async () => {
  const { rust } = await twoWindows();
  try {
    const before = rust.state.saves;
    const [one, two, three] = await Promise.all([
      patchShellPreferences({ strongFocusRing: true }),
      patchShellPreferences({ compactDensity: true }),
      patchShellPreferences({ reducedTransparency: true })
    ]);
    const stored = rust.doc.sections.preferences.value;
    assert.deepEqual([stored.strongFocusRing, stored.compactDensity, stored.reducedTransparency], [true, true, true]);
    assert.ok(rust.state.saves - before <= 2, 'the first patch goes alone, the rest are coalesced');
    assert.deepEqual([one.strongFocusRing, two.compactDensity, three.reducedTransparency], [true, true, true]);
  } finally { setUiStateClientForTests(null); }
});

test('rapid edits of one field end with the last value and never an older one', async () => {
  const { rust } = await twoWindows();
  try {
    const results = await Promise.all(['a', 'ab', 'abc', 'abcd', 'abcde'].map((dateFormat) => patchShellPreferences({ dateFormat })));
    assert.equal(rust.doc.sections.preferences.value.dateFormat, 'abcde');
    assert.equal(results.at(-1).dateFormat, 'abcde');
    assert.ok(rust.state.saves <= 2);
  } finally { setUiStateClientForTests(null); }
});

test('typing while a snapshot arrives: unconfirmed edits are overlaid on the accepted value', async () => {
  const { other } = await twoWindows();
  try {
    const pending = patchShellPreferences({ dateFormat: 'yyyy/MM' });
    // Another window's save arrives while ours is still in flight.
    await other.client.save('preferences', { fontId: 'inter', dateFormat: 'EEE' }, 0);
    const shown = overlayPendingShellPreferences(normalizeShellPreferences({ fontId: 'inter', dateFormat: 'EEE' }));
    assert.equal(shown.dateFormat, 'yyyy/MM', 'the typed value is not reverted by the arriving snapshot');
    assert.equal(shown.fontId, 'inter');
    await pending;
    assert.equal(overlayPendingShellPreferences(normalizeShellPreferences({ fontId: 'inter', dateFormat: 'yyyy/MM' })).dateFormat, 'yyyy/MM');
    assert.equal(overlayPendingShellPreferences(normalizeShellPreferences({ dateFormat: 'EEE' })).dateFormat, 'EEE', 'nothing pending any more: the snapshot wins');
  } finally { setUiStateClientForTests(null); }
});

test('a failed patch rejects every waiter of its batch and the lane keeps working', async () => {
  const { rust } = await twoWindows();
  try {
    rust.state.failNextSave = Object.assign(new Error('disk full'), { code: 'io' });
    await assert.rejects(patchShellPreferences({ compactDensity: true }), /disk full/);
    const saved = await patchShellPreferences({ strongFocusRing: true });
    assert.equal(saved.strongFocusRing, true);
  } finally { setUiStateClientForTests(null); }
});
