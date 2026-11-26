import assert from 'node:assert/strict';
import { readFileSync, readdirSync, statSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import test from 'node:test';

// FE-53 native side: WebView2 default context menus must stay enabled, otherwise allowing the
// contextmenu event in editable inputs would still show no cut/copy/paste menu.
const root = new URL('../', import.meta.url);
const walk = (dir) => readdirSync(dir).flatMap((name) => {
  const full = join(dir, name);
  return statSync(full).isDirectory() ? walk(full) : full.endsWith('.rs') ? [full] : [];
});

test('vendored wry defaults WebView2 default context menus to enabled', () => {
  const lib = readFileSync(new URL('src-tauri/vendor/wry/src/lib.rs', root), 'utf8');
  // Extract the declared default value and compare it structurally.
  const defaults = [...lib.matchAll(/default_context_menus:\s*(true|false)\b/g)].map((match) => match[1]);
  assert.ok(defaults.length > 0, 'vendored wry must declare default_context_menus');
  assert.deepEqual([...new Set(defaults)], ['true']);
});

test('no JasonShell Rust source or tauri.conf disables WebView2 default context menus', () => {
  const DISABLES = /with_default_context_menus\(\s*false|SetAreDefaultContextMenusEnabled\(\s*(false|0)/;
  const offenders = walk(fileURLToPath(new URL('src-tauri/src/', root)))
    .filter((file) => DISABLES.test(readFileSync(file, 'utf8')));
  assert.deepEqual(offenders, []);
  const conf = JSON.parse(readFileSync(new URL('src-tauri/tauri.conf.json', root), 'utf8'));
  const confKeys = [];
  const collect = (value) => {
    if (value && typeof value === 'object') for (const [key, child] of Object.entries(value)) { confKeys.push(key); collect(child); }
  };
  collect(conf);
  assert.deepEqual(confKeys.filter((key) => key === 'defaultContextMenus' || key === 'default_context_menus'), []);
});
