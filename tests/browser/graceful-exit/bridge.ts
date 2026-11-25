import { defaultShellSettings } from '../../../src/lib/settings';
import * as stack from '../stack-mouse/bridge';
import { onOtherPageCommit } from '../support/mockRustUiState';
import { createBridgeFeed, NOT_HANDLED } from '../support/bridgeFeed';

const surface = new URLSearchParams(location.search).get('surface');
const label = surface === 'stack' ? 'stack-popup' : 'settings-panel';
export const ledger: { command: string; args?: any }[] = [];
// Settings and its model/update status are Rust feeds of the settings window; the stack surface needs none of them.
const { handle } = createBridgeFeed(label, {
  settings: defaultShellSettings(),
  'speech-model': { state: 'missing', source: null, error: null },
  updater: { state: 'idle', currentVersion: '0.1.0' }
});
export const listen = stack.listen;
export const emit = stack.emit;
export const emitTo = stack.emitTo;
// Other fixture pages' commits reach this page's `ui-state` feed subscriber.
onOtherPageCommit();
// The graceful-exit fixtures drive the real `Channel`-free transport: the feed hands frames to this class.
export class Channel<T = unknown> { onmessage: (message: T) => void = () => undefined; }
export const getCurrentWindow = () => ({ label, listen, onDragDropEvent: async () => () => {} });
export const getCurrentWebviewWindow = getCurrentWindow;
export async function invoke<T>(command: string, args: any = {}): Promise<T> {
  ledger.push({ command, args });
  const served = handle(command, args);
  if (served !== NOT_HANDLED) return served as T;
  if (command === 'request_shell_exit') {
    if (label !== 'settings-panel' || Object.keys(args).length !== 0) throw new Error('Unexpected exit request');
    return undefined as T;
  }
  if (command.includes('shell_exit') || command === 'get_shell_shutdown_status') throw new Error(`Retired exit command: ${command}`);
  if (command === 'get_standard_hotkey_status') return { revision: 1, bindings: [] } as T;
  if (command === 'start_stack_folder_watch') return { watchId: 'fixture-watch', canonicalPath: args.path } as T;
  if (command === 'stop_stack_folder_watch') return undefined as T;
  if (command === 'hide_settings_panel' || command === 'hide_stack_popup') throw new Error('Exit fixture forbids accidental hide');
  return stack.invoke(command, args);
}
