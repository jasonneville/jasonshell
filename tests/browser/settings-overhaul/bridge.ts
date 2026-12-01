import { defaultShellSettings } from '../../../src/lib/settings';
import { onOtherPageCommit } from '../support/mockRustUiState';
import { createBridgeFeed, NOT_HANDLED } from '../support/bridgeFeed';

// Mocked native IPC for the production Settings surface (window label `settings-panel`). Rust-owned feeds are served from
// memory; `save_shell_settings` commits and republishes like Rust does; `hide_settings_panel` is recorded in the ledger.
const label = 'settings-panel';
export const ledger: { command: string; args?: any }[] = [];
let stored: any = defaultShellSettings();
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

export async function invoke<T>(command: string, args: any = {}): Promise<T> {
  ledger.push({ command, args });
  const served = handle(command, args);
  if (served !== NOT_HANDLED) return served as T;
  switch (command) {
    case 'save_shell_settings':
      stored = structuredClone(args.settings);
      feed.publish('settings', null);
      return structuredClone(stored) as T;
    case 'get_standard_hotkey_status': return { revision: 1, bindings: [] } as T;
    case 'get_backdrop_status': return { active: 'opaque', reason: 'osUnsupported' } as T;
    case 'list_search_plugins': return {
      plugins: [
        { id: 'my-links', name: 'My links', description: 'Links I use', entryCount: 4, enabled: false, errors: [] },
        { id: 'work-tools', name: 'Work tools', description: null, entryCount: 12, enabled: false, errors: ['Entry gh: template needs a {query} placeholder'] }
      ],
      loadErrors: [{ file: 'broken.json', message: 'Unsupported schema version 2' }]
    } as T;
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
