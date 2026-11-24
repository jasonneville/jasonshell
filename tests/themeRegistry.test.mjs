import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { setUiStateClientForTests } from '../dist-tests/lib/uiState.js';
import { createFakeRust, memoryStorage, started } from './support/fakeRustUiState.mjs';
import {
  SHELL_THEME_STORAGE_KEY,
  SHELL_THEMES,
  applyShellTheme,
  defaultShellThemeId,
  installShellThemeSync,
  normalizeShellThemeId,
  shellThemeOptions
} from '../dist-tests/lib/themes.js';

const appCss = readFileSync(new URL('../src/app.css', import.meta.url), 'utf8');
const mainSource = readFileSync(new URL('../src/main.ts', import.meta.url), 'utf8');

const EXPECTED_THEME_IDS = [
  'base-dark',
  'base-light',
  'monokai',
  'atom-one-dark',
  'atom-one-light',
  'nord',
  'dracula',
  'solarized-dark',
  'solarized-light',
  'github-dark',
  'github-light',
  'gruvbox-dark',
  'gruvbox-light',
  'tokyo-night',
  'catppuccin-mocha',
  'ayu-dark',
  'night-owl',
  'palenight',
  'one-dark-pro',
  'material-ocean',
  'everforest-dark',
  'rose-pine-moon',
  'oceanic-next',
  'shades-of-purple',
  'kanagawa-wave',
  'vitesse-dark',
  'aura-dark',
  'horizon',
  'moonlight-ii',
  'synthwave-84',
  'github-dark-dimmed',
  'tomorrow-night',
  'noctis',
  'andromeda'
];

const NEW_THEME_IDS = EXPECTED_THEME_IDS.slice(24);

const REQUIRED_THEME_TOKENS = [
  '--js-color-bg',
  '--js-color-text',
  '--js-color-text-strong',
  '--js-color-text-muted',
  '--js-color-text-subtle',
  '--js-color-surface',
  '--js-color-surface-raised',
  '--js-color-surface-sunken',
  '--js-color-surface-overlay',
  '--js-color-control',
  '--js-color-control-hover',
  '--js-color-control-active',
  '--js-color-border',
  '--js-color-border-soft',
  '--js-color-accent',
  '--js-color-accent-soft',
  '--js-color-accent-border',
  '--js-color-selected',
  '--js-color-success',
  '--js-color-success-border',
  '--js-color-info',
  '--js-color-warning',
  '--js-color-warning-border',
  '--js-color-error',
  '--js-color-error-border',
  '--js-color-error-text',
  '--js-shadow-raised',
  '--js-shadow-panel',
  '--js-focus-ring',
  '--js-inset-highlight',
  '--js-scrollbar-thumb',
  '--js-scrollbar-track',
  '--js-bg-surface',
  '--js-bg-bar',
  '--js-bg-control',
  '--js-bg-active'
];

const COLOR_LIKE_TOKEN_NAMES = new Set([
  '--js-color-bg',
  '--js-color-text',
  '--js-color-text-strong',
  '--js-color-text-muted',
  '--js-color-text-subtle',
  '--js-color-surface',
  '--js-color-surface-raised',
  '--js-color-surface-sunken',
  '--js-color-surface-overlay',
  '--js-color-control',
  '--js-color-control-hover',
  '--js-color-control-active',
  '--js-color-border',
  '--js-color-border-soft',
  '--js-color-accent',
  '--js-color-accent-soft',
  '--js-color-accent-border',
  '--js-color-selected',
  '--js-color-success',
  '--js-color-success-border',
  '--js-color-info',
  '--js-color-warning',
  '--js-color-warning-border',
  '--js-color-error',
  '--js-color-error-border',
  '--js-color-error-text',
  '--js-scrollbar-thumb',
  '--js-scrollbar-track',
  '--js-bg-surface',
  '--js-bg-bar',
  '--js-bg-control',
  '--js-bg-active'
]);

function escapeRegExp(value) {
  return value.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
}

function themeSelector(themeId) {
  return `:root[data-theme='${themeId}']`;
}

function themeBlock(themeId) {
  const selector = themeSelector(themeId);
  const pattern = new RegExp(`${escapeRegExp(selector)}\\s*\\{([\\s\\S]*?)\\n\\}`, 'm');
  const match = appCss.match(pattern);
  assert.ok(match, `missing block for ${themeId}`);
  return match[1];
}

function selectorCount(themeId) {
  const pattern = new RegExp(escapeRegExp(themeSelector(themeId)), 'g');
  return [...appCss.matchAll(pattern)].length;
}

function tokenValue(themeBlockText, tokenName) {
  const pattern = new RegExp(`^\\s*${escapeRegExp(tokenName)}:\\s*([^;]+);$`, 'm');
  const match = themeBlockText.match(pattern);
  assert.ok(match, `missing token ${tokenName}`);
  return match[1].trim();
}

function isPracticalColorValue(value) {
  return /^(?:#[0-9a-fA-F]{3,8}|rgba?\([^)]*\)|var\([^)]*\)|Canvas|CanvasText|Highlight|transparent)$/.test(value);
}

test('theme registry exposes base themes and popular editor palettes', () => {
  assert.equal(defaultShellThemeId, 'base-dark');
  assert.equal(SHELL_THEMES.length, EXPECTED_THEME_IDS.length);
  assert.deepEqual(
    SHELL_THEMES.map((theme) => theme.id),
    EXPECTED_THEME_IDS
  );

  for (const id of EXPECTED_THEME_IDS) {
    assert.ok(SHELL_THEMES.some((theme) => theme.id === id), `missing ${id}`);
    assert.equal(selectorCount(id), 1, `selector count mismatch for ${id}`);
  }

  for (const id of NEW_THEME_IDS) {
    const block = themeBlock(id);
    for (const tokenName of REQUIRED_THEME_TOKENS) {
      assert.match(block, new RegExp(`^\\s*${escapeRegExp(tokenName)}:\\s*`, 'm'));
    }

    for (const tokenName of COLOR_LIKE_TOKEN_NAMES) {
      assert.ok(isPracticalColorValue(tokenValue(block, tokenName)), `${id} ${tokenName}`);
    }
  }

  assert.equal(new Set(SHELL_THEMES.map((theme) => theme.id)).size, SHELL_THEMES.length);
  assert.deepEqual(shellThemeOptions().map((theme) => theme.id), SHELL_THEMES.map((theme) => theme.id));
});

test('theme normalization and DOM application are storage-safe', () => {
  assert.equal(SHELL_THEME_STORAGE_KEY, 'jasonshell.theme');
  assert.equal(normalizeShellThemeId('dracula'), 'dracula');
  assert.equal(normalizeShellThemeId('unknown-theme'), 'base-dark');
  assert.equal(normalizeShellThemeId(null), 'base-dark');

  const documentElement = {
    dataset: {},
    style: {
      colorScheme: ''
    }
  };
  const storage = memoryStorage();
  const stored = applyShellTheme('github-light', { documentElement, storage });

  assert.equal(stored.id, 'github-light');
  assert.equal(documentElement.dataset.theme, 'github-light');
  assert.equal(documentElement.style.colorScheme, 'light');
  assert.deepEqual(storage.writes, [], 'applying paints only; persistence is a confirmed Rust save');
});

test('theme is applied before Svelte mounts to reduce shell paint mismatch', () => {
  assert.match(mainSource, /applyShellTheme\(storedShellThemeId\(\), \{ storage: null \}\)/);
  assert.ok(mainSource.indexOf('applyShellTheme(storedShellThemeId(), { storage: null })') < mainSource.indexOf('mount(App'));
});

function stubDocument() {
  const documentElement = { dataset: {}, style: { colorScheme: '', setProperty() {}, removeProperty() {} } };
  const original = Object.getOwnPropertyDescriptor(globalThis, 'document');
  Object.defineProperty(globalThis, 'document', { configurable: true, value: { documentElement } });
  return { documentElement, restore: () => (original ? Object.defineProperty(globalThis, 'document', original) : delete globalThis.document) };
}

test('theme sync follows the Rust-owned selection, exactly once per change, including this window\'s own saves', async () => {
  const { persistThemeSelection } = await import('../dist-tests/lib/themePersistence.js');
  const { subscribeShellThemes } = await import('../dist-tests/lib/themes.js');
  const rust = createFakeRust();
  const mine = rust.window();
  const other = rust.window();
  setUiStateClientForTests(mine.client);
  const page = stubDocument();
  try {
    await started(mine);
    await started(other);
    const cleanup = installShellThemeSync();
    const seen = [];
    const unsubscribe = subscribeShellThemes((state) => seen.push(state.selectedId));
    assert.deepEqual(seen, ['base-dark'], 'subscribe replays the current state once');

    await other.client.save('themes', { version: 1, revision: 'x', selectedId: 'nord', customThemes: [] }, 0);
    assert.equal(page.documentElement.dataset.theme, 'nord');
    assert.equal(page.documentElement.style.colorScheme, 'dark');
    assert.deepEqual(seen, ['base-dark', 'nord'], 'a change made in another window fires once');

    await persistThemeSelection('github-light');
    assert.equal(page.documentElement.dataset.theme, 'github-light');
    assert.deepEqual(seen, ['base-dark', 'nord', 'github-light'], 'the saving window also fires once, not for both the result and the event');

    cleanup();
    await other.client.save('themes', { version: 1, revision: 'x', selectedId: 'dracula', customThemes: [] }, 2);
    assert.equal(page.documentElement.dataset.theme, 'github-light', 'a disposed sync no longer follows');
    unsubscribe();
  } finally {
    page.restore();
    setUiStateClientForTests(null);
  }
});

test('a pushed snapshot older than the cache is dropped (stale revisions never roll the theme back)', async () => {
  const rust = createFakeRust();
  const win = rust.window();
  setUiStateClientForTests(win.client);
  const page = stubDocument();
  try {
    await started(win);
    const cleanup = installShellThemeSync();
    await rust.window().client.save('themes', { version: 1, revision: 'x', selectedId: 'nord', customThemes: [] }, 0);
    const old = { ...rust.snapshot(), revision: 0, themes: { revision: 0, value: null } };
    assert.equal(win.client.accept(old), false);
    assert.equal(page.documentElement.dataset.theme, 'nord');
    cleanup();
  } finally {
    page.restore();
    setUiStateClientForTests(null);
  }
});
