import assert from 'node:assert/strict';
import { existsSync } from 'node:fs';
import test from 'node:test';
import { readRepoFile } from './support/repoSource.mjs';
import { defaultShellSettings } from '../dist-tests/lib/settings.js';
import { resolveSurfaceFromLabel, shellSurfaceMetadata } from '../dist-tests/lib/shellSurface.js';

// PRD-32 / BB-09 / WIN-25 wiring contracts for the notification center + Do Not Disturb, built from structured data
// (JSON, compiled modules). The Rust-side registration guards (feed topic, handlers, privacy, banner gate, lazy
// window) live in src-tauri/tests/notification_center_wiring.rs; the surface's rendering, polling and hostile-text
// behaviour is asserted by tests/components/notification-center-surface.test.ts.
const exists = (relative) => existsSync(new URL(`../${relative}`, import.meta.url));
const commandList = () => {
  const parsed = JSON.parse(readRepoFile('src-tauri/ipc/commands.json'));
  return Array.isArray(parsed) ? parsed : parsed.commands;
};

test('notification center glue, pure model, renderer helpers and surface exist', () => {
  for (const file of [
    'src-tauri/src/notification_center.rs',
    'src-tauri/src/notification_center/model.rs',
    'src/features/notifications/notificationCenter.ts',
    'src/components/NotificationCenterSurface.svelte'
  ]) assert.ok(exists(file), file);
});

const COMMANDS = {
  show_notification_center: ['top-bar'],
  hide_notification_center: ['notification-center', 'top-bar'],
  dismiss_notification: ['notification-center'],
  clear_notifications: ['notification-center'],
  mark_notifications_read: ['notification-center'],
  set_do_not_disturb: ['notification-center']
};

test('every command is registered with the decided windows and module path', () => {
  const list = commandList();
  for (const [name, windows] of Object.entries(COMMANDS)) {
    const entry = list.find((command) => command.name === name);
    assert.ok(entry, `${name} missing from commands.json`);
    assert.deepEqual(entry.windows, windows, `${name} windows`);
    assert.equal(entry.path, `notification_center::${name}`);
  }
});

test('the renderer settings contract mirrors the notifications group with the same defaults', () => {
  assert.deepEqual(defaultShellSettings().notifications, { doNotDisturb: false, followFocusAssist: true });
});

test('the notification-center window is registered like the other flyouts', () => {
  const windows = JSON.parse(readRepoFile('src-tauri/ipc/windows.json'));
  assert.ok(windows['notification-center'], 'windows.json has notification-center');
  assert.ok(windows['notification-center'].core.includes('core:event:allow-listen'), 'listens to its own open/closed events');
});

test('the renderer resolves and titles the surface', () => {
  assert.equal(resolveSurfaceFromLabel('notification-center'), 'notification-center');
  const meta = shellSurfaceMetadata['notification-center'];
  assert.ok(meta, 'surface metadata exists');
  assert.ok(meta.title.length > 0 && meta.subtitle.length > 0);
});
