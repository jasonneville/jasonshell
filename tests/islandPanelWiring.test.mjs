import assert from 'node:assert/strict';
import { existsSync } from 'node:fs';
import test from 'node:test';
import { readRepoFile } from './support/repoSource.mjs';
import { COMMAND_NAMES, COMMAND_WINDOWS, EVENTS } from '../dist-tests/ipc/bindings.js';
import { UI_STATE_SECTIONS } from '../dist-tests/lib/uiState.js';
import { resolveSurfaceFromLabel, shellSurfaceMetadata } from '../dist-tests/lib/shellSurface.js';

// Island pill panel wiring contracts built from structured data (JSON, compiled modules, generated bindings). The
// Rust-side registration guards live in src-tauri/tests/island_panel_wiring.rs and panel_geometry_wiring.rs; the
// pill and panel behaviour is asserted by tests/components/top-bar-island-pill.test.ts, island-panel-surface.test.ts and
// tests/browser/specs/top-bar-island.spec.mjs.
const exists = (relative) => existsSync(new URL(`../${relative}`, import.meta.url));
const commandList = () => {
  const parsed = JSON.parse(readRepoFile('src-tauri/ipc/commands.json'));
  return Array.isArray(parsed) ? parsed : parsed.commands;
};

test('pill, panel surface, formatters and the Rust glue exist', () => {
  for (const file of [
    'src/components/TopBarIslandPill.svelte',
    'src/components/IslandPanelSurface.svelte',
    'src/features/island/island.ts',
    'src-tauri/src/island_panel.rs',
    'src-tauri/src/island_panel/placement.rs'
  ]) assert.ok(exists(file), file);
});

test('both commands are registered with the decided windows and module path', () => {
  const list = commandList();
  const show = list.find((command) => command.name === 'show_island_panel');
  const hide = list.find((command) => command.name === 'hide_island_panel');
  assert.ok(show, 'show_island_panel missing from commands.json');
  assert.ok(hide, 'hide_island_panel missing from commands.json');
  assert.deepEqual(show.windows, ['top-bar']);
  assert.deepEqual(hide.windows, ['island-panel', 'top-bar']);
  assert.equal(show.path, 'island_panel::show_island_panel');
  assert.equal(hide.path, 'island_panel::hide_island_panel');
});

test('media_control is also callable from the panel; the bar keeps it for middle-click', () => {
  const entry = commandList().find((command) => command.name === 'media_control');
  assert.deepEqual([...entry.windows].sort(), ['island-panel', 'top-bar']);
});

test('the island-panel window is registered like the other flyouts', () => {
  const windows = JSON.parse(readRepoFile('src-tauri/ipc/windows.json'));
  assert.ok(windows['island-panel'], 'windows.json has island-panel');
  assert.ok(windows['island-panel'].core.includes('core:event:allow-listen'), 'listens to its own open/closed events');
});

test('the renderer resolves and titles the surface', () => {
  assert.equal(resolveSurfaceFromLabel('island-panel'), 'island-panel');
  const meta = shellSurfaceMetadata['island-panel'];
  assert.ok(meta, 'surface metadata exists');
  assert.ok(meta.title.length > 0 && meta.subtitle.length > 0);
});

test('the generated bindings list the commands per window and both events', () => {
  assert.deepEqual([...COMMAND_WINDOWS.show_island_panel], ['top-bar']);
  assert.deepEqual([...COMMAND_WINDOWS.hide_island_panel], ['island-panel', 'top-bar']);
  assert.deepEqual([...COMMAND_WINDOWS.media_control].sort(), ['island-panel', 'top-bar']);
  for (const name of ['media_seek', 'media_set_volume', 'media_set_mute']) {
    assert.deepEqual([...COMMAND_WINDOWS[name]], ['island-panel'], name);
  }
  assert.equal(COMMAND_NAMES.showIslandPanel, 'show_island_panel');
  assert.equal(COMMAND_NAMES.hideIslandPanel, 'hide_island_panel');
  assert.equal(EVENTS.islandPanelOpen, 'island-panel:open');
  assert.equal(EVENTS.islandPanelClosed, 'island-panel:closed');
});

test('the island panel moves and resizes through set_panel_geometry; resize_island_panel is gone', () => {
  const entry = commandList().find((command) => command.name === 'set_panel_geometry');
  assert.ok(entry, 'set_panel_geometry missing from commands.json');
  assert.ok(entry.windows.includes('island-panel'));
  assert.equal(entry.path, 'panel_geometry::set_panel_geometry');
  assert.equal(entry.thread, 'main');
  assert.ok(COMMAND_WINDOWS.set_panel_geometry.includes('island-panel'));
  assert.equal(COMMAND_NAMES.setPanelGeometry, 'set_panel_geometry');
  assert.equal(commandList().find((command) => command.name === 'resize_island_panel'), undefined);
  assert.equal(COMMAND_WINDOWS.resize_island_panel, undefined);
  assert.equal(COMMAND_NAMES.resizeIslandPanel, undefined);
});

test('the island panel capability holds the geometry permission and the top bar does not', () => {
  const panel = JSON.parse(readRepoFile('src-tauri/capabilities/generated/island-panel.json'));
  const bar = JSON.parse(readRepoFile('src-tauri/capabilities/generated/top-bar.json'));
  assert.ok(panel.permissions.includes('allow-set-panel-geometry'));
  assert.ok(!panel.permissions.includes('allow-resize-island-panel'));
  assert.ok(!bar.permissions.includes('allow-set-panel-geometry'));
});

test('islandPanel is a persisted UI-state section', () => {
  assert.ok(UI_STATE_SECTIONS.includes('islandPanel'));
});

test('the panel may follow the feeds from its own window', () => {
  for (const name of ['subscribe_state', 'ack_state', 'unsubscribe_state', 'surface_ready', 'surface_closed_ack']) {
    assert.ok(COMMAND_WINDOWS[name].includes('island-panel'), name);
  }
  assert.ok(!COMMAND_WINDOWS.show_island_panel.includes('island-panel'), 'the panel cannot reopen itself');
  assert.ok(!COMMAND_WINDOWS.get_backdrop_status.includes('island-panel'), 'opaque flyout');
});
