import assert from 'node:assert/strict';
import { existsSync } from 'node:fs';
import test from 'node:test';
import { readRepoFile } from './support/repoSource.mjs';
import { SETTINGS_REGISTRY, searchSettings } from '../dist-tests/features/settings/settingsRegistry.js';
import { defaultShellSettings } from '../dist-tests/lib/settings.js';

// PRD-24 wiring contracts for virtual desktop awareness, built from structured data (JSON, compiled modules).
// The Rust-side registration guards (feed layers, watcher lifecycle, setting struct, scan) live in
// src-tauri/tests/virtual_desktop_wiring.rs; the renderer payload map is type-checked by svelte-check.
const exists = (relative) => existsSync(new URL(`../${relative}`, import.meta.url));
const commandList = () => {
  const parsed = JSON.parse(readRepoFile('src-tauri/ipc/commands.json'));
  return Array.isArray(parsed) ? parsed : parsed.commands;
};

test('virtual desktop glue and pure model files exist', () => {
  for (const file of ['src-tauri/src/virtual_desktop.rs', 'src-tauri/src/virtual_desktop/model.rs', 'src/features/top-bar/virtualDesktops.ts']) assert.ok(exists(file), file);
});

test('open_task_view is a top-bar-only command routed to virtual_desktop', () => {
  const entry = commandList().find((command) => command.name === 'open_task_view');
  assert.ok(entry, 'open_task_view missing from commands.json');
  assert.deepEqual(entry.windows, ['top-bar']);
  assert.equal(entry.path, 'virtual_desktop::open_task_view');
});

test('the taskbar.showAllDesktops setting defaults off in the renderer contract', () => {
  assert.deepEqual(defaultShellSettings().taskbar, { showAllDesktops: false });
});

test('the Settings registry exposes the switch under Bars & clock and search finds it by its synonyms', () => {
  const entry = SETTINGS_REGISTRY.find((item) => item.id === 'bars-clock.show-all-desktops');
  assert.ok(entry, 'registered');
  assert.equal(entry.page, 'bars-clock');
  assert.equal(entry.label, 'Show windows from all desktops');
  for (const query of ['virtual desktop', 'task view']) {
    assert.ok(searchSettings(query).some((hit) => JSON.stringify(hit).includes('bars-clock.show-all-desktops')), `"${query}" finds it`);
  }
});
