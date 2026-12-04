import { defaultShellSettings } from '../../../src/lib/settings';
import { onOtherPageCommit } from '../support/mockRustUiState';
import { createBridgeFeed, NOT_HANDLED } from '../support/bridgeFeed';

// Mocked native IPC for the production Settings surface (window label `settings-panel`) in the first-run tour journey.
// The Rust UI-state document (preferences.onboarding) lives in the shared stand-in (localStorage), so a page reload
// models a new boot. Settings carry a rebound Search hotkey (Alt+X), an unbound Snipping hotkey and one custom hotkey, and
// the status stand-in reports the Terminal hotkey as inactive, so the cheat sheet has to tell the truth about each.
const label = 'settings-panel';
export const ledger: { command: string; args?: any }[] = [];
const seeded: any = defaultShellSettings();
seeded.hotkeys = { ...seeded.hotkeys, search: 'Alt+X', snipping: '' };
seeded.customHotkeys = [{ id: 'c1', binding: 'Alt+Shift+T', action: 'toggleTerminal', target: null }];
let stored: any = seeded;
const { feed, handle } = createBridgeFeed(label, {
  settings: stored,
  'speech-model': { state: 'missing', source: null, error: null },
  updater: { state: 'idle', currentVersion: '0.1.0' }
});
feed.project('settings', () => structuredClone(stored));
onOtherPageCommit();

type Handler = (event: { payload: unknown }) => void;
const listeners = new Map<string, Set<Handler>>();
export const listen = async (name: string, handler: Handler) => {
  const set = listeners.get(name) ?? new Set<Handler>();
  listeners.set(name, set);
  set.add(handler);
  return () => { set.delete(handler); };
};
export const emit = async () => undefined;
export const emitTo = async () => undefined;
export class Channel<T = unknown> { onmessage: (message: T) => void = () => undefined; }
export const getCurrentWindow = () => ({ label, listen, onDragDropEvent: async () => () => {} });
export const getCurrentWebviewWindow = getCurrentWindow;
export const currentSettings = () => structuredClone(stored);
/** A native `surface:shown` for this window, as Rust emits it each time the panel is shown. */
export const emitShown = () => { for (const handler of listeners.get('surface:shown') ?? []) handler({ payload: {} }); };

const STANDARD = ['search', 'terminal', 'stackBrowser', 'speechTranscription', 'snipping', 'processManager', 'settings', 'quickCommands'];

export async function invoke<T>(command: string, args: any = {}): Promise<T> {
  ledger.push({ command, args });
  const served = handle(command, args);
  if (served !== NOT_HANDLED) return served as T;
  switch (command) {
    case 'save_shell_settings':
      stored = structuredClone(args.settings);
      feed.publish('settings', null);
      return structuredClone(stored) as T;
    case 'get_standard_hotkey_status': return {
      revision: 1,
      bindings: STANDARD.map((action, index) => {
        const inactive = action === 'terminal';
        return { action, id: index + 1, binding: stored.hotkeys[action], active: !inactive, reason: inactive ? 'Another app already uses this shortcut' : null, state: inactive ? 'inactive' : 'active' };
      })
    } as T;
    case 'get_backdrop_status': return { active: 'opaque', reason: 'osUnsupported' } as T;
    case 'list_search_plugins': return { plugins: [], loadErrors: [] } as T;
    case 'begin_standard_hotkey_capture':
    case 'renew_standard_hotkey_capture':
      return { leaseId: 'fixture-lease', revision: 1, sequence: 0, expiresInMs: 2000, registeredBindings: [] } as T;
    case 'hide_settings_panel':
    case 'end_standard_hotkey_capture':
    case 'request_shell_exit':
      return undefined as T;
    default: return null as T;
  }
}
