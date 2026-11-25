import { defaultShellSettings } from '../../../src/lib/settings';
import { onOtherPageCommit } from '../support/mockRustUiState';
import { createBridgeFeed, NOT_HANDLED } from '../support/bridgeFeed';

type Handler = (event: { payload: unknown }) => unknown;
const handlers = new Map<string, Set<Handler>>();
export const ledger: { command: string; args?: unknown }[] = [];
export async function listen(name: string, handler: Handler) {
  const listeners = handlers.get(name) ?? new Set<Handler>();
  listeners.add(handler); handlers.set(name, listeners);
  return () => { listeners.delete(handler); };
}
export async function emit(name: string, payload?: unknown) {
  for (const listener of handlers.get(name) ?? []) await listener({ payload });
}
export async function emitTo(_target: unknown, name: string, payload?: unknown) { await emit(name, payload); }
// Other fixture pages' commits arrive on this page's `ui-state` feed, like separate windows.
onOtherPageCommit();
// The settings panel and the speech indicator follow Rust feeds; this fixture serves every feed to its one window.
const { handle } = createBridgeFeed('theme-browser-fixture', {
  settings: defaultShellSettings(),
  'speech-model': { state: 'missing', source: null, error: null },
  updater: { state: 'idle', currentVersion: '0.1.0' },
  'speech-status': { status: 'recording', nonce: 1 }
});
export class Channel<T = unknown> { onmessage: (message: T) => void = () => undefined; }
export const getCurrentWindow = () => ({ label: 'theme-browser-fixture', listen,
  show: async () => { ledger.push({ command: 'mock-window-show' }); },
  hide: async () => { ledger.push({ command: 'mock-window-hide' }); } });
export const getCurrentWebviewWindow = getCurrentWindow;
export async function invoke(command: string, args?: unknown) {
  ledger.push({ command, args });
  const served = handle(command, args);
  if (served !== NOT_HANDLED) return served;
  if (command === 'hide_settings_panel') { document.getElementById('app')!.hidden = true; return; }
  throw new Error(`Custom-theme fixture refuses native IPC: ${command}`);
}
