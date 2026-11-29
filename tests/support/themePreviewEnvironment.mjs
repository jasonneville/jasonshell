import assert from 'node:assert/strict';
import { createCustomTheme } from '../../dist-tests/lib/themePalette.js';
import { setUiStateClientForTests } from '../../dist-tests/lib/uiState.js';
import { THEME_PREVIEW_CHANNEL, installThemePreviewSync } from '../../dist-tests/lib/themePreview.js';
import { createFakeRust } from './fakeRustUiState.mjs';

let clock = Date.now() + 10_000_000;

/** Fake window/document/BroadcastChannel/timers around the production preview module (mirrors tests/themePreview.test.mjs). */
export function themePreviewEnvironment(t) {
  clock += 100_000;
  t.mock.timers.enable({ apis: ['Date', 'setTimeout', 'setInterval'], now: clock });
  const old = Object.fromEntries(['window', 'document', 'BroadcastChannel'].map(key => [key, Object.getOwnPropertyDescriptor(globalThis, key)]));
  const values = new Map([['jasonshell.theme', 'nord']]);
  const storage = { getItem: key => values.get(key) ?? null, setItem: (key, value) => { values.set(key, value); } };
  const rust = createFakeRust();
  rust.doc.sections.themes = { revision: 1, value: { version: 1, revision: 'seed', selectedId: 'nord', customThemes: [] } };
  rust.doc.revision = 1;
  const win = rust.window(storage);
  setUiStateClientForTests(win.client);
  win.client.accept(rust.snapshot());
  /** Hold every Rust save until release() so a save can be observed in flight. */
  const gate = { pending: null, release: () => {} };
  const realSave = win.client.save.bind(win.client);
  win.client.save = async (...args) => { if (gate.pending) await gate.pending; return realSave(...args); };
  const holdSaves = () => { gate.pending = new Promise(resolve => { gate.release = () => { gate.pending = null; resolve(); }; }); return () => gate.release(); };
  const properties = new Map();
  const element = { dataset: {}, style: { colorScheme: '', setProperty: (key, value) => properties.set(key, value), removeProperty: key => properties.delete(key) } };
  const document = Object.assign(new EventTarget(), { documentElement: element, visibilityState: 'visible' });
  const window = Object.assign(new EventTarget(), { localStorage: storage });
  const channels = [];
  class Channel {
    closed = false;
    onmessage = null;
    sent = [];
    constructor(name) { this.name = name; channels.push(this); }
    postMessage(value) { this.sent.push(structuredClone(value)); }
    close() { this.closed = true; }
  }
  for (const [key, value] of Object.entries({ window, document, BroadcastChannel: Channel })) Object.defineProperty(globalThis, key, { configurable: true, value });
  const cleanup = installThemePreviewSync();
  t.after(() => {
    setUiStateClientForTests(null);
    cleanup();
    for (const [key, descriptor] of Object.entries(old)) {
      if (descriptor) Object.defineProperty(globalThis, key, descriptor); else delete globalThis[key];
    }
    t.mock.timers.reset();
  });
  const channel = channels.find(item => item.name === THEME_PREVIEW_CHANNEL);
  assert.ok(channel);
  return { holdSaves, channel, properties, element, theme: createCustomTheme('dracula', 'Remote', 'custom:remote') };
}
