import { invoke } from '../ipc/invoke.js';
import { IPC_EVENTS } from '../ipc/events.js';
import { serialInvoke } from './ipcLane.js';
import type { WorkspaceProfile } from './workspaces';
import { defaultSearchSettings } from './searchSettings.js';
import type { SearchMode, SearchSettingsContract } from './searchSettings';
import { defaultQuickCommandsSettings, type QuickCommandsSettings } from './quickCommands.js';
import type { StackTerminalProfile } from './stackPopup';

export const SETTINGS_SCHEMA = 'jasonshell.settings';
export const CURRENT_SETTINGS_VERSION = 1;

export type StandardHotkeyAction = 'search' | 'terminal' | 'stackBrowser' | 'speechTranscription' | 'snipping' | 'processManager' | 'settings' | 'quickCommands';
export type CanonicalHotkeyBinding = string;

export interface StandardHotkeySettings {
  search: CanonicalHotkeyBinding;
  terminal: CanonicalHotkeyBinding;
  stackBrowser: CanonicalHotkeyBinding;
  speechTranscription: CanonicalHotkeyBinding;
  snipping: CanonicalHotkeyBinding;
  processManager: CanonicalHotkeyBinding;
  settings: CanonicalHotkeyBinding;
  quickCommands: CanonicalHotkeyBinding;
}

export function defaultStandardHotkeySettings(): StandardHotkeySettings {
  return {
    search: 'Ctrl+Space',
    terminal: 'Alt+Backquote',
    stackBrowser: 'Alt+1',
    speechTranscription: 'Ctrl+D',
    snipping: 'Alt+S',
    processManager: 'Alt+P',
    settings: 'Alt+O',
    quickCommands: 'Alt+Q'
  };
}

export interface ShellUiSettings {
  activeWorkspaceId: string | null;
  enableDiagnosticsExport: boolean;
  searchMode: SearchMode;
  lockTopBarHeight: boolean;
  lockBottomBarHeight: boolean;
  topBarHeightLogical: number;
  bottomBarHeightLogical: number;
}

export type ShellTaskHistoryEntry = Record<string, unknown>;

export interface StackBrowserSettings {
  terminalProfile: StackTerminalProfile;
}

export interface ShellSettings {
  schema: typeof SETTINGS_SCHEMA;
  version: typeof CURRENT_SETTINGS_VERSION;
  ui: ShellUiSettings;
  search: SearchSettingsContract['search'];
  workspaces: WorkspaceProfile[];
  taskHistory: ShellTaskHistoryEntry[];
  quickCommands: QuickCommandsSettings;
  stackBrowser: StackBrowserSettings;
  hotkeys: StandardHotkeySettings;
}

export const SETTINGS_COMMANDS = {
  load: 'load_shell_settings',
  save: 'save_shell_settings',
  saveShellBarHeight: 'save_shell_bar_height',
  saveShellBarLock: 'save_shell_bar_lock'
} as const;

export function defaultShellSettings(): ShellSettings {
  const searchSettings = defaultSearchSettings();
  return {
    schema: SETTINGS_SCHEMA,
    version: CURRENT_SETTINGS_VERSION,
    ui: {
      activeWorkspaceId: null,
      enableDiagnosticsExport: false,
      searchMode: searchSettings.ui.searchMode,
      lockTopBarHeight: true,
      lockBottomBarHeight: true,
      topBarHeightLogical: 23.4,
      bottomBarHeightLogical: 32.4
    },
    search: searchSettings.search,
    workspaces: [],
    taskHistory: [],
    quickCommands: defaultQuickCommandsSettings(),
    stackBrowser: defaultStackBrowserSettings(),
    hotkeys: defaultStandardHotkeySettings()
  };
}

export function defaultStackBrowserSettings(): StackBrowserSettings {
  return {
    terminalProfile: 'windowsTerminal'
  };
}

export function hasSecretLikeSettingKey(key: string): boolean {
  return /(token|secret|password|credential|api[_-]?key|authorization|cookie)/iu.test(key);
}

function isQuickCommandTranscriptSecretPath(path: string[]): boolean {
  return path.length === 6
    && path[0] === 'quickCommands'
    && path[1] === 'history'
    && /^\d+$/u.test(path[2])
    && path[3] === 'transcript'
    && /^\d+$/u.test(path[4])
    && path[5] === 'secret';
}

export function assertNoSecretSettingKeys(value: unknown, path: string[] = []): void {
  if (!value || typeof value !== 'object') {
    return;
  }

  for (const [key, child] of Object.entries(value)) {
    const nextPath = [...path, key];
    if (hasSecretLikeSettingKey(key) && !isQuickCommandTranscriptSecretPath(nextPath)) {
      throw new Error(`Settings must not store secret-like key: ${nextPath.join('.')}`);
    }
    assertNoSecretSettingKeys(child, nextPath);
  }
}

export async function loadShellSettings(): Promise<ShellSettings> {
  return invoke<ShellSettings>(SETTINGS_COMMANDS.load);
}

export async function saveShellSettings(settings: ShellSettings): Promise<ShellSettings> {
  assertNoSecretSettingKeys(settings);
  const saved = await serialInvoke('settings', () =>
    invoke<ShellSettings>(SETTINGS_COMMANDS.save, { settings })
  );
  return saved;
}

export async function saveShellBarHeight(
  edge: 'top' | 'bottom',
  heightLogical: number
): Promise<ShellSettings> {
  const saved = await serialInvoke('settings', () =>
    invoke<ShellSettings>(SETTINGS_COMMANDS.saveShellBarHeight, {
      request: { edge, heightLogical }
    })
  );
  return saved;
}

export async function saveShellBarLock(
  edge: 'top' | 'bottom',
  locked: boolean
): Promise<ShellSettings> {
  const saved = await serialInvoke('settings', () =>
    invoke<ShellSettings>(SETTINGS_COMMANDS.saveShellBarLock, {
      request: { edge, locked }
    })
  );
  return saved;
}

/**
 * Follow shell settings saved anywhere, by anyone: Rust sends `settings:changed`
 * (redacted settings plus a `sequence`) to the surfaces that render settings after
 * every committed write, including its own (hotkeys, bar geometry). A saving
 * window gets the same single event, so each listener fires once per change;
 * deliveries not newer than the last one seen are dropped.
 */
export function addShellSettingsChangeListener(listener: (settings: ShellSettings) => void): () => void {
  let lastSequence = 0;
  let disposed = false;
  let unlisten: (() => void) | null = null;
  void import('../ipc/subscriptions.js')
    .then(({ listenHere }) => listenHere<{ sequence: number; settings: ShellSettings }>(
      IPC_EVENTS.settingsChanged,
      (event) => {
        const { sequence, settings } = event.payload;
        if (disposed || !settings || sequence <= lastSequence) return;
        lastSequence = sequence;
        listener(settings);
      }
    ))
    .then((dispose) => { if (disposed) dispose(); else unlisten = dispose; })
    .catch((error) => console.error('[jasonshell] settings listener registration failed', error));
  return () => { disposed = true; unlisten?.(); unlisten = null; };
}
