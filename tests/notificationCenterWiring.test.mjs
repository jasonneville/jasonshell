import assert from 'node:assert/strict';
import { existsSync } from 'node:fs';
import test from 'node:test';
import { readRepoFile } from './support/repoSource.mjs';
import * as bindings from '../dist-tests/ipc/bindings.js';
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
  activate_notification: ['notification-center'],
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

test('the renderer entry contract carries a required iconUrl and the surface wires icon, close and dense rows', () => {
  const parser = readRepoFile('src/features/notifications/notificationCenter.ts');
  assert.match(parser, /iconUrl: string/, 'NotificationEntry.iconUrl is a required string');
  assert.match(parser, /typeof iconUrl !== 'string'/, 'the strict parser rejects a missing or non-string iconUrl');
  const surface = readRepoFile('src/components/NotificationCenterSurface.svelte');
  assert.match(surface, /iconSrc\(/, 'icons go through iconSrc (valid icon-protocol urls only, failure fallback)');
  assert.match(surface, /markIconFailed\(/, 'a failed icon load falls back to the tile');
  assert.match(surface, /label="Close notifications"/, 'the header has the shared close IconButton');
  assert.match(surface, /IPC_COMMANDS\.hideNotificationCenter/, 'close and Escape both ask the shell to hide');
  assert.match(surface, /aria-expanded/, 'dense rows expose their expanded state');
  assert.match(surface, /data-unread/, 'unread rows are flagged');
  assert.match(surface, /data-dismiss-id/, 'the dismiss hook stays');
  assert.match(surface, /data-notification-icon-fallback/, 'the initial tile has its hook');
});

test('the top bar bell badge is a dot that opens into the number (A1) and stays a single aria-hidden element', () => {
  const bell = readRepoFile('src/components/TopBarNotificationBell.svelte');
  assert.match(bell, /data-notification-badge/);
  assert.match(bell, /data-badge-state/, 'the resting state is exposed for tests');
  assert.match(bell, /aria-hidden="true"/, 'the accessible name stays the single source of the count');
});

test('the generated bindings give NotificationEntry the iconUrl field', () => {
  const bindings = readRepoFile('src/ipc/bindings.ts');
  const entry = bindings.slice(bindings.indexOf('export type NotificationEntry'), bindings.indexOf('};', bindings.indexOf('export type NotificationEntry')));
  assert.match(entry, /iconUrl: string/, 'run npm run bindings:generate after the Rust model change');
});

test('activate_notification is allowed for the flyout window only and is bound for the renderer', () => {
  const capability = JSON.parse(readRepoFile('src-tauri/capabilities/generated/notification-center.json'));
  assert.ok(capability.permissions.includes('allow-activate-notification'), 'the flyout capability allows activate_notification');
  for (const other of ['top-bar', 'bottom-bar', 'task-preview', 'command-panel', 'quick-command-notification']) {
    const permissions = JSON.parse(readRepoFile(`src-tauri/capabilities/generated/${other}.json`)).permissions;
    assert.ok(!permissions.includes('allow-activate-notification'), `${other} must not call activate_notification`);
  }
  assert.equal(typeof bindings.commands.activateNotification, 'function', 'the typed binding exists');
  assert.equal(bindings.COMMAND_NAMES.activateNotification, 'activate_notification');
  assert.deepEqual(bindings.COMMAND_WINDOWS.activate_notification, ['notification-center'], 'caller table lists only notification-center');
});

test('the top bar learns about an activated Quick Command notification through notification-center:open-command-panel', () => {
  assert.equal(bindings.EVENTS.notificationCenterOpenCommandPanel, 'notification-center:open-command-panel');
});
