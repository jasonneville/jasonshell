// Island News wiring contracts from structured data only (generated bindings and JSON): the eight commands, their window
// grant, the raw-bytes image command, the news UI-state section in the renderer's section list and first-paint map, and
// the CSP. The Rust side is pinned by src-tauri/tests/news_wiring.rs; behaviour by the Rust unit tests and the island
// component suites. The renderer source guard (no fetch, no remote URL, no generic writer, no {@html}) is a component-suite
// test, tests/components/island-source-guard.test.ts, because the text-assertion ratchet allows no new source-text asserts here.
import assert from 'node:assert/strict';
import test from 'node:test';
import { readRepoFile } from './support/repoSource.mjs';
import { COMMAND_NAMES, COMMAND_WINDOWS } from '../dist-tests/ipc/bindings.js';
import { IPC_COMMANDS } from '../dist-tests/ipc/commands.js';
import { FIRST_PAINT_KEYS, UI_STATE_SECTIONS, mirrorToFirstPaintCache } from '../dist-tests/lib/uiState.js';
import { memoryStorage } from './support/fakeRustUiState.mjs';

const NEWS_COMMANDS = [
  ['newsAddOutlet', 'news_add_outlet'],
  ['newsRemoveOutlet', 'news_remove_outlet'],
  ['newsArticle', 'news_article'],
  ['newsCopyLink', 'news_copy_link'],
  ['newsFeed', 'news_feed'],
  ['newsImage', 'news_image'],
  ['newsOpenOriginal', 'news_open_original'],
  ['saveNewsState', 'save_news_state']
];

const commands = () => {
  const parsed = JSON.parse(readRepoFile('src-tauri/ipc/commands.json'));
  return Array.isArray(parsed) ? parsed : parsed.commands;
};

test('the news commands are generated for the island-panel window only and IPC_COMMANDS names them', () => {
  for (const [key, name] of NEWS_COMMANDS) {
    assert.equal(COMMAND_NAMES[key], name);
    assert.equal(IPC_COMMANDS[key], name, 'the renderer reaches commands through IPC_COMMANDS');
    assert.deepEqual([...COMMAND_WINDOWS[name]], ['island-panel']);
  }
});

test('no other window and no generic writer can reach the news section', () => {
  for (const [, name] of NEWS_COMMANDS) {
    assert.ok(!COMMAND_WINDOWS[name].includes('top-bar'), name);
    assert.ok(!COMMAND_WINDOWS[name].includes('settings-panel'), name);
  }
  assert.ok(!COMMAND_WINDOWS.save_ui_state.includes('island-panel'), 'the island panel never gets the generic UI-state writer');
  assert.ok(!COMMAND_WINDOWS.migrate_ui_state_if_absent.includes('island-panel'));
});

test('commands.json documents the eight commands: async, island-panel, a privacy note, news_image alone raw', () => {
  const list = commands();
  const names = list.map((command) => command.name);
  assert.deepEqual(names, [...names].sort(), 'the inventory stays sorted');
  for (const [, name] of NEWS_COMMANDS) {
    const entry = list.find((command) => command.name === name);
    assert.ok(entry, name);
    assert.ok(typeof entry.note === 'string' && entry.note.length > 40, `${name} carries a note`);
    assert.deepEqual(entry.windows, ['island-panel']);
    assert.equal(entry.thread, 'async');
    if (name === 'news_image') assert.ok(typeof entry.raw_response === 'string' && entry.raw_response.length > 0);
    else assert.equal(entry.raw_response, undefined, `${name} is typed JSON`);
  }
});

test('the news section is in the renderer section list and has its first-paint key', () => {
  assert.ok(UI_STATE_SECTIONS.includes('news'));
  assert.equal(FIRST_PAINT_KEYS.news, 'jasonshell.island.news.v1');
  assert.notEqual(FIRST_PAINT_KEYS.news, FIRST_PAINT_KEYS.weather);
});

const empty = { revision: 0, value: null };
const snapshot = (news, over = {}) => ({
  revision: 1, readOnly: false, error: null, initial: false,
  preferences: empty, themes: empty, launcherOrder: empty, controlOrder: empty, searchUsage: empty, searchPanel: empty,
  weather: empty, islandPanel: empty, panelGeometry: empty, news, ...over
});
const newsValue = {
  version: 1, learning: true, topics: {}, outlets: {}, followed: [], muted: [], hiddenOutlets: [], dismissed: [], read: [],
  reader: { size: 'm', width: 'normal' }
};
const customEntry = { id: 'u1a2b3c4d', name: 'Example Daily', feedUrl: 'https://example.com/rss' };

test('a confirmed news value is mirrored to the first-paint cache as JSON, and only then', () => {
  const storage = memoryStorage();
  mirrorToFirstPaintCache(snapshot({ revision: 2, value: newsValue }), new Set(['news']), storage);
  assert.deepEqual(JSON.parse(storage.values.get(FIRST_PAINT_KEYS.news)), newsValue);
  const unchanged = memoryStorage();
  mirrorToFirstPaintCache(snapshot({ revision: 2, value: newsValue }), new Set(['weather']), unchanged);
  assert.equal(unchanged.values.get(FIRST_PAINT_KEYS.news) ?? null, null);
  const absent = memoryStorage();
  mirrorToFirstPaintCache(snapshot(empty), new Set(['news']), absent);
  assert.equal(absent.values.get(FIRST_PAINT_KEYS.news) ?? null, null);
  const readOnly = memoryStorage();
  mirrorToFirstPaintCache(snapshot({ revision: 2, value: newsValue }, { readOnly: true }), new Set(['news']), readOnly);
  assert.equal(readOnly.values.get(FIRST_PAINT_KEYS.news) ?? null, null);
  const keys = Object.values(FIRST_PAINT_KEYS);
  assert.equal(new Set(keys).size, keys.length, 'first-paint keys stay unique');
});

test('a news value with custom outlets is mirrored to the first-paint cache unchanged', () => {
  const storage = memoryStorage();
  const value = { ...newsValue, customOutlets: [customEntry] };
  mirrorToFirstPaintCache(snapshot({ revision: 3, value }), new Set(['news']), storage);
  assert.deepEqual(JSON.parse(storage.values.get(FIRST_PAINT_KEYS.news)), value);
});

test('the Tauri CSP allows no remote origin for images or connections: news images travel as bytes over IPC', () => {
  const security = JSON.parse(readRepoFile('src-tauri/tauri.conf.json')).app.security;
  for (const key of ['csp', 'devCsp']) {
    assert.ok(typeof security[key] === 'string', key);
    for (const directive of security[key].split(';').map((part) => part.trim())) {
      if (!/^(img-src|connect-src)\b/.test(directive)) continue;
      assert.ok(!/https:/.test(directive), `${key}: ${directive} has no https: source`);
      assert.ok(!/\b(bbc|npr|guardian|guim|arstechnica|theverge|nasa|espn)\b/i.test(directive), `${key}: ${directive} names no outlet`);
    }
  }
});
