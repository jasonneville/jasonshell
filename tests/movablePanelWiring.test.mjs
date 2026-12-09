// Movable panels, cross-surface wiring contracts from structured data only (generated bindings, compiled modules, JSON). Source
// guards live in tests/components/movable-panel-source-guard.test.ts (the Node text-assertion ratchet forbids new source-text
// assertions here). Behaviour: tests/components/movable-panel-*.test.ts, the pure math: tests/panelGeometry.test.mjs +
// src-tauri/tests/panel_geometry_math.rs, real pointers: tests/browser/specs/movable-panel.spec.mjs.
import assert from 'node:assert/strict';
import test from 'node:test';
import { COMMAND_NAMES, COMMAND_WINDOWS, EVENTS } from '../dist-tests/ipc/bindings.js';
import { UI_STATE_SECTIONS } from '../dist-tests/lib/uiState.js';
import { readRepoFile } from './support/repoSource.mjs';

const LABELS = ['terminal-panel', 'command-panel', 'settings-panel', 'process-manager', 'speech-history-panel', 'island-panel', 'search-panel'];
const commands = () => JSON.parse(readRepoFile('src-tauri/ipc/commands.json'));

test('set_panel_geometry is generated for exactly the seven surfaces and the placed event has a constant', () => {
  assert.deepEqual([...COMMAND_WINDOWS.set_panel_geometry].sort(), [...LABELS].sort());
  assert.equal(COMMAND_NAMES.setPanelGeometry, 'set_panel_geometry');
  assert.equal(EVENTS.panelGeometryPlaced, 'panel-geometry:placed');
});

test('the generated bindings agree with the inventory for set_panel_geometry (main thread, geometry reason)', () => {
  const entry = commands().find((command) => command.name === 'set_panel_geometry');
  assert.ok(entry, 'listed in commands.json');
  assert.deepEqual([...entry.windows].sort(), [...LABELS].sort());
  assert.equal(entry.thread, 'main');
  assert.match(entry.reason, /^window-geometry:/);
});

test('the three old size commands are gone from the inventory and the generated bindings', () => {
  const names = commands().map((command) => command.name);
  for (const name of ['resize_island_panel', 'resize_search_panel', 'save_command_panel_size']) {
    assert.ok(!names.includes(name), name);
    assert.equal(COMMAND_WINDOWS[name], undefined, name);
  }
  for (const name of ['resizeIslandPanel', 'resizeSearchPanel', 'saveCommandPanelSize']) assert.equal(COMMAND_NAMES[name], undefined, name);
});

test('panelGeometry is a Rust-owned UI-state section the renderer can read, and no panel window gets a generic UI-state writer', () => {
  assert.ok(UI_STATE_SECTIONS.includes('panelGeometry'));
  // settings-panel legitimately holds the generic writer (themes, preferences); every other movable panel must not.
  for (const label of LABELS.filter((name) => name !== 'settings-panel')) {
    assert.ok(!(COMMAND_WINDOWS.save_ui_state ?? []).includes(label), `${label} must not write UI state`);
  }
});

test('every movable surface is granted the geometry permission and nothing else about moving or sizing windows', () => {
  for (const label of LABELS) {
    const capability = JSON.parse(readRepoFile(`src-tauri/capabilities/generated/${label}.json`));
    assert.ok(capability.permissions.includes('allow-set-panel-geometry'), label);
    for (const permission of capability.permissions) {
      assert.ok(typeof permission !== 'string' || !/^core:window:(allow-)?(set-size|set-position|start-resize-dragging|start-dragging|set-min-size|set-max-size)$/.test(permission), `${label} must not hold ${permission}`);
    }
  }
});
