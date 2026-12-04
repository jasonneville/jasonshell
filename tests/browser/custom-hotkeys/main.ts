import '../../../src/app.css';
import { mount } from 'svelte';
import SettingsPanelSurface from '../../../src/components/SettingsPanelSurface.svelte';
import { defaultShellSettings } from '../../../src/lib/settings';
import { handleUiStateCommand, seedCompletedOnboarding } from '../support/mockRustUiState';
import { installPageMockIpc } from '../support/pageMockIpc';
import { createFakeStateFeed } from '../../support/mockStateFeed';

// Tier 3 item 4 (U) browser fixture: production SettingsPanelSurface behind the typed mock IPC. The in-page stand-in for Rust models only
// what the browser cannot own: the capture lease, the registration outcome (chords "owned by another application") and the committed
// settings. Validation, ids, the 16 cap and the draft transaction are production renderer code. Native OS registration is NOT covered here.
type Custom = { id: string; binding: string; action: string; target: string | null };
type LedgerEntry = { kind: 'invoke' | 'native'; name: string; payload?: unknown };

const STANDARD = ['search', 'terminal', 'stackBrowser', 'speechTranscription', 'snipping', 'processManager', 'settings', 'quickCommands'];
const TARGETS = {
  quickCommands: [{ id: 'build', label: 'Build' }, { id: 'deploy-prod', label: 'Deploy to Prod' }],
  themes: [{ id: 'base-dark', label: 'Base Dark', custom: false }, { id: 'tokyo-night', label: 'Tokyo Night', custom: false }],
  snapActions: [{ id: 'left', label: 'Left half' }, { id: 'top-right', label: 'Top right quarter' }]
};

const seed = Number(new URLSearchParams(location.search).get('seed') ?? 0);
const letters = 'EFGHIJKLMNOPQRTU';
const settings: any = defaultShellSettings();
settings.customHotkeys = Array.from({ length: seed }, (_, index): Custom => ({ id: `seed-${index}`, binding: `Ctrl+${letters[index]}`, action: 'setMute', target: 'toggle' }));

const ledger: LedgerEntry[] = [];
const blocked = new Set<string>();
let revision = 1;
let lease: { leaseId: string; revision: number; sequence: number; expiresInMs: number; registeredBindings: string[] } | null = null;
let leaseCounter = 0;

function status() {
  const standard = STANDARD.map((action, index) => ({ action, id: index + 1, binding: settings.hotkeys[action], active: true, reason: null, state: 'active' }));
  const custom = (settings.customHotkeys as Custom[]).map((entry, index) => ({ action: `custom:${entry.id}`, id: 101 + index, binding: entry.binding, active: true, reason: null, state: 'active' }));
  return { revision, bindings: [...standard, ...custom] };
}

const asHandler = (fn: (args: any) => unknown) => fn as never;
const uiState = (command: string) => asHandler((args) => handleUiStateCommand(command, args));
// Settings, the speech model and the updater reach the panel through Rust feeds (this window, 'settings-panel');
// the 'ui-state' topic is the shared UI-state stand-in. A committed settings write publishes the next frame.
const feed = createFakeStateFeed({
  settings: structuredClone(settings),
  'speech-model': { state: 'missing', source: null, error: null },
  updater: { state: 'idle', currentVersion: '0.1.0' }
});
const publishSettings = () => feed.publish('settings', structuredClone(settings));
const feedCommand = (command: string) => asHandler((args) => (args.topic === 'ui-state'
  ? handleUiStateCommand(command, args)
  : feed.invoke(command, args, 'settings-panel')));

const handlers = {
  subscribe_state: feedCommand('subscribe_state'),
  ack_state: feedCommand('ack_state'),
  unsubscribe_state: feedCommand('unsubscribe_state'),
  save_shell_settings: asHandler((args) => { ledger.push({ kind: 'invoke', name: 'save_shell_settings', payload: structuredClone(args.settings) }); Object.assign(settings, structuredClone(args.settings)); publishSettings(); return structuredClone(settings); }),
  get_standard_hotkey_status: asHandler(() => status()),
  begin_standard_hotkey_capture: asHandler((args) => {
    ledger.push({ kind: 'invoke', name: 'begin_standard_hotkey_capture' });
    revision += 1;
    lease = { leaseId: `browser-lease-${++leaseCounter}`, revision: args.request.revision, sequence: 0, expiresInMs: 2000, registeredBindings: [...Object.values(settings.hotkeys) as string[], ...(settings.customHotkeys as Custom[]).map((entry) => entry.binding)] };
    return structuredClone(lease);
  }),
  renew_standard_hotkey_capture: asHandler(() => { if (!lease) throw new Error('Expired lease'); return structuredClone(lease); }),
  end_standard_hotkey_capture: asHandler(() => { ledger.push({ kind: 'invoke', name: 'end_standard_hotkey_capture' }); lease = null; revision += 1; return null; }),
  save_standard_hotkeys: asHandler((args) => {
    const request = args.request;
    ledger.push({ kind: 'invoke', name: 'save_standard_hotkeys', payload: structuredClone(request) });
    if (request.revision !== revision) throw new Error('Shortcut status changed; refresh and retry Save');
    const customs = request.customHotkeys as Custom[];
    const failed = customs.findIndex((entry) => blocked.has(entry.binding));
    if (failed >= 0) throw new Error(`Shortcut registration failed: ${customs[failed].binding} (custom shortcut ${failed + 1}): already in use by another application. Previous shortcuts restored.`);
    settings.hotkeys = structuredClone(request.hotkeys);
    settings.customHotkeys = structuredClone(customs);
    revision += 1;
    publishSettings();
    return { committed: true, settings: structuredClone(settings), status: status(), statusError: null };
  }),
  hide_settings_panel: asHandler(() => null),
  save_ui_state: uiState('save_ui_state'),
  migrate_ui_state_if_absent: uiState('migrate_ui_state_if_absent')
};

// Commands the generated bindings must know before this fixture can run (Tier 3 item 4).
const REQUIRED = ['list_hotkey_action_targets'];
const missingCommands: string[] = [];
const ipc = installPageMockIpc(handlers as never, { label: 'settings-panel', strict: false });
for (const command of REQUIRED) {
  try {
    (ipc.on as (name: string, handler: unknown) => void)(command, () => structuredClone(TARGETS));
  } catch {
    missingCommands.push(command);
  }
}

seedCompletedOnboarding(); // this journey is about the Shortcuts page (see mockRustUiState.ts)
mount(SettingsPanelSurface, { target: document.getElementById('surface')! });

Object.assign(window, {
  customHotkeysFixture: {
    missingCommands,
    ledger,
    calls: ipc.calls,
    committed: () => structuredClone(settings),
    /** Another application owns this chord: registering it fails with a per-binding message. */
    block: (binding: string) => { blocked.add(binding); },
    names: () => ledger.filter((entry) => entry.kind === 'invoke').map((entry) => entry.name)
  }
});
