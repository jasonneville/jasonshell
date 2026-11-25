// Tier 3 item 4 RED: Rust answers `themes list` and validates `theme set <id>` / voice theme names from a built-in catalog,
// so the catalog must never drift from the renderer's list. The renderer stays the source of truth: `src/lib/themes.ts`
// SHELL_THEMES. Rust embeds `src-tauri/ipc/builtin-themes.json` (`theme_catalog.rs`, `include_str!`); this test pins them together.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { SHELL_THEMES } from '../dist-tests/lib/themes.js';

const catalog = JSON.parse(readFileSync(new URL('../src-tauri/ipc/builtin-themes.json', import.meta.url), 'utf8'));

test('the Rust built-in theme catalog is an array of exactly {id, label} entries', () => {
  assert.ok(Array.isArray(catalog), 'builtin-themes.json must be a JSON array');
  assert.ok(catalog.length >= 2);
  for (const entry of catalog) {
    assert.deepEqual(Object.keys(entry).sort(), ['id', 'label']);
    assert.equal(typeof entry.id, 'string');
    assert.equal(typeof entry.label, 'string');
  }
});

test('the Rust catalog lists every renderer built-in theme, in order, with the same labels', () => {
  assert.deepEqual(
    catalog,
    SHELL_THEMES.map(({ id, label }) => ({ id, label })),
    'run the catalog update after changing SHELL_THEMES (the contract names the one-line script)'
  );
});

test('built-in ids are unique and fit the theme-id alphabet the CLI accepts', () => {
  const ids = catalog.map((entry) => entry.id);
  assert.equal(new Set(ids).size, ids.length);
  for (const id of ids) assert.match(id, /^[A-Za-z0-9][A-Za-z0-9._:-]{0,159}$/);
});
