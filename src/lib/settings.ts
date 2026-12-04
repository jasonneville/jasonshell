import { invoke } from '../ipc/invoke.js';
import type { AutomationSettings as GeneratedAutomationSettings, CustomHotkey, NotificationSettings as GeneratedNotificationSettings, TaskbarSettings as GeneratedTaskbarSettings } from '../ipc/bindings.js';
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
  /** Opt-in bottom task strips on every non-primary monitor (Rust-owned; absent in older files = off). */
  secondaryMonitorBars?: boolean;
}

export type ShellTaskHistoryEntry = Record<string, unknown>;

export interface StackBrowserSettings {
  terminalProfile: StackTerminalProfile;
}

/** Both switches are off unless the user turned them on in Settings. */
export type AutomationSettings = Required<GeneratedAutomationSettings>;

/** `showAllDesktops` lists windows from every virtual desktop in the bottom bar; off unless turned on in Settings. */
export type TaskbarSettings = Required<GeneratedTaskbarSettings>;

/** `doNotDisturb` drops JasonShell banners and chimes; `followFocusAssist` (on by default) also does so in Windows quiet states. */
export type NotificationSettings = Required<GeneratedNotificationSettings>;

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
  automation: AutomationSettings;
  /** Bottom-bar window list options (Rust-owned, off by default). */
  taskbar: TaskbarSettings;
  /** Do Not Disturb (off) and Focus Assist handling (followed) for JasonShell banners; Rust-owned. */
  notifications: NotificationSettings;
  customHotkeys: CustomHotkey[];
}

export const SETTINGS_COMMANDS = {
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
      bottomBarHeightLogical: 32.4,
      secondaryMonitorBars: false
    },
    search: searchSettings.search,
    workspaces: [],
    taskHistory: [],
    quickCommands: defaultQuickCommandsSettings(),
    stackBrowser: defaultStackBrowserSettings(),
    hotkeys: defaultStandardHotkeySettings(),
    automation: { allowMutations: false, allowVoiceMutations: false },
    taskbar: { showAllDesktops: false },
    notifications: { doNotDisturb: false, followFocusAssist: true },
    customHotkeys: []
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
 * Follow shell settings saved anywhere, by anyone. Rust owns them: the `settings` state feed delivers the
 * committed settings (projected for this window: no Quick Commands, no custom shortcut targets for the bars) as
 * the first frame of the subscription and again after every committed write, including its own (hotkeys, bar
 * geometry). A saving window gets the same single stream, so each listener fires once per change; the feed's
 * `(epoch, version)` key drops stale and duplicate frames.
 */
export function followShellSettings(listener: (settings: ShellSettings) => void): () => void {
  let disposed = false;
  let stop: (() => void) | null = null;
  let release: (() => void) | null = null;
  // Loaded on demand: the store is a Svelte rune module, which plain node tests of this file cannot import.
  void import('./stateFeed.svelte.js')
    .then(({ stateFeed }) => {
      if (disposed) return;
      const feed = stateFeed('settings');
      stop = feed.onSnapshot((settings) => {
        if (!disposed) listener(settings);
      });
      release = feed.start();
    })
    .catch((error) => console.error('[jasonshell] settings feed registration failed', error));
  return () => {
    disposed = true;
    stop?.();
    release?.();
    stop = null;
    release = null;
  };
}
