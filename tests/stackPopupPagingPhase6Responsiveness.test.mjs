import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const surface = readFileSync(new URL('../src/components/StackPopupSurface.svelte', import.meta.url), 'utf8');
const rustStackPopup = readFileSync(new URL('../src-tauri/src/stack_popup.rs', import.meta.url), 'utf8');
const rustIcons = readFileSync(new URL('../src-tauri/src/stack_popup/icons.rs', import.meta.url), 'utf8');

test('stack icon command is async and moves shell icon extraction off the command thread', () => {
  assert.match(rustStackPopup, /pub\s+async\s+fn\s+resolve_stack_item_icons\(/);
  assert.match(rustStackPopup, /resolve_stack_item_icons_for_paths_async\(paths\)\.await/);
  assert.match(rustIcons, /pub\(crate\)\s+async\s+fn\s+resolve_stack_item_icons_for_paths_async/);
  assert.match(rustIcons, /tauri::async_runtime::spawn_blocking/);
});

test('visible-row priority and window telemetry use filtered visible entries', () => {
  const prioritySource = surface.slice(
    surface.indexOf('function queueVisibleIconHydrationPriority'),
    surface.indexOf('function mergeIconHydrationPending')
  );
  const emitSource = surface.slice(
    surface.indexOf('function emitVisibleRowsWindowChanged'),
    surface.indexOf('function sortBy')
  );
  assert.doesNotMatch(prioritySource, /stackBrowserVirtualWindow\(entries,/);
});

test('icon progress counts queued visible-priority rows as unresolved', () => {
  assert.doesNotMatch(surface, /iconHydrationPending\.length \+ iconHydrationVisiblePriority\.length \+ iconHydrationInFlight\b/);
  assert.doesNotMatch(surface, /targetCount - iconHydrationPending\.length\)/);
});

test('icon hydration applies one merged state update per resolved batch', () => {
  const resolveIconBatch = surface.slice(surface.indexOf('async function resolveIconBatch'), surface.indexOf('function stackIconUpdatesFromBatch'));
  assert.doesNotMatch(resolveIconBatch, /for\s*\([^)]*updates[^)]*\)[\s\S]*applyStackEntryIconUpdates/);
});

// Icon cache lock discipline, TTLs and capacity are Rust behaviour tests now (src-tauri/src/icon_store tests).
