import assert from 'node:assert/strict';
import { readdirSync, readFileSync } from 'node:fs';
import { test } from 'node:test';
import {
  CURRENT_SETTINGS_VERSION,
  SETTINGS_COMMANDS,
  SETTINGS_SCHEMA,
  assertNoSecretSettingKeys,
  defaultShellSettings
} from '../dist-tests/lib/settings.js';
import { defaultSearchSettings } from '../dist-tests/lib/searchSettings.js';
import {
  createDiagnosticsRingBuffer,
  redactDiagnosticFields,
  redactDiagnosticMessage
} from '../dist-tests/ipc/diagnostics.js';

const commandsSource = readFileSync(new URL('../src/ipc/commands.ts', import.meta.url), 'utf8');
const eventsSource = readFileSync(new URL('../src/ipc/events.ts', import.meta.url), 'utf8');
const surfacesSource = readFileSync(new URL('../src/ipc/surfaces.ts', import.meta.url), 'utf8');
const diagnosticsSource = readFileSync(new URL('../src/ipc/diagnostics.ts', import.meta.url), 'utf8');
const mainSource = readFileSync(new URL('../src-tauri/src/main.rs', import.meta.url), 'utf8');
const rustContractsSource = readFileSync(new URL('../src-tauri/src/contracts.rs', import.meta.url), 'utf8');
const shellWindowsSource = readFileSync(new URL('../src-tauri/src/shell_windows.rs', import.meta.url), 'utf8');
const shellSurfaceSource = readFileSync(new URL('../src/lib/shellSurface.ts', import.meta.url), 'utf8');
const appSource = readFileSync(new URL('../src/App.svelte', import.meta.url), 'utf8');
const surfaceLoaderSource = readFileSync(new URL('../src/lib/surfaceLoader.ts', import.meta.url), 'utf8');
const capabilityDir = new URL('../src-tauri/capabilities/generated/', import.meta.url);
const capabilitySources = Object.fromEntries(
  readdirSync(capabilityDir)
    .filter((name) => name.endsWith('.json'))
    .map((name) => [name, readFileSync(new URL(name, capabilityDir), 'utf8')])
);
const capabilitySource = Object.values(capabilitySources).join('\n');
const tauriConfigSource = readFileSync(new URL('../src-tauri/tauri.conf.json', import.meta.url), 'utf8');
const tauriConfig = JSON.parse(tauriConfigSource);
const wrapperSources = [
  'runtimeMetrics.ts',
  'audio.ts',
  'commandPanel.ts',
  'quickCommands.ts',
  'trayPanel.ts',
  'settingsPanel.ts',
  'shellBarResize.ts',
  'searchPanel.ts',
  'processManager.ts',
  'stackPopup.ts',
  'taskbarLaunchers.ts',
  'taskbarMenus.ts',
  'taskbarPreview.ts',
  'taskbarWindows.ts'
].map((name) => readFileSync(new URL(`../src/lib/${name}`, import.meta.url), 'utf8'));

function uniqueSorted(values) {
  return [...new Set(values)].sort();
}

function regexCaptureAll(source, regex) {
  return uniqueSorted([...source.matchAll(regex)].map((match) => match[1]));
}

function parseShellWindowLabels(source) {
  return regexCaptureAll(source, /pub const [A-Z_]+_LABEL: &str = "([^"]+)"/g);
}

function parseShellSurfaceTypeLabels(source) {
  const typeMatch = source.match(/export type ShellSurface =([\s\S]*?);/);
  assert.ok(typeMatch, 'src/lib/shellSurface.ts must export ShellSurface union');
  return uniqueSorted(regexCaptureAll(typeMatch[1], /\| '([^']+)'/g).filter((label) => label !== 'unknown'));
}

function parseIpcSurfaceLabels(source) {
  const objectMatch = source.match(/export const SHELL_SURFACES = \{([\s\S]*?)\} as const;/);
  assert.ok(objectMatch, 'src/ipc/surfaces.ts must export SHELL_SURFACES');
  return regexCaptureAll(objectMatch[1], /:\s*'([^']+)'/g);
}

function parseAppSurfaceRoutes(source) {
  assert.match(appSource, /loadSurfaceComponent\(surface\)/);
  return regexCaptureAll(source, /'([^']+)': \(\) => import\('\.\.\/components\/[A-Za-z]+\.svelte'\)/g);
}

function parseRustSurfaceContractLabels(source) {
  const moduleMatch = source.match(/pub mod surfaces \{([\s\S]*?)\npub mod commands/);
  assert.ok(moduleMatch, 'src-tauri/src/contracts.rs must define surfaces module before commands module');
  return regexCaptureAll(moduleMatch[1], /pub const [A-Z_]+: &str = "([^"]+)"/g);
}

function parseIpcEventNames(source) {
  const objectMatch = source.match(/export const IPC_EVENTS = \{([\s\S]*?)\} as const;/);
  assert.ok(objectMatch, 'src/ipc/events.ts must export IPC_EVENTS');
  return regexCaptureAll(objectMatch[1], /:\s*'([^']+)'/g);
}

function parseRustEventContractLabels(source) {
  const moduleMatch = source.match(/pub mod events \{([\s\S]*?)\n\}/);
  assert.ok(moduleMatch, 'src-tauri/src/contracts.rs must define events module');
  return regexCaptureAll(moduleMatch[1], /pub const [A-Z_]+: &str = "([^"]+)"/g);
}

function parseCapabilityWindows(sources) {
  const labelsToFiles = new Map();

  for (const [name, source] of Object.entries(sources)) {
    const parsed = JSON.parse(source);
    for (const label of parsed.windows ?? []) {
      labelsToFiles.set(label, [...(labelsToFiles.get(label) ?? []), `src-tauri/capabilities/generated/${name}`]);
    }
  }

  return labelsToFiles;
}

function missingFrom(expected, actual) {
  return expected.filter((label) => !actual.includes(label));
}

function formatMissingSurfaceLabels(entries) {
  return entries
    .filter((entry) => entry.missing.length > 0)
    .map((entry) => `${entry.file}: ${entry.missing.join(', ')}`)
    .join('\n');
}

test('shipped shell window surfaces have matching frontend routes, IPC registry entries, and capability targets', () => {
  const shippedLabels = parseShellWindowLabels(shellWindowsSource);
  const shellSurfaceLabels = parseShellSurfaceTypeLabels(shellSurfaceSource);
  const ipcSurfaceLabels = parseIpcSurfaceLabels(surfacesSource);
  const appRouteLabels = parseAppSurfaceRoutes(surfaceLoaderSource);
  const rustContractLabels = parseRustSurfaceContractLabels(rustContractsSource);
  const capabilityWindows = parseCapabilityWindows(capabilitySources);
  const capabilityLabels = uniqueSorted([...capabilityWindows.keys()]);

  const missingEntries = [
    {
      file: 'src/lib/shellSurface.ts',
      missing: missingFrom(shippedLabels, shellSurfaceLabels)
    },
    {
      file: 'src/ipc/surfaces.ts',
      missing: missingFrom(shippedLabels, ipcSurfaceLabels)
    },
    {
      file: 'src/App.svelte',
      missing: missingFrom(shippedLabels, appRouteLabels)
    },
    {
      file: 'src-tauri/src/contracts.rs',
      missing: missingFrom(shippedLabels, rustContractLabels)
    },
    {
      file: 'src-tauri/capabilities/*.json',
      missing: missingFrom(shippedLabels, capabilityLabels)
    }
  ];
  const missingDetails = formatMissingSurfaceLabels(missingEntries);

  assert.equal(
    missingDetails,
    '',
    `Missing shipped shell surface labels/files:\n${missingDetails}\n\nShipped labels: ${shippedLabels.join(', ')}`
  );

  for (const label of shippedLabels) {
    assert.ok(
      capabilityWindows.get(label)?.length,
      `Missing capability file targeting shipped shell surface label "${label}"`
    );
  }
});

test('surface parity failure output names future missing capability targets', () => {
  assert.equal(
    formatMissingSurfaceLabels([
      {
        file: 'src-tauri/capabilities/*.json',
        missing: missingFrom(['future-panel'], [])
      }
    ]),
    'src-tauri/capabilities/*.json: future-panel'
  );
});

test('dead audio refresh event contract is not exposed without a Rust emitter', () => {
  const audioWrapper = readFileSync(new URL('../src/lib/audio.ts', import.meta.url), 'utf8');
  const audioPanelSource = readFileSync(new URL('../src/components/AudioPanelSurface.svelte', import.meta.url), 'utf8');
  const audioRustSource = readFileSync(new URL('../src-tauri/src/audio_panel.rs', import.meta.url), 'utf8');
  const joinedSource = [eventsSource, audioWrapper, audioPanelSource, audioRustSource].join('\n');

  assert.doesNotMatch(joinedSource, /audio:refresh|AUDIO_REFRESH_EVENT|AudioRefreshPayload/);
});

test('settings wrapper declares versioned schema and stable command names', () => {
  const searchSettings = defaultSearchSettings();

  assert.equal(SETTINGS_SCHEMA, 'jasonshell.settings');
  assert.equal(CURRENT_SETTINGS_VERSION, 1);
  assert.deepEqual(SETTINGS_COMMANDS, {
    save: 'save_shell_settings',
    saveShellBarHeight: 'save_shell_bar_height',
    saveShellBarLock: 'save_shell_bar_lock'
  });
  assert.deepEqual(defaultShellSettings(), {
    schema: 'jasonshell.settings',
    version: 1,
    ui: {
      activeWorkspaceId: null,
      enableDiagnosticsExport: false,
      searchMode: searchSettings.ui.searchMode,
      lockTopBarHeight: true,
      lockBottomBarHeight: true,
      topBarHeightLogical: 23.4,
      bottomBarHeightLogical: 32.4,
      secondaryMonitorBars: false
    },
    search: searchSettings.search,
    workspaces: [],
    taskHistory: [],
    quickCommands: {
      orderVersion: 1,
      entries: [],
      history: [],
      listWidth: 180,
      completionSound: 'droplet'
    },
    stackBrowser: {
      terminalProfile: 'windowsTerminal'
    },
    hotkeys: {
      search: 'Ctrl+Space',
      terminal: 'Alt+Backquote',
      stackBrowser: 'Alt+1',
      speechTranscription: 'Ctrl+D',
      snipping: 'Alt+S',
      processManager: 'Alt+P',
      settings: 'Alt+O',
      quickCommands: 'Alt+Q'
    },
    automation: { allowMutations: false, allowVoiceMutations: false },
    taskbar: { showAllDesktops: false },
    notifications: { doNotDisturb: false, followFocusAssist: true },
    customHotkeys: []
  });
});

test('settings wrapper refuses secret-like keys before persistence', () => {
  assert.doesNotThrow(() => assertNoSecretSettingKeys(defaultShellSettings()));
  assert.doesNotThrow(() =>
    assertNoSecretSettingKeys({
      ...defaultShellSettings(),
      workspaces: [{ id: 'workspace-a', rootPath: 'C:\\dev\\jasonshell' }],
      taskHistory: [{ id: 'task-a', command: 'npm run validate', exitCode: 0 }]
    })
  );
  assert.throws(
    () => assertNoSecretSettingKeys({ integrations: { apiToken: 'abc' } }),
    /Settings must not store secret-like key: integrations\.apiToken/
  );
});

test('frontend diagnostics contract redacts sensitive diagnostic data', () => {
  assert.match(diagnosticsSource, /SECRET_KEY_PATTERN/);
  assert.match(diagnosticsSource, /SECRET_VALUE_PATTERN/);
  assert.match(diagnosticsSource, /createDiagnosticsRingBuffer/);
  assert.match(diagnosticsSource, /\[REDACTED\]/);

  assert.equal(redactDiagnosticMessage('failed Bearer abc.def'), 'failed Bearer [REDACTED]');
  assert.deepEqual(
    redactDiagnosticFields({
      nested: { apiToken: 'abc', text: 'Bearer nested-secret' },
      list: ['Bearer list-secret']
    }),
    {
      nested: { apiToken: '[REDACTED]', text: 'Bearer [REDACTED]' },
      list: ['Bearer [REDACTED]']
    }
  );

  const buffer = createDiagnosticsRingBuffer(1);
  buffer.record({
    level: 'warn',
    source: 'settings',
    message: 'first',
    fields: { safe: true },
    timestampEpochMs: 1
  });
  buffer.record({
    level: 'error',
    source: 'settings',
    message: 'second Bearer abc',
    fields: { password: 'secret' },
    timestampEpochMs: 2
  });
  assert.deepEqual(buffer.export().entries.map((entry) => entry.message), ['second Bearer [REDACTED]']);
  assert.deepEqual(buffer.export().entries[0].fields, { password: '[REDACTED]' });
});

test('backend settings and diagnostics commands are registered with hardened app config', () => {
  for (const command of [
    'settings::load_shell_settings',
    'settings::save_shell_settings',
    'diagnostics::record_diagnostic',
    'diagnostics::export_diagnostics',
    'quick_commands::run_quick_command',
    'command_panel::pick_quick_command_artifact_location',
    'quick_commands::open_quick_command_artifact_location',
    'command_panel::show_command_panel',
    'command_panel::hide_command_panel'
  ]) {
    assert.match(mainSource, new RegExp(command.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')));
  }

  for (const surface of [
    'top-bar',
    'bottom-bar',
    'task-preview',
    'search-panel',
    'stack-popup',
    'process-manager',
    'command-panel',
    'settings-panel',
    'tray-panel',
    'audio-panel',
    'calendar-panel',
    'terminal-panel'
  ]) {
    assert.match(capabilitySource, new RegExp(surface));
  }
  // One generated capability per window (tests/ipcContracts.test.mjs and shell_app_acl.rs own the exact matrix).
  for (const source of Object.values(capabilitySources)) assert.equal(JSON.parse(source).windows.length, 1);

  assert.doesNotMatch(tauriConfigSource, /"csp": null/);
  assert.match(tauriConfigSource, /default-src 'self'/);
  assert.match(tauriConfigSource, /"devCsp"/);

  for (const [name, csp] of Object.entries({
    csp: tauriConfig.app.security.csp,
    devCsp: tauriConfig.app.security.devCsp
  })) {
    // SEC-09: custom fonts are downloaded once and served from the local `font` scheme; no Google origin.
    assert.match(csp, /style-src[^;]*'self'[^;]*font:[^;]*http:\/\/font\.localhost/, `${name} must allow local font stylesheets`);
    assert.match(csp, /font-src[^;]*'self'[^;]*font:[^;]*http:\/\/font\.localhost/, `${name} must allow local font files`);
    assert.doesNotMatch(csp, /fonts\.googleapis\.com|fonts\.gstatic\.com/, `${name} must not allow Google font origins`);
  }
});
