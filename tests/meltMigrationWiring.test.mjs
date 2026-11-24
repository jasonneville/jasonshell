import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { control, markupNodes } from './support/svelteControls.mjs';

const packageJson = JSON.parse(readFileSync(new URL('../package.json', import.meta.url), 'utf8'));
function uncommentedSource(path) {
  return readFileSync(new URL(path, import.meta.url), 'utf8')
    .replace(/<!--[\s\S]*?-->/g, '')
    .replace(/\/\*[\s\S]*?\*\//g, '')
    .replace(/(^|[^:])\/\/.*$/gm, '$1');
}

const meltSelectSource = uncommentedSource('../src/components/melt/MeltSelect.svelte');
const meltRadioGroupSource = uncommentedSource('../src/components/melt/MeltRadioGroup.svelte');
const meltProgressSource = uncommentedSource('../src/components/melt/MeltProgress.svelte');
const meltActionButtonSource = uncommentedSource('../src/components/melt/MeltActionButton.svelte');
const settingsPanelSource = uncommentedSource('../src/components/SettingsPanelSurface.svelte');
const calendarPanelSource = uncommentedSource('../src/components/CalendarPanelSurface.svelte');
const stackGitPanelSource = uncommentedSource('../src/features/git/GitPanelHeader.svelte');
const processManagerSource = uncommentedSource('../src/components/ProcessManagerSurface.svelte');
const searchPanelSource = uncommentedSource('../src/components/SearchPanelSurface.svelte');
const taskPreviewSource = uncommentedSource('../src/components/TaskPreviewSurface.svelte');
const stackPopupSource = uncommentedSource('../src/components/StackPopupSurface.svelte');
const topBarSource = uncommentedSource('../src/components/TopBar.svelte');
const bottomBarSource = uncommentedSource('../src/components/BottomBar.svelte');
const svelteConfig = uncommentedSource('../svelte.config.js');

test('Melt UI migration uses the Svelte 5 Melt package only', () => {
  assert.match(packageJson.dependencies.melt, /^\^0\./);
  assert.equal(packageJson.dependencies['@melt-ui/svelte'], undefined);
  assert.equal(packageJson.devDependencies?.['@melt-ui/svelte'], undefined);
  assert.doesNotMatch(
    settingsPanelSource + processManagerSource + searchPanelSource + taskPreviewSource + stackPopupSource + topBarSource + bottomBarSource + meltSelectSource + meltRadioGroupSource + meltProgressSource + meltActionButtonSource,
    /@melt-ui\/svelte/
  );
  assert.match(svelteConfig, /vitePreprocess/);
  assert.doesNotMatch(svelteConfig, /preprocessMeltUI/);
});

test('shared JasonShell primitives wrap Melt builders', () => {
  assert.match(meltSelectSource, /import \{ Select \} from 'melt\/builders'/);
  assert.match(meltSelectSource, /new Select<string>/);
  assert.match(meltSelectSource, /select\.getOptionId\(option\.value\)/);
  assert.match(meltSelectSource, /data-open/);
  assert.match(meltRadioGroupSource, /import \{ RadioGroup \} from 'melt\/builders'/);
  assert.match(meltRadioGroupSource, /new RadioGroup/);
  assert.match(meltRadioGroupSource, /radioGroup\.getItem\(option\.value\)/);
  assert.match(meltRadioGroupSource, /data-state='checked'/);
  assert.match(meltProgressSource, /import \{ Progress \} from 'melt\/builders'/);
  assert.match(meltProgressSource, /new Progress/);
  assert.match(meltProgressSource, /progress\.root/);
  assert.match(meltProgressSource, /progress\.progress/);
  assert.match(meltProgressSource, /transform:\s*translateX\(var\(--neg-progress\)\)/);
  assert.doesNotMatch(meltProgressSource, /calc\(var\(--neg-progress\)\s*\*\s*100%\)/);
  assert.match(meltActionButtonSource, /import \{ Tooltip \} from 'melt\/builders'/);
  assert.match(meltActionButtonSource, /new Tooltip/);
  assert.doesNotMatch(meltActionButtonSource, /\{\.\.\.actionTooltip\.trigger\}/);
  assert.match(meltActionButtonSource, /\{\.\.\.actionTooltip\.content\}/);
  assert.match(meltActionButtonSource, /\.melt-action-button-tooltip \{[\s\S]*inset:\s*auto;[\s\S]*margin:\s*0;[\s\S]*\}/);
  assert.doesNotMatch(meltActionButtonSource, /export let ariaLabel\s*=\s*''/);
  assert.match(meltActionButtonSource, /data-path=\{dataPath\}/);
  assert.match(meltActionButtonSource, /disabled=\{disabled\}/);
  assert.match(meltActionButtonSource, /draggable=\{draggable\}/);
  assert.match(meltActionButtonSource, /role=\{role\}/);
  assert.match(meltActionButtonSource, /aria-sort=\{ariaSort\}/);
  assert.match(meltActionButtonSource, /aria-colindex=\{ariaColindex\}/);
  assert.match(meltActionButtonSource, /aria-current=\{ariaCurrent\}/);
  assert.match(meltActionButtonSource, /aria-selected=\{ariaSelected\}/);
  assert.match(meltActionButtonSource, /aria-disabled=\{ariaDisabled\}/);
  assert.match(meltActionButtonSource, /aria-controls=\{ariaControls\}/);
  assert.match(meltActionButtonSource, /aria-expanded=\{ariaExpanded\}/);
  assert.match(meltActionButtonSource, /name=\{name\}/);
  assert.match(meltActionButtonSource, /style=\{style\}/);
  assert.match(meltActionButtonSource, /value=\{value\}/);
});

test('search panel keeps pinning input-owned while safe buttons use Melt-backed controls', () => {
  assert.match(searchPanelSource, /function isCtrlEnterHotkey\(event: KeyboardEvent\)[\s\S]*event\.key === 'Enter' && event\.ctrlKey/);
  assert.match(searchPanelSource, /if \(isCtrlEnterHotkey\(event\)\)[\s\S]*pinSelectedFolder\(\)[\s\S]*return/);
  assert.match(searchPanelSource, /function pinSelectedFolder\(\)[\s\S]*emitToTopBar\.pinFolder\(/);
  assert.match(searchPanelSource, /<span class="pin-folder" aria-hidden="true">Pin<\/span>[\s\S]*<span class="pin-folder-shortcut">Ctrl\+Enter<\/span>/);
  assert.match(searchPanelSource, /role="option"/);
  assert.doesNotMatch(searchPanelSource, /<(?:button|MeltActionButton)[^>]*class="pin-folder"/);

  assert.match(taskPreviewSource, /import MeltActionButton from '\.\/melt\/MeltActionButton\.svelte'/);
  assert.match(taskPreviewSource, /<MeltActionButton[\s\S]*class=\{previewSurfaceClass\}[\s\S]*ariaDisabled=\{!preview\}[\s\S]*ariaLabel=\{preview \? `Activate \$\{preview\.title \|\| preview\.processName\}` : 'Task preview unavailable'\}/);
  assert.match(taskPreviewSource, /onClick=\{\(\) => void handlePreviewActivate\(\)\}/);
  assert.match(taskPreviewSource, /onKeyDown=\{\(event\) => void handlePreviewKeydown\(event\)\}/);
  assert.match(taskPreviewSource, /function handlePreviewPointerEnter\(\)[\s\S]*emitPreviewHoverEnter\(\)/);
  assert.match(taskPreviewSource, /async function handlePreviewPointerLeave\(event: PointerEvent\)[\s\S]*event\.currentTarget[\s\S]*event\.relatedTarget[\s\S]*root\.contains\(relatedTarget\)[\s\S]*requestPreviewHide\('schedule'\)/);
  assert.doesNotMatch(taskPreviewSource, /<button[\s\S]*class="surface preview-surface"/);
});

test('stack-popup safe controls use MeltActionButton while risky grid/ref controls stay raw by design', () => {
  assert.match(stackPopupSource, /<MeltActionButton type="submit">OK<\/MeltActionButton>/);
  assert.match(stackPopupSource, /import StackConfirmDialog from '\.\/StackConfirmDialog\.svelte'/);
  assert.match(stackPopupSource, /STACK_BROWSER_BACKGROUND_CONTEXT_MENU_IGNORE_SELECTORS/);
});

test('top-bar action and pinned-folder controls use Melt-backed buttons without breaking shell flows', () => {
  assert.match(topBarSource, /import MeltActionButton from '\.\/melt\/MeltActionButton\.svelte'/);
  assert.match(topBarSource, /<MeltActionButton[\s\S]*dataPath=\{pin\.path\}[\s\S]*ariaLabel=\{`Open pinned folder \$\{pin\.name\}`\}/);
  assert.match(topBarSource, /querySelectorAll<HTMLElement>\('button\[data-path\]'\)/);
  assert.match(topBarSource, /showContextMenuOverlay\(\{ source: 'top-bar', kind: 'pin', token, x: event\.clientX, y: event\.clientY \}\)/);
  assert.match(topBarSource, /showStackPopup\(\{/);
  assert.doesNotMatch(topBarSource, /<button[\s\S]*data-path=\{pin\.path\}/);
});

test('bottom-bar command buttons use Melt-backed action buttons without changing taskbar semantics', () => {
  assert.match(bottomBarSource, /import MeltActionButton from '\.\/melt\/MeltActionButton\.svelte'/);
  assert.equal((bottomBarSource.match(/<MeltActionButton/g) ?? []).length, 5);
  assert.doesNotMatch(
    bottomBarSource,
    /import\s+\{[^}]*\b(?:Toggle|Tabs|Popover|SpatialMenu)\b[^}]*\}\s+from 'melt\/builders'/
  );

  assert.doesNotMatch(bottomBarSource, /quick-icon-button|launchQuickIconFromBottomBar|openQuickIconMenu/);

  assert.doesNotMatch(bottomBarSource, /<div class="launcher-strip-launchers"|<MeltActionButton\s+class=\{`launcher-button/);

  assert.match(bottomBarSource, /class:task-group-active=\{group\.isActive\}/);
  assert.match(bottomBarSource, /class:task-group-busy=\{group\.isBusy\}/);
  assert.match(bottomBarSource, /class:task-group-minimized=\{group\.isMinimized\}/);
  assert.match(bottomBarSource, /data-task-group-key=\{group\.key\}/);
  assert.match(bottomBarSource, /data-window-count=\{group\.windows\.length\}/);
  assert.match(bottomBarSource, /role="group"/);
  assert.match(bottomBarSource, /TASK_PREVIEW_HIDE_REQUEST_EVENT/);
  assert.match(bottomBarSource, /<img class="task-icon" src=\{iconSrc\(taskWindow\.iconUrl\)\} alt="" draggable="false"/);
  // The shipped ticker preserves taskWindowLabel inside the same label host;
  // rendered motion/clipping coverage is in components/overflow-ticker.test.ts.
  assert.match(bottomBarSource, /import OverflowTicker from '\.\/OverflowTicker\.svelte'/);
  assert.match(bottomBarSource, /<span class="task-label"><OverflowTicker text=\{taskWindowLabel\(taskWindow\)\} \/><\/span>/);
  assert.match(bottomBarSource, /querySelectorAll<HTMLButtonElement>\('\.task-button'\)/);
  assert.match(bottomBarSource, /event\.currentTarget as HTMLButtonElement \| null/);
  assert.match(bottomBarSource, /showProcessManager\(\{ anchorLeft: rect\.left, anchorWidth: rect\.width, focusPid, toggle: focusPid === null \}\)/);

  assert.doesNotMatch(bottomBarSource, /<button[\s\S]*class="launcher-button"/);
  assert.doesNotMatch(bottomBarSource, /<button[\s\S]*class="task-button"/);
  assert.doesNotMatch(bottomBarSource, /<button[\s\S]*class="process-manager-button"/);
});
