import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import {
  clampShellBarHeight,
  shellBarHeightForSettingsUpdate,
  shellBarHeightFromDrag
} from '../dist-tests/lib/shellBarResize.js';
import { defaultShellSettings } from '../dist-tests/lib/settings.js';

const topBarSource = readFileSync(new URL('../src/components/TopBar.svelte', import.meta.url), 'utf8');
const bottomBarSource = readFileSync(new URL('../src/components/BottomBar.svelte', import.meta.url), 'utf8');
const settingsPanelSource = readFileSync(new URL('../src/components/SettingsPanelSurface.svelte', import.meta.url), 'utf8');
const appbarSource = readFileSync(new URL('../src-tauri/src/appbar.rs', import.meta.url), 'utf8');
const mainSource = readFileSync(new URL('../src-tauri/src/main.rs', import.meta.url), 'utf8');

test('JSON shell settings default both shell bar height locks on', () => {
  assert.deepEqual(defaultShellSettings().ui, {
    activeWorkspaceId: null,
    enableDiagnosticsExport: false,
    searchMode: 'centeredHotkey',
    lockTopBarHeight: true,
    lockBottomBarHeight: true,
    topBarHeightLogical: 23.4,
    bottomBarHeightLogical: 32.4,
    secondaryMonitorBars: false
  });
});

test('shell bar drag math grows top downward and bottom upward within bounds', () => {
  assert.equal(clampShellBarHeight('top', 1), 18);
  assert.equal(clampShellBarHeight('bottom', Number.NaN), 24);
  assert.equal(clampShellBarHeight('top', 500), 120);
  assert.equal(shellBarHeightFromDrag('top', 23.4, 40, 35), 18.4);
  assert.equal(shellBarHeightFromDrag('bottom', 32.4, 70, 80), 24);
  assert.equal(shellBarHeightFromDrag('top', 23.4, 10, 40), 53.4);
  assert.equal(shellBarHeightFromDrag('bottom', 32.4, 100, 70), 62.4);
});

test('settings sync preserves optimistic resize heights until drag persistence settles', () => {
  assert.equal(shellBarHeightForSettingsUpdate('top', 23.4, 48, true), 48);
  assert.equal(shellBarHeightForSettingsUpdate('bottom', 32.4, 58, true), 58);
  assert.equal(shellBarHeightForSettingsUpdate('top', 23.4, 48, false), 23.4);
  assert.equal(shellBarHeightForSettingsUpdate('bottom', 32.4, 58, false), 32.4);
  assert.equal(shellBarHeightForSettingsUpdate('top', Number.NaN, 48, false), 18);
});

test('height persistence and locks use merge-safe backend commands instead of whole settings saves', () => {
  assert.match(settingsPanelSource, /updateShellBarLock\('top', lockTopBarHeight\)/);
  assert.match(settingsPanelSource, /updateShellBarLock\('bottom', lockBottomBarHeight\)/);
  assert.doesNotMatch(topBarSource, /saveShellSettings\(shellSettings\)[\s\S]*Failed to save top bar height/);
  assert.doesNotMatch(bottomBarSource, /saveShellSettings\(shellSettings\)[\s\S]*Failed to save bottom bar height/);
  assert.match(mainSource, /settings::save_shell_bar_height/);
  assert.match(mainSource, /settings::save_shell_bar_lock/);
});

test('settings panel exposes lock toggles for both shell bars', () => {
  assert.match(settingsPanelSource, /label="Lock top bar"/);
  assert.match(settingsPanelSource, /label="Lock bottom bar"/);
  assert.match(settingsPanelSource, /lockTopBarHeight/);
  assert.match(settingsPanelSource, /lockBottomBarHeight/);
  assert.match(settingsPanelSource, /updateShellBarLock\('top', lockTopBarHeight\)/);
  assert.match(settingsPanelSource, /updateShellBarLock\('bottom', lockBottomBarHeight\)/);
});

test('top and bottom bars gate visible resize handles behind unlocked settings', () => {
  assert.match(topBarSource, /class="bar-resize-handle top-bar-resize-handle"/);
  assert.match(bottomBarSource, /class="bar-resize-handle bottom-bar-resize-handle"/);
});

test('backend resize command re-reserves appbars and updates work area', () => {
  assert.match(mainSource, /appbar::resize_shell_bar/);
  assert.match(appbarSource, /pub async fn resize_shell_bar/); // lane scheduling / no lock across native calls: appbar_resize_tests.rs
  assert.match(appbarSource, /reserve\(top_hwnd, AppBarEdge::Top/);
  assert.match(appbarSource, /reserve\(bottom_hwnd, AppBarEdge::Bottom/);
  assert.match(appbarSource, /reserved shell work area after shell bar resize/);
});

test('startup appbar reservation uses persisted shell bar heights', () => {
  const activationSource = appbarSource.slice(
    appbarSource.indexOf('pub fn activate_shell_surfaces'),
    appbarSource.indexOf('fn cancel_activation_plan_before_side_effects')
  );
  const claimIndex = activationSource.indexOf('begin_activation_plan(&state)?');
  const settingsLoadIndex = activationSource.indexOf('load_shell_settings_for_app(&app_handle)');

  assert.notEqual(claimIndex, -1);
  assert.notEqual(settingsLoadIndex, -1);
  assert.ok(claimIndex < settingsLoadIndex, 'activation must claim busy phase before settings I/O');
  assert.match(activationSource, /settings\.ui\.top_bar_height_logical/);
  assert.match(activationSource, /settings\.ui\.bottom_bar_height_logical/);
  assert.match(
    activationSource,
    /tracing::warn!\(\s*"failed to load shell settings for AppBar startup: \{error\}; using default shell bar heights"/
  );
  assert.match(
    activationSource,
    /\(TOP_BAR_HEIGHT_LOGICAL, BOTTOM_BAR_HEIGHT_LOGICAL\)/
  );
  assert.match(activationSource, /cancel_activation_plan_before_side_effects\(&state\)/);
});
