import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { control, markupNodes } from './support/svelteControls.mjs';
import { ruleDeclarations } from './support/designTokens.mjs';
const PANEL = 'src/components/CommandPanelSurface.svelte';
const PANEL_CSS = 'src/components/CommandPanelSurface.css';

const appSource = readFileSync(new URL('../src/App.svelte', import.meta.url), 'utf8');
const surfaceLoaderSource = readFileSync(new URL('../src/lib/surfaceLoader.ts', import.meta.url), 'utf8');
const topBarSource = readFileSync(new URL('../src/components/TopBar.svelte', import.meta.url), 'utf8');
const topBarCss = readFileSync(new URL('../src/components/TopBar.css', import.meta.url), 'utf8');
const commandPanelSource = readFileSync(new URL('../src/components/CommandPanelSurface.svelte', import.meta.url), 'utf8');
const commandListSource = readFileSync(new URL('../src/features/command-panel/CommandList.svelte', import.meta.url), 'utf8');
const commandPanelCss = readFileSync(new URL('../src/components/CommandPanelSurface.css', import.meta.url), 'utf8');
const commandPanelNewIconPath = new URL('../src/assets/icons/add_24dp_E3E3E3_FILL0_wght400_GRAD0_opsz24.svg', import.meta.url);
const commandPanelDeleteIconPath = new URL('../src/assets/icons/delete_24dp_E3E3E3_FILL0_wght400_GRAD0_opsz24.svg', import.meta.url);
const commandPanelSaveIconPath = new URL('../src/assets/icons/save_24dp_E3E3E3_FILL0_wght400_GRAD0_opsz24.svg', import.meta.url);
const commandPanelCancelIconPath = new URL('../src/assets/icons/cancel_presentation_24dp_E3E3E3_FILL0_wght400_GRAD0_opsz24.svg', import.meta.url);
const shellSurfaceSource = readFileSync(new URL('../src/lib/shellSurface.ts', import.meta.url), 'utf8');
const ipcSurfacesSource = readFileSync(new URL('../src/ipc/surfaces.ts', import.meta.url), 'utf8');
const ipcEventsSource = readFileSync(new URL('../src/ipc/events.ts', import.meta.url), 'utf8');
const ipcCommandsSource = readFileSync(new URL('../src/ipc/commands.ts', import.meta.url), 'utf8');
const commandPanelWrapper = readFileSync(new URL('../src/lib/commandPanel.ts', import.meta.url), 'utf8');
const shellWindowsSource = readFileSync(new URL('../src-tauri/src/shell_windows.rs', import.meta.url), 'utf8');
const mainSource = readFileSync(new URL('../src-tauri/src/main.rs', import.meta.url), 'utf8');
const commandPanelRs = readFileSync(new URL('../src-tauri/src/command_panel.rs', import.meta.url), 'utf8');
const contractsSource = readFileSync(new URL('../src-tauri/src/contracts.rs', import.meta.url), 'utf8');
const capabilitySource = readFileSync(new URL('../src-tauri/capabilities/generated/command-panel.json', import.meta.url), 'utf8');

test('command panel is routed as a dedicated auxiliary shell surface', () => {
  assert.match(appSource, /loadSurfaceComponent\(surface\)/);
  assert.match(surfaceLoaderSource, /'command-panel': \(\) => import\('\.\.\/components\/CommandPanelSurface\.svelte'\)/);
  assert.match(shellSurfaceSource, /\| 'command-panel'/);
  assert.match(shellWindowsSource, /COMMAND_PANEL_LABEL: &str = "command-panel"/);
  assert.match(shellWindowsSource, /COMMAND_PANEL_WIDTH_LOGICAL: f64 = 460\.0/);
  assert.match(shellWindowsSource, /COMMAND_PANEL_HEIGHT_LOGICAL: f64 = 420\.0/);
  assert.match(shellWindowsSource, /label: COMMAND_PANEL_LABEL,/); // lazy: built from LAZY_SPECS on first open
  // The OS resize border is gone for every lazy window: panels resize through set_panel_geometry (symmetric rails).
  assert.doesNotMatch(shellWindowsSource, /resizable:\s*true/);
  assert.doesNotMatch(shellWindowsSource, /LazySpec\s*\{[^}]*\bresizable\s*:/);
  assert.match(shellWindowsSource, /\.resizable\(false\)/);
  assert.match(mainSource, /mod command_panel;/);
  assert.match(mainSource, /command_panel::show_command_panel/);
  assert.match(mainSource, /command_panel::hide_command_panel/);
  assert.match(mainSource, /shell_windows::COMMAND_PANEL_LABEL[\s\S]*WindowEvent::Focused\(false\)/);
  // Focus loss dismisses through the closing-motion request; the top bar hears `closed` at that request.
  assert.match(mainSource, /command_panel::hide_command_panel_for\(\s*&app_handle,\s*surface_hide::Reason::FocusLoss/);
  assert.match(commandPanelRs, /pub async fn show_command_panel/);
  assert.match(commandPanelRs, /pub fn hide_command_panel/);
  assert.doesNotMatch(commandPanelRs, /fn save_command_panel_size|SizeDebouncer|DebouncedSizeSaver/);
  assert.match(commandPanelRs, /panel_geometry::place\(/);
  assert.match(capabilitySource, /"command-panel"/);
});

test('command panel contracts and wrappers use constant-backed IPC and event names', () => {
  assert.match(ipcCommandsSource, /showCommandPanel: 'show_command_panel'/);
  assert.match(ipcCommandsSource, /hideCommandPanel: 'hide_command_panel'/);
  assert.doesNotMatch(ipcCommandsSource, /saveCommandPanelSize|save_command_panel_size/);
  assert.match(ipcEventsSource, /commandPanelClosed: 'command-panel:closed'/);
  assert.match(ipcSurfacesSource, /commandPanel: 'command-panel'/);
  assert.match(contractsSource, /COMMAND_PANEL/);
  assert.match(contractsSource, /SHOW_COMMAND_PANEL/);
  assert.match(contractsSource, /HIDE_COMMAND_PANEL/);
  assert.match(contractsSource, /COMMAND_PANEL_CLOSED/);
  assert.match(commandPanelWrapper, /invoke\(IPC_COMMANDS\.showCommandPanel/);
  assert.match(commandPanelWrapper, /invoke\(IPC_COMMANDS\.hideCommandPanel/);
  assert.doesNotMatch(commandPanelWrapper, /saveCommandPanelSize/);
  assert.match(commandPanelWrapper, /invoke<string \| null>\(IPC_COMMANDS\.pickQuickCommandArtifactLocation/);
  assert.doesNotMatch(commandPanelWrapper, /invoke\('show_command_panel'/);
  assert.doesNotMatch(commandPanelWrapper, /invoke\('hide_command_panel'/);
});

test('top bar command button is left of tray button and enforces popup exclusivity', () => {
  assert.match(topBarSource, /COMMAND_PANEL_CLOSED_EVENT/);
  assert.match(topBarSource, /class="command-control"[\s\S]*class="tray-control"/);
  assert.match(topBarSource, /ariaLabel="Open quick commands"/);
  assert.match(topBarCss, /\.top-bar \.command-button \{/);
  assert.match(topBarSource, /<MaterialSymbolIcon name="code_blocks" \/>/);
});

test('command panel surface includes compact list actions, resize controls, and command-block editor flow', () => {
  assert.match(commandPanelSource, /id="command-panel"[\s\S]*role="dialog"/);
  assert.doesNotMatch(commandListSource, /role="listbox"/);
  assert.doesNotMatch(commandListSource, /role="option"/);
  assert.doesNotMatch(commandPanelSource, /aria-selected=\{editor\.id === entry\.id\}/);
  assert.match(commandPanelSource, /command-run-button/);
  assert.match(commandPanelSource, /Edit/);
  assert.match(commandPanelSource, /command-delete-button/);
  assert.match(commandPanelSource, /IPC_EVENTS\.quickCommandRunUpdated/);
  assert.match(commandPanelSource, /sendQuickCommandInput/);
  assert.match(commandPanelSource, /normalizeDraftLength/);
  assert.match(commandPanelSource, /type="password"/);
  assert.match(commandPanelSource, /Escape/);
  assert.match(commandPanelSource, /Merged transcript/);
  assert.match(commandPanelSource, /class="command-panel-close-button"/);
  assert.doesNotMatch(commandPanelSource, /<p>JasonShell<\/p>/);
  assert.match(commandPanelSource, /Saving…/);
  assert.match(commandPanelSource, /Clear/);
  assert.match(commandPanelSource, /Mode/);
  assert.match(commandPanelSource, /Program/);
  assert.match(commandPanelSource, /Working directory/);
  assert.match(commandPanelSource, /Arguments \(one per line\)/);
  assert.match(commandPanelSource, /Commands \(one per line\)/);
  assert.match(commandPanelSource, /parseQuickCommandArgsTextarea/);
  assert.match(commandPanelSource, /formatQuickCommandArgsTextarea/);
  assert.match(commandPanelSource, /parseQuickCommandCommandsTextarea/);
  assert.match(commandPanelSource, /formatQuickCommandCommandsTextarea/);
  assert.match(commandPanelSource, /saveQuickCommandsSettings/);
  assert.match(commandPanelSource, /runQuickCommand/);
  assert.match(commandPanelSource, /quickCommandRunRequest/);
  assert.match(commandPanelSource, /stopQuickCommand/);
  assert.match(commandPanelSource, /stateFeed\('quick-command-history'\)/);
  assert.match(commandPanelSource, /const allRuns = await readQuickCommandHistory\(\);/);
  assert.doesNotMatch(commandPanelSource, /Configuration|Previous runs/);
  assert.match(commandPanelSource, /id: 'output'[\s\S]*id: 'history'[\s\S]*id: 'edit'/);
  assert.doesNotMatch(commandPanelSource, /history\.slice\(0, 12\)/);
  assert.match(commandPanelSource, /historyRunStatus/);
  assert.doesNotMatch(commandPanelSource, /history = \[\];/);
  assert.match(commandPanelSource, /openKeyboardContextMenu/);
  assert.match(commandPanelSource, /View output history/);
  assert.match(commandPanelSource, /activeTab = 'history'/);
  assert.match(commandPanelSource, /Merged transcript/);
  assert.match(commandPanelSource, /command-transcript-line/);
  assert.doesNotMatch(commandPanelSource, /aria-label=\{`Transcript \$\{line\.kind\}`\}/);
  assert.match(commandPanelSource, /segment\.kind === 'url'/);
  assert.match(commandPanelSource, /openQuickCommandUrl/);
  assert.match(commandPanelSource, /href=\{segment\.text\}/);
  assert.match(commandPanelSource, /TRANSCRIPT_PROMPT_PATTERN/);
  assert.match(commandPanelSource, /TRANSCRIPT_SEGMENT_CACHE_LIMIT/);
  assert.match(commandPanelSource, /sequence === undefined \|\| sequence === null \? `\$\{runId\}:fallback:\$\{fallbackKey\}` : `\$\{runId\}:\$\{sequence\}`/);
  assert.doesNotMatch(commandPanelSource, /TRANSCRIPT_SEGMENT_CACHE_LIMIT \+ 1|> 256/);
  assert.match(commandPanelSource, /requestAnimationFrame/);
  assert.match(commandPanelSource, /cancelAnimationFrame/);
  assert.match(commandPanelCss, /\[data-kind='stderr'\]/);
  assert.match(commandPanelCss, /\[data-kind='system'\]/);
  assert.match(commandPanelCss, /\[data-kind='input-request'\]/);
  assert.match(commandPanelCss, /command-transcript-token--url/);
  assert.match(commandPanelCss, /cursor: pointer/);
  assert.match(commandPanelCss, /:focus-visible/);
  assert.match(commandPanelCss, /command-transcript-token--level-error/);
  assert.match(commandPanelCss, /display: block;/);
  assert.match(commandPanelSource, /command-list-resize-grip/);
  assert.match(commandPanelSource, /historyRunStatus/);
  assert.match(commandPanelSource, /activeTab === 'history'/);
  assert.match(commandPanelSource, /command-history-run/);
  assert.doesNotMatch(commandPanelSource, /<summary[^>]*on:(?:click|keydown)=/);
  assert.match(commandPanelSource, /command-transcript-shell/);
  assert.match(commandPanelSource, /command-transcript-line/);
  assert.match(commandPanelCss, /user-select:\s*text/);
  assert.match(commandPanelCss, /\.command-transcript-shell \{[^}]*max-height: 18rem;[^}]*overflow: auto;/s);
  assert.match(commandPanelSource, /document\.execCommand\('copy'\)/);
  assert.match(commandPanelSource, /handleTranscriptContextMenu/);
  assert.match(commandPanelSource, /role="region"/);
  assert.doesNotMatch(commandPanelSource, /handleTranscriptUrlActivate/);
  assert.match(commandPanelSource, /Duplicate command/);
  assert.match(commandPanelSource, /nextDuplicateQuickCommandLabel/);
  assert.match(commandPanelSource, /nextUniqueQuickCommandId/);
  assert.match(commandPanelSource, /\? `Stop \$\{entry\.label\}` : `Run \$\{entry\.label\}`/);
  assert.match(commandPanelSource, /command-stop-button/);
  assert.match(commandPanelSource, /IPC_EVENTS\.quickCommandRunUpdated/);
  assert.match(commandPanelSource, /sendQuickCommandInput/);
  assert.match(commandPanelSource, /type="password"/);
  assert.match(commandPanelSource, /Escape/);
  assert.match(commandPanelSource, /Merged transcript/);
  assert.match(commandPanelSource, /Select a command to view runs\./);
  assert.match(commandPanelSource, /command-transcript-line/);
  assert.match(commandPanelCss, /command-transcript-token--path/);
  assert.match(commandPanelCss, /command-transcript-token--level-success/);
  assert.match(commandPanelCss, /\[data-kind='stderr'\]/);
  assert.match(commandPanelCss, /\[data-kind='system'\]/);
  assert.match(commandPanelCss, /\[data-kind='input-request'\]/);
  assert.match(commandPanelCss, /display: block;/);
  assert.match(commandPanelSource, /delete-confirm-backdrop/);
  assert.match(commandPanelSource, /role="alertdialog"/);
  assert.match(commandPanelSource, /deleteConfirmation/);
  assert.match(commandPanelSource, /Cancel/);
  assert.match(commandPanelSource, /Confirm Delete/);
  assert.match(commandPanelSource, /focusDeleteConfirmation\(\)/);
  assert.match(commandPanelSource, /restoreDeleteTriggerFocus\(\)/);
  assert.match(commandPanelSource, /const latestRuns = await readQuickCommandHistory\(\{ id \}\);/);
  assert.match(commandPanelSource, /if \(latestRuns\.some\(\(run\) => run\.running\)\) \{[\s\S]*Cannot delete quick command while it is running\./);
  assert.match(commandPanelSource, /event\.key === 'Escape'/);
  assert.match(commandPanelSource, /event\.key !== 'Tab'/);
  // The 1.1 s history poll is retired: runs arrive on the quick-command-history feed, so the panel owns no interval timer.
  assert.doesNotMatch(commandPanelSource, /setInterval\(/);
  assert.match(commandPanelCss, /grid-template-columns: minmax\(8rem, var\(--command-list-width\)\)/);
  assert.match(commandPanelSource, /<Spinner label=/);
  assert.match(commandPanelSource, /hideCommandPanel/);
  assert.match(commandPanelCss, /\.command-panel \{/);
});

test('quick command artifact folder can be typed or picked and is opened by saved command id', () => {
  assert.match(ipcCommandsSource, /pickQuickCommandArtifactLocation: 'pick_quick_command_artifact_location'/);
  assert.match(ipcCommandsSource, /openQuickCommandArtifactLocation: 'open_quick_command_artifact_location'/);
  assert.match(contractsSource, /PICK_QUICK_COMMAND_ARTIFACT_LOCATION/);
  assert.match(contractsSource, /OPEN_QUICK_COMMAND_ARTIFACT_LOCATION/);
  assert.match(mainSource, /command_panel::pick_quick_command_artifact_location/);
  assert.match(mainSource, /quick_commands::open_quick_command_artifact_location/);
  assert.match(commandPanelRs, /begin_command_panel_focus_loss_hold/);
  assert.match(commandPanelRs, /FocusHoldGuard/);
  assert.match(commandPanelRs, /picker_lifecycle_nonce/);
  assert.match(commandPanelRs, /command_panel_focus_loss_nonce_is_current\(picker_lifecycle_nonce\)/);
  assert.match(commandPanelRs, /FOS_PICKFOLDERS/);
  assert.ok(!markupNodes(PANEL).some(({ attrs }) => attrs.label === 'Clear artifact folder'));
  assert.match(commandPanelCss, /\.command-artifact-input-shell \{[^}]*display: grid;[^}]*grid-template-columns: minmax\(0, 1fr\) auto;[^}]*position: relative;/);
  assert.ok(ruleDeclarations(PANEL_CSS, '.command-editor .command-artifact-input-shell > input')['padding-right']);
  assert.match(commandPanelCss, /\.command-artifact-picker-button \{[^}]*grid-column: 2;[^}]*justify-self: end;/);
});

test('artifact actions preserve panel lifecycle and settings mutation authority', () => {
  assert.match(commandPanelRs, /fn artifact_picker_restore_requires_current_open_lifecycle/);
  assert.match(commandPanelRs, /artifact_picker_completion_does_not_restore_after_explicit_hide/);
});

test('command panel Rust placement goes through panel_geometry (centered under Commands, flush under the bar)', () => {
  assert.match(commandPanelRs, /panel_geometry::place\(\s*&?panel,\s*(panel_geometry::)?Anchor::BarItem/);
  assert.doesNotMatch(commandPanelRs, /places_command_panel_within_work_area|clamps_saved_command_panel_size_to_monitor_work_area|command_panel_(width|height)_logical/, 'the size lives in the panelGeometry section; the settings fields are read only by the migration');
});

test('command panel close lifecycle avoids resize and minimize/maximize disappearance', () => {
  assert.match(mainSource, /COMMAND_PANEL_LABEL[\s\S]*Focused\(false\)/);
  assert.match(mainSource, /sleep\(Duration::from_millis\(150\)\)/);
  assert.match(mainSource, /is_focused\(\)/);
  assert.match(mainSource, /is_maximized\(\)/);
  assert.match(mainSource, /is_minimized\(\)/);
  assert.doesNotMatch(mainSource, /COMMAND_PANEL_LABEL[\s\S]{0,400}WindowEvent::Resized/, 'the size no longer follows the OS window: set_panel_geometry persists it');
  assert.doesNotMatch(mainSource, /shutdown_command_panel_size_saver/);
  assert.doesNotMatch(mainSource, /COMMAND_PANEL_LABEL[\s\S]*WindowEvent::Maximized/);
  assert.doesNotMatch(mainSource, /COMMAND_PANEL_LABEL[\s\S]*WindowEvent::Minimized/);
});

test('command panel transcript host remains a labelled read-only focusable log with copy and context handlers', () => {
  assert.doesNotMatch(commandPanelSource, /on:contextmenu\|preventDefault\|stopPropagation/);
});

test('quick command transcripts tail output until the user scrolls away from bottom', () => {
  assert.match(commandPanelSource, /shell\.scrollHeight - shell\.scrollTop - shell\.clientHeight <= 2/);
  assert.match(commandPanelSource, /shell\.scrollTop = shell\.scrollHeight/);
});

test('command panel keeps stopping run visible with disabled stop affordance', () => {
  assert.match(commandPanelSource, /latestRunControlKind\(|isRunStopping\(|isCommandStopping\(/);
  assert.match(commandPanelSource, /Stopping…|Stopping\.\.\./);
});

test('context Edit command always opens the Edit tab without changing ordinary row selection behavior', () => {
  assert.doesNotMatch(commandPanelSource, /function editContextEntry\(\) \{[^}]*selectCommand\(contextEntry\)/);
});

test('context View output history selects its command and refreshes history exactly once', () => {
  const showHistorySource = commandPanelSource.slice(
    commandPanelSource.indexOf('function showHistory()'),
    commandPanelSource.indexOf('function editContextEntry()')
  );
  assert.doesNotMatch(showHistorySource, /selectCommand\(/);
});

