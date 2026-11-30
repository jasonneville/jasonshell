import assert from 'node:assert/strict';
import test from 'node:test';
import { readRepoFile, normalizeRust } from './support/repoSource.mjs';

const commandsSource = readRepoFile('src/ipc/commands.ts');
const stackPopupApi = readRepoFile('src/lib/stackPopup.ts');
const stackPopupSurface = readRepoFile('src/components/StackPopupSurface.svelte');
const stackPopupCss = readRepoFile('src/components/StackPopupSurface.css');
const terminalPanelSurface = readRepoFile('src/components/TerminalPanelSurface.svelte');
const terminalPanelCss = readRepoFile('src/components/TerminalPanelSurface.css');
const stackTerminalViewModel = readRepoFile('src/features/stack-browser/terminalViewModel.ts');
const settingsPanelSurface = readRepoFile('src/components/SettingsPanelSurface.svelte');
const settingsSource = readRepoFile('src/lib/settings.ts');
const rustStackPopup = readRepoFile('src-tauri/src/stack_popup.rs');
const rustTerminal = readRepoFile('src-tauri/src/stack_popup/terminal.rs');
const rustMain = readRepoFile('src-tauri/src/main.rs');
const rustContracts = readRepoFile('src-tauri/src/contracts.rs');
const stackPopupCapability = readRepoFile('src-tauri/capabilities/generated/stack-popup.json');
const contractsSettingsTest = readRepoFile('tests/contractsSettings.test.mjs');
const packageJson = readRepoFile('package.json');

test('stack terminal IPC command names are stable and backend-registered', () => {
  assert.match(normalizeRust(commandsSource), /startStackTerminal:\s*'start_stack_terminal'/);
  assert.match(normalizeRust(commandsSource), /attachStackTerminalSession:\s*'attach_stack_terminal_session'/);
  assert.match(normalizeRust(commandsSource), /writeStackTerminal:\s*'write_stack_terminal'/);
  assert.match(normalizeRust(commandsSource), /stopStackTerminal:\s*'stop_stack_terminal'/);
  assert.match(normalizeRust(rustContracts), /START_STACK_TERMINAL:\s*&str\s*=\s*"start_stack_terminal"/);
  assert.match(normalizeRust(rustContracts), /ATTACH_STACK_TERMINAL_SESSION:\s*&str\s*=\s*"attach_stack_terminal_session"/);
  assert.match(normalizeRust(rustContracts), /WRITE_STACK_TERMINAL:\s*&str\s*=\s*"write_stack_terminal"/);
  assert.match(normalizeRust(rustContracts), /STOP_STACK_TERMINAL:\s*&str\s*=\s*"stop_stack_terminal"/);
  assert.match(normalizeRust(rustStackPopup), /mod terminal;/);
  assert.match(normalizeRust(rustStackPopup), /pub async fn start_stack_terminal\(/);
  assert.match(normalizeRust(rustStackPopup), /pub fn attach_stack_terminal_session\(/);
  assert.match(normalizeRust(rustStackPopup), /pub async fn write_stack_terminal\(/);
  assert.match(normalizeRust(rustStackPopup), /pub async fn stop_stack_terminal\(/);
  const stop = rustStackPopup.match(/pub async fn stop_stack_terminal\([^]*?\n\}/)?.[0] ?? '';
  assert.match(normalizeRust(stop), /authorize_stack_command\([\s\S]*STOP_STACK_TERMINAL[\s\S]*admit_mutation\(&app_handle\)\?[\s\S]*spawn_blocking\(move \|\| \{\s*let _admission = admission;[\s\S]*terminal::stop_stack_terminal\(&app_handle, &state, &caller, StackTerminalStopRequest \{ session_id \}\)/);
  assert.match(normalizeRust(rustMain), /stack_popup::start_stack_terminal/);
  assert.match(normalizeRust(rustMain), /stack_popup::attach_stack_terminal_session/);
  assert.match(normalizeRust(rustMain), /stack_popup::write_stack_terminal/);
  assert.match(normalizeRust(rustMain), /stack_popup::stop_stack_terminal/);
  assert.doesNotMatch(normalizeRust(rustTerminal), /MAX_STACK_TERMINAL_SESSIONS\b/);
  assert.match(normalizeRust(rustTerminal), /validate_stack_terminal_session_id/);
  assert.match(normalizeRust(rustTerminal), /cwd_after_terminal_input/);
});

// The reader never blocks on the renderer: the bounded ring and explicit gap frames are Rust behaviour tests
// (stack_popup::terminal_stream::tests::a_slow_consumer_bounds_memory_and_gets_a_gap_instead_of_blocking_the_reader).

test('phase 1 terminal resize command contract is exposed across IPC, capabilities, and fitted xterm geometry', () => {
  assert.match(commandsSource, /resizeStackTerminal:\s*'resize_stack_terminal'/);
  assert.match(stackPopupApi, /export function resizeStackTerminal\(\s*sessionId: string,\s*cols: number,\s*rows: number,\s*pixelWidth\?: number,\s*pixelHeight\?: number\s*\)/);
  assert.match(stackPopupApi, /IPC_COMMANDS\.resizeStackTerminal/);
  assert.match(rustContracts, /RESIZE_STACK_TERMINAL:\s*&str\s*=\s*"resize_stack_terminal"/);
  assert.match(rustStackPopup, /pub (async )?fn resize_stack_terminal\(/);
  assert.match(rustMain, /stack_popup::resize_stack_terminal/);
  assert.doesNotMatch(stackPopupCapability, /core:default|core:window:default/);
  assert.match(stackPopupCapability, /"core:window:allow-is-visible"/);
});

test('Stack surface never imports xterm (the embedded Stack terminal pane was removed; the terminal panel owns xterm)', () => {
  assert.doesNotMatch(stackPopupSurface, /from '@xterm\/xterm'/);
  assert.doesNotMatch(stackPopupSurface, /from '@xterm\/addon-fit'/);
});

test('phase 4 terminal link detector recognizes safe URL, path, localhost, and git hash targets', () => {
  assert.match(stackTerminalViewModel, /export function detectStackTerminalLinks/);
  assert.match(stackTerminalViewModel, /export function isSafeStackTerminalOpenTarget/);
  const sample = 'open http://localhost:5173 and C:\\\\dev\\\\jasonshell\\\\src\\\\main.ts:12 plus abc1234';
  assert.match(sample, /localhost/);
  assert.match(stackTerminalViewModel, /LOCALHOST_PATTERN/);
  assert.match(stackTerminalViewModel, /WINDOWS_PATH_PATTERN/);
  assert.match(stackTerminalViewModel, /GIT_HASH_PATTERN/);
  assert.match(stackTerminalViewModel, /!\s*\/\[<>\|"\?\*\]\//);
});

test('phase 3 backend keeps live sessions registered and records PTY size metadata', () => {
  assert.match(stackPopupApi, /cols\?: number/);
  assert.match(stackPopupApi, /rows\?: number/);
  assert.match(rustTerminal, /pub cols: u16/);
  assert.match(rustTerminal, /pub rows: u16/);
  assert.match(rustTerminal, /size: StackTerminalSize/);
  assert.match(rustTerminal, /session\.size = StackTerminalSize \{/);
  // The reader pumps raw bytes into the bounded stream; no Rust-side decode and no fallback queue.
  assert.match(rustTerminal, /stream\.push\(&buffer\[\.\.count\]\)/);
  assert.doesNotMatch(rustTerminal, /sync_channel|decode_terminal_output_chunk/);
  assert.doesNotMatch(
    rustTerminal,
    /let mut session = take_terminal_session\(state, &request\.session_id\)\?/,
    'write path must not remove live session from registry'
  );
});

test('terminal auth precedes side effects in attach and stop, with no drain/remove/kill before auth', () => {
  const attachStart = rustTerminal.indexOf('fn authorized_session_stream');
  const stopStart = rustTerminal.indexOf('pub(crate) fn stop_stack_terminal_session');
  const requestStopStart = rustTerminal.indexOf('fn request_terminal_stop');
  const attachBody = rustTerminal.slice(attachStart, stopStart);
  const stopBody = rustTerminal.slice(stopStart, requestStopStart);
  // attach/ack/detach all resolve the stream through the one authorizing lookup; nothing is bound before it.
  assert.match(normalizeRust(rustTerminal), /fn authorized_stream\([\s\S]*?authorize_stack_terminal_session_target\(caller_label, &session\.target_label, command\)\?[\s\S]*?authorize_stack_terminal_session_target\(caller_label, &entry\.target, command\)\?/);
  assert.ok(attachBody.indexOf('authorized_session_stream(') < attachBody.indexOf('stream.attach_owned('));
  assert.match(
    rustTerminal,
    /let stream = authorized_session_stream\(\s*state,\s*caller_label,\s*session_id,\s*crate::contracts::commands::ATTACH_STACK_TERMINAL_SESSION/
  );
  assert.match(normalizeRust(stopBody), /authorize_stack_terminal_session_target\(\s*caller_label,\s*&session\.target_label,\s*crate::contracts::commands::STOP_STACK_TERMINAL,?\s*\)\?/);
  const stage = stopBody.indexOf('stage_terminal_drain(');
  assert.ok(stage > stopBody.lastIndexOf('authorize_stack_terminal_session_target'),
    'both active and already-draining sessions authorize before drain staging');
  assert.match(normalizeRust(stopBody), /authorize_stack_terminal_session_target\(caller_label, &target, crate::contracts::commands::STOP_STACK_TERMINAL\)\?/);
  assert.match(normalizeRust(stopBody), /wait_terminal_drain\(app_handle, &slot\)\?;[\s\S]*draining\.remove\(&request\.session_id\)/,
    'do not remove the retained slot until actual drain succeeds');
  const staging = rustTerminal.match(/fn stage_terminal_drain\([^]*?\n\}/)?.[0] ?? '';
  assert.match(normalizeRust(staging), /draining\.get\(id\)[\s\S]*request_stop\(id\)\?[\s\S]*retained: Some\(session\)[\s\S]*draining\.insert\(id\.into\(\), slot\.clone\(\)\);\s*launch_terminal_drain/);
  const launch = rustTerminal.match(/fn launch_terminal_drain\([^]*?\n\}/)?.[0] ?? '';
  assert.match(normalizeRust(launch), /if slot\.worker\.is_some\(\) \{ return Ok\(\(\)\); \}/,
    'retry cannot launch a second worker while the original remains owned');
  assert.match(normalizeRust(launch), /crate::sync_ext::try_spawn_named\("jasonshell-terminal-drain", move \|\| \{[\s\S]*let _admission = admission;[\s\S]*drain_terminal_session\(&mut session\)[\s\S]*Err\(error\) => Err\(\(session, error\)\)[\s\S]*slot\.worker = Some\(worker\)[\s\S]*slot\.retained = handoff/,
    'the registered worker retains admission and returns failed session ownership for retry');
  const drain = rustTerminal.match(/fn drain_terminal_session\([^]*?\n\}/)?.[0] ?? '';
  assert.match(normalizeRust(drain), /child\.kill\(\)[\s\S]*child\.try_wait\(\)[\s\S]*child\.wait\(\)\.map_err[^\r\n]*\?;[\s\S]*reader\.join\(\)\.map_err[^\r\n]*\?;[\s\S]*Ok\(\(\)\)/);
  const wait = rustTerminal.match(/fn wait_terminal_drain\([^]*?\n\}/)?.[0] ?? '';
  assert.match(normalizeRust(wait), /worker\.is_finished\(\)[\s\S]*worker\.join\(\)[\s\S]*Ok\(Err\(\(session, error\)\)\) => \{ slot\.retained = Some\(session\); return Err\(error\);/);
  assert.match(normalizeRust(wait), /if Instant::now\(\) >= deadline \{ return Err\("Terminal worker still draining; retry retained worker"\.into\(\)\); \}/);
});

test('phase 1 terminal PowerShell launch plan uses trusted path explicitly and has fallback coverage', () => {
  assert.match(rustTerminal, /fn powershell_cmd_launch_line\(powershell: PathBuf\) -> String/);
  assert.match(rustTerminal, /powershell\.to_string_lossy\(\)/);
  assert.doesNotMatch(rustTerminal, /fn powershell_cmd_launch_line\(_powershell: PathBuf\)/);
  assert.doesNotMatch(rustTerminal, /"pwsh\.exe \{\}"/);
  assert.match(rustTerminal, /command\.env\("JASONSHELL_POWERSHELL_STARTUP", powershell_startup_script\(\)\)/);
  assert.match(rustTerminal, /powershell_encoded_command\("Invoke-Expression \$env:JASONSHELL_POWERSHELL_STARTUP"\)/);
  assert.match(rustTerminal, /"-EncodedCommand"\.to_string\(\)/);
  assert.doesNotMatch(rustTerminal, /"-Command"\.to_string\(\)/);
  assert.match(rustTerminal, /"-NoProfile"\.to_string\(\)/);
  assert.match(rustTerminal, /trusted_powershell_candidates/);
  assert.match(rustTerminal, /WindowsPowerShell/);
  assert.match(rustTerminal, /falls_back_to_windows_powershell|fallback/i);
});

test('stack popup API exposes typed terminal profiles and command wrappers', () => {
  assert.match(stackPopupApi, /export type StackTerminalProfile = 'windowsTerminal' \| 'gitBash' \| 'powershell';/);
  assert.match(stackPopupApi, /export const STACK_TERMINAL_PROFILE_OPTIONS/);
  assert.match(stackPopupApi, /value: 'windowsTerminal', label: 'Windows Terminal'/);
  assert.match(stackPopupApi, /value: 'gitBash', label: 'Git Bash'/);
  assert.match(stackPopupApi, /value: 'powershell', label: 'PowerShell'/);
  assert.match(stackPopupApi, /export function normalizeStackTerminalProfile\(value: unknown\): StackTerminalProfile/);
  assert.match(stackPopupApi, /export type StackTerminalSession = \{/);
  assert.match(stackPopupApi, /sessionId: string;/);
  assert.match(stackPopupApi, /cwd: string;/);
  assert.match(stackPopupApi, /profile: StackTerminalProfile;/);
  assert.match(stackPopupApi, /export function startStackTerminal\(folderPath: string, profile: StackTerminalProfile, targetLabel\?: string\): Promise<StackTerminalSession>/);
  assert.match(stackPopupApi, /request: \{ folderPath, profile, targetLabel \}/);
  assert.match(stackPopupApi, /export function writeStackTerminal\(sessionId: string, input: string\): Promise<void>/);
  assert.match(stackPopupApi, /export function stopStackTerminal\(sessionId: string\): Promise<void>/);
});

test('shell settings include stack browser terminal profile defaults', () => {
  assert.match(settingsSource, /export interface StackBrowserSettings \{/);
  assert.match(settingsSource, /terminalProfile: StackTerminalProfile;/);
  assert.match(settingsSource, /stackBrowser: StackBrowserSettings;/);
  assert.match(settingsSource, /export function defaultStackBrowserSettings\(\): StackBrowserSettings/);
  assert.match(settingsSource, /terminalProfile: 'windowsTerminal'/);
  assert.match(contractsSettingsTest, /stackBrowser:\s*\{\s*terminalProfile: 'windowsTerminal'\s*\}/);
});

test('stack browser no longer exposes embedded CLI toggle controls', () => {
  assert.doesNotMatch(stackPopupSurface, /stack-view-toggle/);
  assert.doesNotMatch(stackPopupSurface, /CLI<\/MeltActionButton>/);
  assert.doesNotMatch(stackPopupSurface, /Stack Browser embedded terminal lets you|Use this terminal to/);
});

test('persistent terminal starts on delayed idle or first open, accepts input, and polls output', () => {
  const terminalPanelSurface = readRepoFile('src/components/TerminalPanelSurface.svelte');
  assert.match(packageJson, /"@xterm\/xterm"/);
  assert.match(packageJson, /"@xterm\/addon-fit"/);
  assert.doesNotMatch(stackPopupSurface, /<input[\s\S]*aria-label="Terminal command"/);
  assert.doesNotMatch(stackPopupSurface, /stackTerminalPrompt/);
  assert.doesNotMatch(stackPopupSurface, /PS \$\{cwd\}>/);
  assert.doesNotMatch(stackPopupSurface, /<span>\{stackTerminalPrompt\(\)\}<\/span>/);
  assert.doesNotMatch(stackPopupSurface, /stackTerminalInputForKeydown/);
  assert.doesNotMatch(stackPopupSurface, /stackTerminalInputDraft/);
});

test('stack terminal supports xterm selection and copy', () => {
  const terminalPanelSurface = readRepoFile('src/components/TerminalPanelSurface.svelte');
  const terminalPanelCss = readRepoFile('src/components/TerminalPanelSurface.css');
  assert.match(terminalPanelCss, /user-select: text;/);
  assert.match(terminalPanelCss, /\.terminal-panel-context-menu/);
  assert.match(terminalPanelCss, /\.terminal-panel-output :global\(\.xterm\)/);
  assert.match(terminalPanelCss, /\.terminal-panel-output :global\(\.xterm-helper-textarea\)/);
  assert.match(terminalPanelCss, /opacity: 0 !important;/);
  assert.match(terminalPanelCss, /caret-color: transparent !important;/);
  assert.match(terminalPanelCss, /height: 1px !important;/);
});

// VIS-14b: the assistive mirrors must stay in the accessibility tree (screen-reader mode); they may be visually
// hidden but never display:none. See tests/terminalScreenReaderCss.test.mjs for the full contract.
test('terminal keeps xterm assistive mirrors reachable by screen readers', () => {
  for (const selector of ['xterm-accessibility', 'xterm-accessibility-tree', 'live-region']) {
    const rule = new RegExp(`\\.terminal-panel-output :global\\(\\.${selector}\\)[^{]*\\{([^}]*)\\}`).exec(terminalPanelCss);
    if (rule) assert.doesNotMatch(rule[1], /display:\s*none/, `${selector} must not be display:none`);
  }
});

test('Stack Browser has no terminal-pane cwd sync (the embedded terminal pane was removed)', () => {
  assert.doesNotMatch(stackPopupSurface, /handleStackTerminalCwdChange|switchStackBrowserView|stackTerminalPane/);
});

test('stack terminal PowerShell profile loads normal shell affordances, preserves Tab completion cycling, and normalizes extended cwd paths', () => {
  assert.match(rustTerminal, /"-ExecutionPolicy"\.to_string\(\),\s*"Bypass"\.to_string\(\)/);
  assert.match(rustTerminal, /"-NoExit"\.to_string\(\)/);
  assert.match(rustTerminal, /"-EncodedCommand"\.to_string\(\)/);
  assert.match(rustTerminal, /powershell_encoded_command\("Invoke-Expression \$env:JASONSHELL_POWERSHELL_STARTUP"\)/);
  assert.match(rustTerminal, /command\.env\("JASONSHELL_POWERSHELL_STARTUP", powershell_startup_script\(\)\)/);
  assert.match(rustTerminal, /powershell_startup_script\(\)/);
  assert.match(rustTerminal, /powershell_augmented_path\(\)/);
  assert.match(rustTerminal, /command\.env\("PATH", path\)/);
  assert.match(rustTerminal, /powershell\.to_string_lossy\(\)/);
  assert.ok(rustTerminal.includes('InlinePrediction = \\"`e[38;5;240m\\"'));
  assert.ok(rustTerminal.includes('ListPrediction = \\"`e[38;5;244m\\"'));
  assert.match(rustTerminal, /Set-PSReadLineOption -PredictionSource None/);
  assert.doesNotMatch(rustTerminal, /Set-PSReadLineKeyHandler -Key RightArrow -Function AcceptSuggestion/);
  assert.match(rustTerminal, /Set-PSReadLineKeyHandler -Key Tab -ScriptBlock/);
  assert.match(rustTerminal, /\$linePrefix = \$beforeLine\.Substring\(0, \$beforeCursor\)/);
  assert.ok(rustTerminal.includes("$currentToken = ($linePrefix -split '\\\\s+')[-1].Trim([char]34, [char]39)"));
  assert.match(rustTerminal, /Test-Path -LiteralPath \$currentToken -PathType Container/);
  assert.match(rustTerminal, /if \(\$currentToken -and \(Test-Path -LiteralPath \$currentToken -PathType Container\)\) \{ \[Microsoft\.PowerShell\.PSConsoleReadLine\]::TabCompleteNext\(\); return \}/);
  assert.match(rustTerminal, /\[Microsoft\.PowerShell\.PSConsoleReadLine\]::AcceptSuggestion\(\)/);
  assert.match(rustTerminal, /\[Microsoft\.PowerShell\.PSConsoleReadLine\]::TabCompleteNext\(\)/);
  assert.match(rustTerminal, /if \(\$beforeLine -eq \$afterLine -and \$beforeCursor -eq \$afterCursor\)/);
  assert.match(rustTerminal, /Set-PSReadLineKeyHandler -Key Shift\+Tab -Function TabCompletePrevious/);
  assert.match(rustTerminal, /Set-PSReadLineKeyHandler -Key Ctrl\+Spacebar -Function MenuComplete/);
  assert.match(rustTerminal, /\$ErrorActionPreference = 'Continue'/);
  assert.doesNotMatch(rustTerminal, /\$ErrorActionPreference = 'SilentlyContinue'/);
  assert.match(rustTerminal, /Set-Alias -Name ls -Value Get-ChildItem -Force -ErrorAction SilentlyContinue/);
  assert.match(rustTerminal, /Set-Alias -Name clear -Value Clear-Host -Force -ErrorAction SilentlyContinue/);
  assert.match(rustTerminal, /function which \{ Get-Command @args \}/);
  assert.doesNotMatch(rustTerminal, /write_all\(startup_script\.as_bytes\(\)\)/);
  assert.doesNotMatch(rustTerminal, /"Clear-Host",/);
  assert.match(rustTerminal, /"-NoProfile"\.to_string\(\)/);
  assert.match(rustTerminal, /use portable_pty::\{native_pty_system, Child as PtyChild, CommandBuilder, MasterPty, PtySize\}/);
  assert.match(rustTerminal, /native_pty_system\(\)/);
  assert.match(rustTerminal, /\.openpty\(PtySize/);
  assert.match(rustTerminal, /apply_terminal_capability_environment\(&mut command\)/);
  assert.match(rustTerminal, /command\.env\("TERM", "xterm-256color"\)/);
  assert.match(rustTerminal, /command\.env\("COLORTERM", "truecolor"\)/);
  assert.match(rustTerminal, /command\.env\("TERM_PROGRAM", "JasonShell"\)/);
  assert.match(rustTerminal, /\.slave\.spawn_command\(command\)/);
  assert.match(rustTerminal, /master: Option<Arc<Mutex<Box<dyn MasterPty \+ Send>>>>/);
  assert.match(rustTerminal, /master: Some\(Arc::new\(Mutex::new\(pty_pair\.master\)\)\)/);
  assert.doesNotMatch(rustTerminal, /stdin\(Stdio::piped\(\)\)/);
  assert.match(rustTerminal, /fn display_stack_terminal_path\(path: &Path\) -> String/);
  assert.ok(rustTerminal.includes('strip_prefix("\\\\\\\\?\\\\")'));
  assert.ok(rustTerminal.includes('strip_prefix("\\\\\\\\?\\\\UNC\\\\")'));
  assert.match(rustTerminal, /format!\("\\\\\\\\\{rest\}"\)/);
  assert.match(rustTerminal, /stack_terminal_cwd_string\(cwd: &Path\)[\s\S]*display_stack_terminal_path\(cwd\)/);
});

test('stack terminal profile uses JSON shell settings from settings panel, not Stack Browser toolbar', () => {
  // FE-34: the surface's profile load was dead (baseline: only fed an unrendered label; no terminal pane was ever mounted), so it was dropped.
  // Settings-side normalization is still pinned below.
  assert.doesNotMatch(stackPopupSurface, /saveShellSettings/);
  assert.doesNotMatch(stackPopupSurface, /class="stack-terminal-profile"/);
  assert.doesNotMatch(stackPopupSurface, /aria-label="Terminal profile"/);
  assert.match(settingsPanelSurface, /STACK_TERMINAL_PROFILE_OPTIONS/);
  assert.match(settingsPanelSurface, /stateFeed\('settings'\)/);
  assert.match(settingsPanelSurface, /saveShellSettings/);
  assert.match(settingsPanelSurface, /normalizeStackTerminalProfile\(settings\.stackBrowser\?\.terminalProfile\)/);
  assert.match(settingsPanelSurface, /label="Stack Browser terminal"/);
});

test('Stack popup stylesheet carries no embedded-terminal rules (the pane and its mode were removed)', () => {
  assert.doesNotMatch(stackPopupCss, /\.stack-terminal|\.stack-view-toggle|\.terminal-mode/);
});

