import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { control, markupNodes } from './support/svelteControls.mjs';

const bottomBarSource = readFileSync(new URL('../src/components/BottomBar.svelte', import.meta.url), 'utf8');
const taskbarPinsSource = readFileSync(new URL('../src/lib/taskbarPins.ts', import.meta.url), 'utf8');
const taskbarMenusSource = readFileSync(new URL('../src/lib/taskbarMenus.ts', import.meta.url), 'utf8');
const quickLaunchPanelSource = readFileSync(new URL('../src/components/QuickLaunchPanelSurface.svelte', import.meta.url), 'utf8');
const quickLaunchLibSource = readFileSync(new URL('../src/lib/quickLaunchPanel.ts', import.meta.url), 'utf8');

test('app-managed quick icon frontend path is retired', () => {
  assert.doesNotMatch(taskbarPinsSource, /invoke|listQuickIcons|launchQuickIcon|QuickIcon/);
  assert.doesNotMatch(taskbarMenusSource, /QuickIcon|showQuickIconContextMenu|QUICK_ICON_MENU_ACTIONS/);
  assert.doesNotMatch(bottomBarSource, /quickIcons|quick-icon|Pinned quick icons|quick-launch-menu/);
});

test('quick launch button closes on pointerdown and suppresses the racing reopen click', () => {
  const closeFn = bottomBarSource.match(
    /listen<QuickLaunchClosedPayload>\(QUICK_LAUNCH_CLOSED_EVENT, \(event(?:: [^)]+)?\) => \{[\s\S]*?^    \}\)\);/m
  )?.[0] ?? '';
  assert.doesNotMatch(closeFn, /suppressQuickLaunchClick = false;/);
});

test('quick launch close handler leaves suppression for trailing click consumption only', () => {
  const closeFn = bottomBarSource.match(
    /listen<QuickLaunchClosedPayload>\(QUICK_LAUNCH_CLOSED_EVENT, \(event(?:: [^)]+)?\) => \{[\s\S]*?^    \}\)\);/m
  )?.[0] ?? '';
  assert.doesNotMatch(closeFn, /suppressQuickLaunchClick = false;/);
  const clickFn = bottomBarSource.match(/function handleQuickLaunchClick\(\) \{[\s\S]*?^  \}/m)?.[0] ?? '';
});

test('quick launch selected row keeps visible focus indicator distinct from hover selection', () => {
  const focusedRule = quickLaunchPanelSource.match(/\.rows button:focus-visible \{[\s\S]*?^  \}/m)?.[0] ?? '';
  const selectedRule = quickLaunchPanelSource.match(/\.rows button\.focused \{[\s\S]*?^  \}/m)?.[0] ?? '';
  const baseRule = quickLaunchPanelSource.match(/\.rows button \{[\s\S]*?^  \}/m)?.[0] ?? '';
  assert.match(baseRule, /border: 1px solid transparent;/);
  assert.match(selectedRule, /background: var\(--js-color-selected\);/);
  assert.doesNotMatch(selectedRule, /outline|box-shadow|border-color/);
  assert.match(focusedRule, /background: var\(--js-color-selected\);/);
  assert.ok(
    !(/outline:\s*none;/.test(focusedRule)
      && /box-shadow:\s*none;/.test(focusedRule)
      && /border-color:\s*transparent;/.test(focusedRule)),
    'focus-visible must not suppress outline, box-shadow, and border-color together'
  );
  assert.match(
    focusedRule,
    /outline:\s*(?!none\b)[^;]+;|box-shadow:\s*(?!none\b)[^;]+;|border-color:\s*(?!transparent\b)[^;]+;/,
    'focus-visible must expose outline, box-shadow, or non-transparent border-color'
  );
});

test('access-denied launch retries original shortcut with runas and AppX target fallback stays elevated', () => {
  const launchersSource = readFileSync(new URL('../src-tauri/src/launchers.rs', import.meta.url), 'utf8');
  const adminFn = launchersSource.match(/fn launch_pinned_taskbar_app_as_admin\(shortcut_path: PathBuf\) -> Result<\(\), String> \{[\s\S]*?^    \}/m)?.[0] ?? '';
  assert.match(launchersSource, /Ok\(SE_ERR_ACCESSDENIED\) => launch_pinned_taskbar_app_as_admin\(shortcut_path\)/);
  assert.match(launchersSource, /SE_ERR_FNF_NOASSOC/);
  assert.match(adminFn, /Some\("runas"\)/);
  assert.doesNotMatch(adminFn, /Some\("runas"\)[\s\S]*shell_execute_target\(PathBuf::from\(target_path\), None/);
});

