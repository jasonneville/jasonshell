import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import {
  hasTaskbarLauncherDragStarted,
  orderTaskbarLaunchers,
  reconcileTaskbarLauncherOrder,
  resolveTaskbarLauncherPointerRelease,
  taskbarLauncherOrderFromDisplacement,
  normalizeTaskbarPinTargetKey,
  preserveExplorerTaskbarPins
} from '../dist-tests/lib/taskbarPins.js';

const bottomBarSource = readFileSync(new URL('../src/components/BottomBar.svelte', import.meta.url), 'utf8');
const bottomBarCss = readFileSync(new URL('../src/components/BottomBar.css', import.meta.url), 'utf8');
const commandsSource = readFileSync(new URL('../src/ipc/commands.ts', import.meta.url), 'utf8');
const settingsSource = readFileSync(new URL('../src/lib/settings.ts', import.meta.url), 'utf8');
const taskbarMenusSource = readFileSync(new URL('../src/lib/taskbarMenus.ts', import.meta.url), 'utf8');
const quickLaunchRustSource = readFileSync(new URL('../src-tauri/src/quick_launch_panel.rs', import.meta.url), 'utf8');
const quickLaunchPanelSurfaceSource = readFileSync(new URL('../src/components/QuickLaunchPanelSurface.svelte', import.meta.url), 'utf8');

const chrome = {
  id: 'launcher-chrome',
  name: 'Chrome',
  shortcutPath: 'C:\\Pins\\Chrome.lnk',
  targetPath: 'C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe',
  iconUrl: 'data:image/png;base64,aaa'
};

const code = {
  id: 'launcher-code',
  name: 'Code',
  shortcutPath: 'C:\\Pins\\Code.lnk',
  targetPath: 'C:\\Users\\me\\AppData\\Local\\Programs\\Microsoft VS Code\\Code.exe',
  iconUrl: 'data:image/png;base64,bbb'
};

const terminal = {
  id: 'launcher-terminal',
  name: 'Terminal',
  shortcutPath: 'C:\\Pins\\Terminal.lnk',
  targetPath: 'C:\\Users\\me\\AppData\\Local\\Microsoft\\WindowsApps\\wt.exe',
  iconUrl: 'data:image/png;base64,ccc'
};

test('normalizes Windows-like taskbar pin target keys for diagnostics', () => {
  assert.equal(
    normalizeTaskbarPinTargetKey('C:/Program Files/Google/Chrome/Application/chrome.exe'),
    'c:\\program files\\google\\chrome\\application\\chrome.exe'
  );
  assert.equal(
    normalizeTaskbarPinTargetKey('  \\\\Server\\Share\\Tool.exe  '),
    '\\\\server\\share\\tool.exe'
  );
});

test('preserves Explorer launchers without app-managed quick icon dedupe', () => {
  const launchers = [chrome, code];

  const filtered = preserveExplorerTaskbarPins(launchers);
  assert.deepEqual(filtered.map((launcher) => launcher.name), ['Chrome', 'Code']);
});

test('reconciles local Explorer launcher order across native refreshes', () => {
  assert.deepEqual(
    reconcileTaskbarLauncherOrder(
      [terminal.shortcutPath, chrome.shortcutPath],
      [chrome, code, terminal]
    ),
    [terminal.shortcutPath, chrome.shortcutPath, code.shortcutPath]
  );
});

test('orders Explorer launchers by local drag order without mutating launcher data', () => {
  assert.deepEqual(
    orderTaskbarLaunchers([chrome, code, terminal], [terminal.shortcutPath, chrome.shortcutPath])
      .map((launcher) => launcher.name),
    ['Terminal', 'Chrome', 'Code']
  );
});

test('uses task-window-style launcher drag threshold and displacement ordering', () => {
  const order = [chrome.shortcutPath, code.shortcutPath, terminal.shortcutPath];
  const rects = [
    { key: chrome.shortcutPath, left: 0, width: 40 },
    { key: code.shortcutPath, left: 40, width: 40 },
    { key: terminal.shortcutPath, left: 80, width: 40 }
  ];

  assert.equal(hasTaskbarLauncherDragStarted(100, 105), false);
  assert.equal(hasTaskbarLauncherDragStarted(100, 106), true);
  assert.deepEqual(taskbarLauncherOrderFromDisplacement(chrome.shortcutPath, order, rects, 81), [
    code.shortcutPath,
    terminal.shortcutPath,
    chrome.shortcutPath
  ]);
  assert.deepEqual(taskbarLauncherOrderFromDisplacement(terminal.shortcutPath, order, rects, -81), [
    terminal.shortcutPath,
    chrome.shortcutPath,
    code.shortcutPath
  ]);
});

test('launcher pointer release suppresses click only after a real drag', () => {
  assert.deepEqual(resolveTaskbarLauncherPointerRelease(chrome.shortcutPath, false), {
    suppressClickKey: null
  });
  assert.deepEqual(resolveTaskbarLauncherPointerRelease(chrome.shortcutPath, true), {
    suppressClickKey: chrome.shortcutPath
  });
});

test('BottomBar keeps launcher order state but no longer renders inline launcher strip', () => {
  assert.doesNotMatch(bottomBarSource, /<div class="launcher-strip-launchers"|<MeltActionButton\s+class=\{`launcher-button/);
});

test('bottom bar quick launch button opens alphabetical upward list', () => {
  assert.match(bottomBarSource, /Quick Launch/);
  assert.match(bottomBarSource, /ariaHaspopup="dialog"/);
  assert.match(bottomBarSource, /quick-launch-panel:closed|quickLaunchPanelClosed/);
});

test('quick launch protocol source contracts keep camelCase payloads and scoped events', () => {
  assert.match(quickLaunchRustSource, /#\[serde\(rename_all = "camelCase"\)\]\s+pub struct QuickLaunchPanelShowArgs/);
  assert.match(quickLaunchRustSource, /#\[serde\(rename_all = "camelCase"\)\]\s+pub struct QuickLaunchPanelSelectArgs/);
  assert.match(quickLaunchRustSource, /#\[serde\(rename_all = "camelCase"\)\]\s+pub struct QuickLaunchPanelOpenPayload/);
  assert.match(quickLaunchRustSource, /#\[serde\(rename_all = "camelCase"\)\]\s+pub struct QuickLaunchPanelRow/);
  assert.match(quickLaunchRustSource, /emit_to\(\s*QUICK_LAUNCH_PANEL_LABEL,\s*QUICK_LAUNCH_PANEL_OPEN_EVENT/);
  assert.match(quickLaunchRustSource, /emit_to\(\s*BOTTOM_BAR_LABEL,\s*QUICK_LAUNCH_PANEL_CLOSED_EVENT/);
  assert.match(quickLaunchRustSource, /emit_to\(\s*QUICK_LAUNCH_PANEL_LABEL,\s*QUICK_LAUNCH_PANEL_CLOSED_EVENT/);
  // Completion hides only the live session, in one UI-thread turn, after the launch finished.
  assert.match(quickLaunchRustSource, /\.await\?;\s+hide_after_action\(&app_handle, nonce\)\s*\.await/);
  assert.match(quickLaunchRustSource, /\.finish_if_nonce\(&nonce\)/);
  assert.match(quickLaunchRustSource, /validate_quick_launch_panel_shortcut\(\s*args\.nonce\.as_str\(\),\s*args\.shortcut_path\.as_str\(\),?\s*\)\?/);
  assert.match(quickLaunchRustSource, /allowed_shortcuts\.contains\(&canonical_shortcut_path\)/);
  assert.match(quickLaunchRustSource, /launch_pinned_taskbar_app_internal\(\s*shortcut_path\.to_string_lossy\(\)\.into_owned\(\),?\s*\)\s*\}\)/);
  assert.match(quickLaunchRustSource, /let result = crate::launchers::run_pinned_taskbar_app_as_admin\(\s*shortcut_path\.to_string_lossy\(\)\.into_owned\(\),?\s*\);\s+result\s+\}\)/);
  // The session ends at the request: the bottom bar hears the nonce there, the panel's own copy after the native hide.
  assert.match(quickLaunchRustSource, /request_hide\(\s*app_handle,\s*QUICK_LAUNCH_PANEL_LABEL,\s*reason,\s*move \|app\| \{\s*let _ = emit_closed_to_bottom_bar\(app, &nonce\);\s*\},\s*move \|app\| \{\s*let _ = emit_closed_to_panel\(app, &panel_nonce\);/);
  // Every hide advances the tombstone generation before any window call.
  assert.match(quickLaunchRustSource, /fn take_hide\(&mut self\) -> Option<String> \{\s+self\.generation \+= 1;/);
  assert.match(quickLaunchRustSource, /emit_to\(\s*QUICK_LAUNCH_PANEL_LABEL,\s*QUICK_LAUNCH_PANEL_CLOSED_EVENT/);
  assert.match(quickLaunchPanelSurfaceSource, /quickLaunchSelectionInFlight = true;/);
  assert.match(quickLaunchPanelSurfaceSource, /role="option"[\s\S]*?aria-haspopup="menu"/);
  assert.match(quickLaunchPanelSurfaceSource, /await invoke\('select_quick_launch_panel', \{ args: \{ nonce: quickLaunchNonce, shortcutPath: launcher\.shortcutPath \} \}\);/);
  assert.match(quickLaunchPanelSurfaceSource, /quickLaunchSelectionInFlight = false;/);
  assert.doesNotMatch(bottomBarSource, /quick-launch-panel:select/);
});

test('bottom bar renders only Explorer taskbar pins before open windows', () => {
  assert.match(bottomBarSource, /Pinned Explorer taskbar apps/);
  assert.doesNotMatch(bottomBarSource, /listQuickIcons|launchQuickIcon|showQuickIconContextMenu/);
  assert.doesNotMatch(bottomBarSource, /quickIcons|quick-icon|Pinned quick icons|launcher-strip-launchers/);
  assert.doesNotMatch(bottomBarCss, /quick-icon/);
});

test('frontend no longer exposes app-managed quick icon IPC or settings path', () => {
  assert.doesNotMatch(commandsSource, /listQuickIcons|pinTaskWindowQuickIcon|unpinQuickIcon|launchQuickIcon/);
  assert.doesNotMatch(commandsSource, /showQuickIconContextMenu/);
  assert.doesNotMatch(settingsSource, /quickIcons|QuickIconsSettings|defaultQuickIconsSettings/);
  assert.doesNotMatch(taskbarMenusSource, /QuickIcon|showQuickIconContextMenu|QUICK_ICON_MENU_ACTIONS/);
});
