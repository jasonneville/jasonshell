import assert from 'node:assert/strict';
import { existsSync } from 'node:fs';
import test from 'node:test';
import { readRepoFile } from './support/repoSource.mjs';
import { defaultShellSettings } from '../dist-tests/lib/settings.js';
import { SETTINGS_REGISTRY } from '../dist-tests/features/settings/settingsRegistry.js';
import { resolveSurfaceFromLabel, shellSurfaceMetadata } from '../dist-tests/lib/shellSurface.js';

// PRD-25 / WIN-23 wiring guards for the opt-in secondary-monitor bars, built from structured data (JSON, compiled
// modules) rather than source text. The Rust-side registration guards live in src-tauri/tests/secondary_bars_wiring.rs.
// Behaviour is covered by src-tauri/tests/secondary_bars_*.rs, tests/components/secondary-bar.test.ts and tests/browser/secondary-bar.
const commands = () => {
  const parsed = JSON.parse(readRepoFile('src-tauri/ipc/commands.json'));
  return Array.isArray(parsed) ? parsed : parsed.commands;
};

test('planner and executor files exist', () => {
  for (const file of ['plan.rs', 'exec.rs', 'mod.rs']) assert.ok(existsSync(new URL(`../src-tauri/src/secondary_bars/${file}`, import.meta.url)), file);
});

test('windows.json declares the secondary-bar-* family with event listen/unlisten only', () => {
  const windows = JSON.parse(readRepoFile('src-tauri/ipc/windows.json'));
  const family = windows['secondary-bar-*'];
  assert.ok(family, 'secondary-bar-* missing');
  assert.deepEqual([...family.core].sort(), ['core:event:allow-listen', 'core:event:allow-unlisten']);
});

test('commands.json grants the family only the read-only strip commands', () => {
  const granted = commands().filter((c) => c.windows.includes('secondary-bar-*')).map((c) => c.name).sort();
  const required = ['ack_state', 'activate_task_window', 'subscribe_state', 'unsubscribe_state'];
  for (const name of required) assert.ok(granted.includes(name), `${name} must be granted`);
  const optional = new Set(['record_diagnostic', 'surface_ready']);
  const extra = granted.filter((name) => !optional.has(name) && !required.includes(name));
  assert.deepEqual(extra, [], 'over-granted');
});

test('the shell setting defaults off in the renderer contract and is a registered Settings toggle', () => {
  assert.equal(defaultShellSettings().ui.secondaryMonitorBars, false);
  const entry = SETTINGS_REGISTRY.find((item) => item.id === 'bars-clock.secondary-monitor-bars');
  assert.ok(entry, 'registered');
  assert.equal(entry.page, 'bars-clock');
});

test('the renderer routes secondary-bar-<n> (bounded to six digits) to the secondary-bar surface', () => {
  for (const label of ['secondary-bar-1', 'secondary-bar-42', 'secondary-bar-999999']) assert.equal(resolveSurfaceFromLabel(label), 'secondary-bar', label);
  for (const label of ['secondary-bar-0', 'secondary-bar-1000000', 'secondary-bar-', 'secondary-bar-1x', 'secondary-bar', 'xsecondary-bar-1', 'secondary-bar-01']) {
    assert.notEqual(resolveSurfaceFromLabel(label), 'secondary-bar', label);
  }
  assert.ok(shellSurfaceMetadata['secondary-bar'], 'surface metadata exists');
});
