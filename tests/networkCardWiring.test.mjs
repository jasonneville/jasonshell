import assert from 'node:assert/strict';
import { existsSync } from 'node:fs';
import test from 'node:test';
import { readRepoFile } from './support/repoSource.mjs';
import { COMMAND_NAMES, COMMAND_WINDOWS, EVENTS } from '../dist-tests/ipc/bindings.js';
import { resolveSurfaceFromLabel, shellSurfaceMetadata } from '../dist-tests/lib/shellSurface.js';
import {
  NETWORK_CARD_HIDE_DELAY_MS,
  NETWORK_CARD_SHOW_DELAY_MS
} from '../dist-tests/features/top-bar/networkCardTiming.js';

// Network card window wiring contracts from structured data (JSON, compiled modules, generated bindings). The Rust-side
// registration guards live in src-tauri/tests/network_card_wiring.rs, network_card_model.rs and network_card_placement.rs;
// the top bar's hover/focus driver is asserted by tests/components/top-bar-status-widgets.test.ts, the card renderer by
// tests/components/network-card-surface.test.ts and tests/browser/specs/network-card.spec.mjs.
//
// Pinned TS seam: `src/features/top-bar/networkCardTiming.ts` (plain `.ts`, no runes, so the node tests can import it) exports
// `NETWORK_CARD_SHOW_DELAY_MS = 180` (as fast as the bottom-bar task previews: TASK_PREVIEW_DELAY_MS / TRAY_HOVER_SHOW_DELAY_MS) and `NETWORK_CARD_HIDE_DELAY_MS = 150`; `topBarStatusWidgets.svelte.ts` imports them from there.
const exists = (relative) => existsSync(new URL(`../${relative}`, import.meta.url));
const commandList = () => {
  const parsed = JSON.parse(readRepoFile('src-tauri/ipc/commands.json'));
  return Array.isArray(parsed) ? parsed : parsed.commands;
};

test('the card surface, its stylesheet, the timing module and the Rust glue exist', () => {
  for (const file of [
    'src/components/NetworkCardSurface.svelte',
    'src/components/NetworkCardSurface.css',
    'src/features/top-bar/networkCardTiming.ts',
    'src-tauri/src/network_card.rs',
    'src-tauri/src/network_card/model.rs'
  ]) assert.ok(exists(file), file);
});

test('both commands are registered top-bar only with the decided module path and async show', () => {
  const list = commandList();
  const show = list.find((command) => command.name === 'show_network_card');
  const hide = list.find((command) => command.name === 'hide_network_card');
  assert.ok(show, 'show_network_card missing from commands.json');
  assert.ok(hide, 'hide_network_card missing from commands.json');
  assert.deepEqual(show.windows, ['top-bar']);
  assert.deepEqual(hide.windows, ['top-bar']);
  assert.equal(show.path, 'network_card::show_network_card');
  assert.equal(hide.path, 'network_card::hide_network_card');
  assert.equal(show.thread, 'async');
  assert.ok(hide.thread, 'hide declares its thread');
});

test('get_network_details stays top-bar only: the card window never reads network data itself', () => {
  assert.deepEqual([...COMMAND_WINDOWS.get_network_details], ['top-bar']);
  assert.ok(!COMMAND_WINDOWS.show_network_card.includes('network-card'), 'the card cannot reopen itself');
  assert.ok(!COMMAND_WINDOWS.hide_network_card.includes('network-card'), 'the card cannot hide itself: click-through pure view');
});

test('the network-card window is registered with listen/unlisten only and nothing that emits or controls windows', () => {
  const windows = JSON.parse(readRepoFile('src-tauri/ipc/windows.json'));
  const entry = windows['network-card'];
  assert.ok(entry, 'windows.json has network-card');
  assert.deepEqual([...entry.core].sort(), ['core:event:allow-listen', 'core:event:allow-unlisten']);
});

test('the renderer resolves and titles the surface', () => {
  assert.equal(resolveSurfaceFromLabel('network-card'), 'network-card');
  const meta = shellSurfaceMetadata['network-card'];
  assert.ok(meta, 'surface metadata exists');
  assert.ok(meta.title.length > 0 && meta.subtitle.length > 0);
});

test('the generated bindings list the commands per window and both events', () => {
  assert.deepEqual([...COMMAND_WINDOWS.show_network_card], ['top-bar']);
  assert.deepEqual([...COMMAND_WINDOWS.hide_network_card], ['top-bar']);
  assert.equal(COMMAND_NAMES.showNetworkCard, 'show_network_card');
  assert.equal(COMMAND_NAMES.hideNetworkCard, 'hide_network_card');
  assert.equal(EVENTS.networkCardOpen, 'network-card:open');
  assert.equal(EVENTS.networkCardClosed, 'network-card:closed');
});

test('the card may do the handshake, follow the theme feed, fit itself and relay hover, and may not hold any other command', () => {
  for (const name of ['subscribe_state', 'ack_state', 'unsubscribe_state', 'surface_ready', 'fit_network_card', 'relay_shell_event']) {
    assert.ok(COMMAND_WINDOWS[name].includes('network-card'), name);
  }
  const held = Object.entries(COMMAND_WINDOWS).filter(([, windows]) => windows.includes('network-card')).map(([name]) => name).sort();
  assert.deepEqual(held, ['ack_state', 'fit_network_card', 'relay_shell_event', 'subscribe_state', 'surface_ready', 'unsubscribe_state']);
  for (const name of ['get_backdrop_status', 'surface_closed_ack']) {
    assert.ok(!COMMAND_WINDOWS[name].includes('network-card'), `${name}: opaque, no closing motion`);
  }
});

test('fit_network_card is callable only by the card, and the hover relay event is in the generated inventory', () => {
  assert.deepEqual([...COMMAND_WINDOWS.fit_network_card], ['network-card']);
  assert.equal(COMMAND_NAMES.fitNetworkCard, 'fit_network_card');
  assert.equal(EVENTS.networkCardHover, 'network-card:hover');
  assert.ok(COMMAND_WINDOWS.relay_shell_event.includes('network-card'));
  assert.ok(COMMAND_WINDOWS.relay_shell_event.includes('top-bar'), 'the bar relays too; unrelated windows keep their access');
  assert.ok(!COMMAND_WINDOWS.show_network_card.includes('network-card'));
});

test('the hover timing constants are the decided ones and the show delay is longer than the hide delay', () => {
  assert.equal(NETWORK_CARD_SHOW_DELAY_MS, 180);
  assert.equal(NETWORK_CARD_HIDE_DELAY_MS, 150);
  assert.ok(NETWORK_CARD_SHOW_DELAY_MS > NETWORK_CARD_HIDE_DELAY_MS);
});
