// The same source expansions `npm run test:node` preloads, so a direct `node --test` run of this
// file reads generated and split-up sources too (a second load of a preloaded module is a no-op).
import './helpers/expandMainRs.mjs';
import './helpers/expandSurfaces.mjs';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { shouldAnimateTerminalCommand } from '../dist-tests/features/top-bar/topBarUxState.js';
import {
  MATERIAL_SYMBOL_ICON_NAMES,
  MATERIAL_SYMBOL_ICON_PATHS
} from '../dist-tests/components/icons/materialSymbolIcons.js';

const read = (path) => readFileSync(new URL(`../${path}`, import.meta.url), 'utf8');

const app = read('src/App.svelte');
const surfaceLoader = read('src/lib/surfaceLoader.ts');
const topBar = read('src/components/TopBar.svelte');
const topBarControls = read('src/components/TopBarControls.svelte');
const topBarCss = read('src/components/TopBar.css');
const materialSymbolIcon = read('src/components/icons/MaterialSymbolIcon.svelte');
const materialSymbolIcons = read('src/components/icons/materialSymbolIcons.ts');
const stackPopup = read('src/components/StackPopupSurface.svelte');
const terminalPanel = read('src/components/TerminalPanelSurface.svelte');
const terminalPanelCss = read('src/components/TerminalPanelSurface.css');
const bottomBar = read('src/components/BottomBar.svelte');
const shellSurface = read('src/lib/shellSurface.ts');
const ipcSurfaces = read('src/ipc/surfaces.ts');
const ipcCommands = read('src/ipc/commands.ts');
const terminalApi = read('src/lib/persistentTerminal.ts');
const terminalPanelApi = read('src/lib/terminalPanel.ts');
const terminalPanelBackend = read('src-tauri/src/terminal_panel.rs');
const shellWindows = read('src-tauri/src/shell_windows.rs');
const main = read('src-tauri/src/main.rs');
const contracts = read('src-tauri/src/contracts.rs');
const capability = read('src-tauri/capabilities/generated/terminal-panel.json');

test('persistent terminal is its own shell surface and uses delayed first-open startup', () => {
  assert.match(app, /loadSurfaceComponent\(surface\)/);
  assert.match(surfaceLoader, /'terminal-panel': \(\) => import\('\.\.\/components\/TerminalPanelSurface\.svelte'\)/);
  assert.match(shellSurface, /\| 'terminal-panel'/);
  assert.match(ipcSurfaces, /terminalPanel: 'terminal-panel'/);
  assert.match(shellWindows, /TERMINAL_PANEL_LABEL: &str = "terminal-panel"/);
  assert.match(shellWindows, /label: TERMINAL_PANEL_LABEL,/); // lazy: built from LAZY_SPECS on first open
  assert.match(main, /terminal_panel::show_terminal_panel/);
  assert.match(main, /terminal_panel::hide_terminal_panel/);
  assert.match(main, /stack_popup::start_persistent_terminal/);
  assert.match(main, /stack_popup::attach_stack_terminal_session/);
  assert.match(capability, /"terminal-panel"/);
  assert.match(capability, /allow-list-stack-terminals/);
  assert.match(capability, /allow-rename-stack-terminal/);
  // stop_terminal_panel_sessions has no renderer caller (windows: [] in commands.json): no grant by design.
  assert.doesNotMatch(capability, /allow-stop-terminal-panel-sessions/);
});

test('top bar terminal button sits before quick commands and toggles terminal panel', () => {
  assert.match(ipcCommands, /showTerminalPanel: 'show_terminal_panel'/);
  assert.match(ipcCommands, /hideTerminalPanel: 'hide_terminal_panel'/);
  assert.match(terminalPanelApi, /showTerminalPanel/);
  assert.match(terminalPanelApi, /hideTerminalPanel/);
  assert.match(topBar, /class="terminal-control"[\s\S]*class="command-control"/);
  assert.match(topBar, /TOP_BAR_TERMINAL_ACTIVITY_EVENT = EVENTS\.terminalPanelActivity/);
  assert.match(topBar, /terminalCompletionPending = false;/);
  assert.match(topBar, /<MaterialSymbolIcon name="terminal" \/>/);
  assert.match(topBar, /<MaterialSymbolIcon name="code_blocks" \/>/);
  assert.match(topBarCss, /\.top-bar \.terminal-button/);
  assert.match(topBarCss, /\.top-bar \.terminal-button\.terminal-complete/);
  assert.match(terminalPanel, /shouldAnimateTerminalCommand\(commandText\)/);
  assert.doesNotMatch(terminalPanel, /listen<TerminalOutputPayload>\('stack-terminal:output'[\s\S]{0,180}emitTo\(TOP_BAR_EVENT_TARGET, TOP_BAR_TERMINAL_ACTIVITY_EVENT/);
  assert.match(terminalPanelBackend, /TERMINAL_PANEL_OPEN_EVENT: &str = "terminal-panel:open"/);
  assert.match(terminalPanelBackend, /emit_to\(TERMINAL_PANEL_LABEL, TERMINAL_PANEL_OPEN_EVENT/);
});

test('terminal top bar icon keeps completion state without prompt glyph text', () => {
  assert.match(topBar, /terminalCompletionPending \? ' terminal-complete' : ''/);
  assert.match(topBar, /<MaterialSymbolIcon name="terminal" \/>/);
  assert.doesNotMatch(topBar, /terminalActivityGlyph|terminalCompletionGlyph|terminal-glyph/);
  assert.match(topBarCss, /\.top-bar \.terminal-button\.terminal-complete \{[\s\S]*color: var\(--js-topbar-complete\);/);
});

test('terminal top bar animation is reserved for important submitted commands', () => {
  assert.equal(shouldAnimateTerminalCommand('ls'), false);
  assert.equal(shouldAnimateTerminalCommand('cat package.json'), false);
  assert.equal(shouldAnimateTerminalCommand('echo codex'), false);
  assert.equal(shouldAnimateTerminalCommand('mvn test'), true);
  assert.equal(shouldAnimateTerminalCommand('./mvnw clean install'), true);
  assert.equal(shouldAnimateTerminalCommand('codex'), true);
  assert.equal(shouldAnimateTerminalCommand('npx codex --prompt "review"'), true);
  assert.equal(shouldAnimateTerminalCommand('pi ask'), true);
});

test('Stack Browser no longer owns the visible terminal panel xterm internals', () => {
  assert.doesNotMatch(stackPopup, /class="stack-view-toggle"/);
  assert.doesNotMatch(stackPopup, /CLI<\/MeltActionButton>/);
  assert.doesNotMatch(stackPopup, /from '@xterm\/xterm'/);
  assert.doesNotMatch(stackPopup, /from '@xterm\/addon-fit'/);
});

test('terminal panel owns xterm, terminal-state notices, and poll fallback', () => {
  const nativeHook = readFileSync(new URL('../src-tauri/src/windows_key_hook.rs', import.meta.url), 'utf8');
  const topBar = readFileSync(new URL('../src/components/TopBar.svelte', import.meta.url), 'utf8');
  assert.match(nativeHook, /crate::contracts::events::TERMINAL_TOGGLE_PANEL/);
  assert.doesNotMatch(terminalPanel, /isAltBackquoteHotkey\(event\)/);
  assert.doesNotMatch(terminalPanel, /<svelte:window on:keydown\|capture/, 'native hotkey must not be intercepted by a competing frontend listener');
  // Rendered terminal-panel-status tests own silent startup/timer and failure visibility.
  assert.match(terminalPanelCss, /\.terminal-panel/);
  assert.match(terminalPanelCss, /\.terminal-panel-output/);
  assert.match(terminalPanelCss, /\.terminal-panel-context-menu/);
  assert.match(terminalPanelCss, /font-feature-settings: "liga" 0, "calt" 0, "tnum" 1;/);
  assert.match(terminalPanelCss, /opacity: 0 !important;/);
  assert.match(terminalPanelCss, /caret-color: transparent !important;/);
  assert.match(terminalPanelCss, /height: 1px !important;/);
  assert.match(terminalPanelCss, /\.terminal-panel-output :global\(\.xterm-rows\)/);
});

test('material symbol icon set keeps official 960-grid paths and equal inline sizing', () => {
  assert.deepEqual(MATERIAL_SYMBOL_ICON_NAMES, [
    'close',
    'settings',
    'search',
    'arrow_back',
    'arrow_forward',
    'refresh',
    'save',
    'file_copy',
    'folder_copy',
    'content_cut',
    'crop',
    'content_paste',
    'drive_file_rename',
    'delete',
    'create_new_folder',
    'preview',
    'add_location',
    'folder',
    'terminal',
    'code_blocks',
    'speaker',
    'monitor_heart'
  ]);
  assert.match(materialSymbolIcons, /close:\s*'m256-200-56-56 224-224-224-224 56-56 224 224 224-224 56 56-224 224 224 224-56 56-224-224-224 224Z'/);
  assert.match(materialSymbolIcons, /search:\s*'M784-120 532-372q-30 24-69 38t-83 14q-109 0-184\.5-75\.5T120-580q0-109 75\.5-184\.5T380-840q109 0 184\.5 75\.5T640-580q0 44-14 83t-38 69l252 252-56 56ZM380-400q75 0 127\.5-52\.5T560-580q0-75-52\.5-127\.5T380-760q-75 0-127\.5 52\.5T200-580q0 75 52\.5 127\.5T380-400Z'/);
  assert.equal(MATERIAL_SYMBOL_ICON_PATHS.settings, 'm387.69-100-15.23-121.85q-16.07-5.38-32.96-15.07-16.88-9.7-30.19-20.77L196.46-210l-92.3-160 97.61-73.77q-1.38-8.92-1.96-17.92-.58-9-.58-17.93 0-8.53.58-17.34t1.96-19.27L104.16-590l92.3-159.23 112.46 47.31q14.47-11.46 30.89-20.96t32.27-15.27L387.69-860h184.62l15.23 122.23q18 6.54 32.57 15.27 14.58 8.73 29.43 20.58l114-47.31L855.84-590l-99.15 74.92q2.15 9.69 2.35 18.12.19 8.42.19 16.96 0 8.15-.39 16.58-.38 8.42-2.76 19.27L854.46-370l-92.31 160-112.61-48.08q-14.85 11.85-30.31 20.96-15.46 9.12-31.69 14.89L572.31-100H387.69Zm92.77-260q49.92 0 84.96-35.04 35.04-35.04 35.04-84.96 0-49.92-35.04-84.96Q530.38-600 480.46-600q-50.54 0-85.27 35.04T360.46-480q0 49.92 34.73 84.96Q429.92-360 480.46-360Z');
  assert.equal(MATERIAL_SYMBOL_ICON_PATHS.folder, 'M172.31-180Q142-180 121-201q-21-21-21-51.31v-455.38Q100-738 121-759q21-21 51.31-21h219.61l80 80h315.77Q818-700 839-679q21 21 21 51.31v375.38Q860-222 839-201q-21 21-51.31 21H172.31Z');
  assert.equal(MATERIAL_SYMBOL_ICON_PATHS.code_blocks, 'm384-336 56-57-87-87 87-87-56-57-144 144 144 144Zm192 0 144-144-144-144-56 57 87 87-87 87 56 57ZM200-120q-33 0-56.5-23.5T120-200v-560q0-33 23.5-56.5T200-840h560q33 0 56.5 23.5T840-760v560q0 33-23.5 56.5T760-120H200Zm0-80h560v-560H200v560Zm0-560v560-560Z');
  assert.equal(MATERIAL_SYMBOL_ICON_PATHS.speaker, 'M667.69-100H292.31q-29.83 0-51.07-21.24Q220-142.48 220-172.31v-615.38q0-29.83 21.24-51.07Q262.48-860 292.31-860h375.38q29.83 0 51.07 21.24Q740-817.52 740-787.69v615.38q0 29.83-21.24 51.07Q697.52-100 667.69-100ZM531.11-628.95q21.2-21.26 21.2-51.12 0-29.85-21.26-51.04-21.26-21.2-51.12-21.2-29.85 0-51.04 21.26-21.2 21.26-21.2 51.12 0 29.85 21.26 51.04 21.26 21.2 51.12 21.2 29.85 0 51.04-21.26ZM585.5-254.5q43.73-43.73 43.73-105.5T585.5-465.5q-43.73-43.73-105.5-43.73T374.5-465.5q-43.73 43.73-43.73 105.5t43.73 105.5q43.73 43.73 105.5 43.73t105.5-43.73Zm-168.54-42.49q-26.19-26.22-26.19-63.04t26.22-63.01q26.22-26.19 63.04-26.19t63.01 26.22q26.19 26.22 26.19 63.04t-26.22 63.01q-26.22 26.19-63.04 26.19t-63.01-26.22Z');
  assert.match(materialSymbolIcons, /terminal: 'M480-160v-80h320v80H480ZM220-320l-56-56 183-184-183-184 56-56 240 240-240 240Z'/);
  assert.match(materialSymbolIcons, /monitor_heart: 'M80-600v-120q0-33 23\.5-56\.5T160-800h640q33 0 56\.5 23\.5T880-720v120h-80v-120H160v120H80Zm80 440q-33 0-56\.5-23\.5T80-240v-120h80v120h640v-120h80v120q0 33-23\.5 56\.5T800-160H160Zm261-125\.5q10-5\.5 15-16\.5l124-248 44 88q5 11 15 16\.5t21 5\.5h240v-80H665l-69-138q-5-11-15-15\.5t-21-4\.5q-11 0-21 4\.5T524-658L400-410l-44-88q-5-11-15-16\.5t-21-5\.5H80v80h215l69 138q5 11 15 16\.5t21 5\.5q11 0 21-5\.5ZM480-480Z'/);
  assert.match(terminalPanel, /<MaterialSymbolIcon name="close" \/>/);
  assert.match(materialSymbolIcon, /viewBox="0 -960 960 960"/);
  assert.match(materialSymbolIcon, /fill="currentColor"/);
  assert.match(materialSymbolIcon, /display: inline-block;/);
  assert.match(materialSymbolIcon, /vertical-align: middle;/);
  assert.match(materialSymbolIcon, /width: 1rem;/);
  assert.match(materialSymbolIcon, /height: 1rem;/);
  assert.match(topBar, /<MaterialSymbolIcon name="settings" \/>/);
  assert.match(topBar, /<MaterialSymbolIcon name="folder" \/>/);
  assert.match(topBar, /<MaterialSymbolIcon name="terminal" \/>/);
  assert.match(topBar, /<MaterialSymbolIcon name="code_blocks" \/>/);
  assert.match(topBar, /<MaterialSymbolIcon name="speaker" \/>/);
  assert.match(topBarControls, /<MaterialSymbolIcon name="monitor_heart" \/>/);
  assert.match(topBarCss, /\.top-bar \.terminal-button\.terminal-complete \{[\s\S]*color: var\(--js-topbar-complete\);/);
});

test('terminal tabs are backend-session authoritative and are not capped at four', () => {
  const terminalBackend = read('src-tauri/src/stack_popup/terminal.rs');
  assert.doesNotMatch(terminalBackend, /MAX_STACK_TERMINAL_SESSIONS\b|limited to \{MAX_STACK_TERMINAL_SESSIONS\}|can_start_session/);
});

test('terminal tab plus creates whole-page tabs while split right and down are separate toolbar buttons', () => {
  assert.match(terminalPanelCss, /\.terminal-session-tabs \.terminal-tab-new/);
});

test('terminal recursive split panes keep a source-contract tree and pane focus does not collapse layout', () => {
  assert.match(terminalPanelCss, /\.terminal-pane-split\[data-split-direction="right"\][\s\S]*flex-direction:\s*row;/);
  assert.match(terminalPanelCss, /\.terminal-pane-split\[data-split-direction="down"\][\s\S]*flex-direction:\s*column;/);
});

test('terminal tabs are horizontal rounded tabs and the header does not squeeze them (concept 06)', () => {
  assert.match(terminalPanelCss, /\.terminal-panel-header \{(?![^}]*grid-template-columns:[^;]*max-content)[^}]*display:\s*grid;/);

  assert.doesNotMatch(terminalPanelCss, /\.terminal-panel-header \{[^}]*flex-wrap:\s*wrap\b/);
  assert.doesNotMatch(terminalPanel, /class="terminal-panel-title"/);
  assert.doesNotMatch(terminalPanelCss, /\.terminal-panel-header div \{/);
  assert.doesNotMatch(terminalPanelCss, /\.terminal-panel-title \{/);
  assert.match(terminalPanelCss, /\.terminal-session-tabs \{[^}]*display:\s*flex;[^}]*flex-direction:\s*row;[^}]*flex-wrap:\s*nowrap;[^}]*justify-self:\s*stretch;[^}]*overflow-x:\s*auto;[^}]*width:\s*100%;/);
  assert.doesNotMatch(terminalPanelCss, /\.terminal-session-tabs \{[^}]*flex-wrap:\s*wrap\b/);
  assert.match(terminalPanelCss, /\.terminal-toolbar \{[^}]*flex-wrap:\s*nowrap;/);
  // Narrow: the Open cwd in text label collapses (icon + caret remain; aria-label is asserted in the component suite).
  assert.match(terminalPanelCss, /@media \(max-width: \d+px\) \{[\s\S]*?\.terminal-open-cwd-label \{[^}]*display:\s*none;/);

  assert.match(terminalPanelCss, /\.terminal-tab-shell \{[^}]*border-radius:\s*(?!0[;\s])/);

  assert.doesNotMatch(terminalPanelCss, /\.terminal-tab-shell \{[\s\S]{0,260}border-radius:\s*999px/);
});

test('terminal tab close lives in the header and replaces the status dot on hover', () => {
  assert.match(terminalPanel, /class="terminal-tab-shell"[\s\S]*role="presentation"/);
  assert.match(terminalPanel, /class="terminal-tab-status"[\s\S]*terminalSession\.running \? '●' : '○'/);
  assert.match(terminalPanel, /class="terminal-tab-close"[\s\S]*aria-label=\{`Close terminal session/);
  // Per-pane close lives in each pane chrome (not in the tab header) and is distinct from the tab close.
  const terminalPaneSource = read('src/features/terminal/TerminalPane.svelte');
  assert.match(terminalPaneSource, /class="terminal-pane-close"[\s\S]*aria-label=\{`Close terminal pane/);
  assert.match(terminalPanelCss, /\.terminal-tab-shell:hover \.terminal-tab-status[\s\S]*display:\s*none;/);
  assert.match(terminalPanelCss, /\.terminal-tab-shell:hover \.terminal-tab-close[\s\S]*display:\s*flex;/);
  assert.match(terminalPanelCss, /\.terminal-pane-chrome \{[\s\S]*grid-template-rows/);
  assert.match(`${terminalPanelCss}
${read('src/features/terminal/TerminalPane.svelte')}`, /\.terminal-pane-close/);
});

test('phase 7 terminal panel owns real per-pane xterm runtimes and split resize', () => {
  assert.match(terminalPanelCss, /\.terminal-pane-tree,/);
  assert.match(terminalPanelCss, /\.terminal-pane-split/);
  assert.match(terminalPanelCss, /\.terminal-pane\.focused/);
  assert.match(terminalPanelCss, /box-sizing:\s*border-box;/);
  assert.match(terminalPanelCss, /overflow:\s*hidden;/);
  // xterm's screen-reader tree is visually hidden (VIS-14b), never display:none, so it stays in the accessibility tree.
  assert.doesNotMatch(terminalPanelCss, /\.xterm-accessibility-tree[^{]*\{[^}]*display:\s*none/);
});

test('persistent terminal output is routed to the terminal panel window', () => {
  const terminalBackend = read('src-tauri/src/stack_popup/terminal.rs');
  const stackPopupBackend = read('src-tauri/src/stack_popup.rs');
  assert.match(terminalBackend, /target_label: Option<String>/);
  assert.match(terminalBackend, /terminal_event_target_label/);
  assert.match(terminalBackend, /shell_windows::TERMINAL_PANEL_LABEL/);
  // Output is a per-session Channel bound by `attach_stack_terminal_session`, authorized against the session's target.
  assert.match(terminalBackend, /crate::contracts::commands::ATTACH_STACK_TERMINAL_SESSION/);
  assert.match(stackPopupBackend, /target_label: Some\(crate::shell_windows::TERMINAL_PANEL_LABEL\.to_string\(\)\)/);
});

test('contracts list terminal panel surface and commands', () => {
  assert.match(contracts, /TERMINAL_PANEL: &str = "terminal-panel"/);
  assert.match(contracts, /TERMINAL_PANEL_OPEN: &str = "terminal-panel:open"/);
  assert.match(contracts, /SHOW_TERMINAL_PANEL/);
  assert.match(contracts, /HIDE_TERMINAL_PANEL/);
  assert.match(contracts, /START_PERSISTENT_TERMINAL/);
});
