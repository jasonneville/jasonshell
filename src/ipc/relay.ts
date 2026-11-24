// Renderer -> renderer notifications go through one typed Rust command (`relay_shell_event`):
// Rust takes the source from the calling window, fixes the target windows per event and
// validates the bounded payload. Renderers hold no emit permission (see src-tauri/ipc/windows.json).
import { commands, type ShellRelayEvent } from './bindings.js';

export type { ShellRelayEvent };

export function relayShellEvent(event: ShellRelayEvent): Promise<void> {
  return commands.relayShellEvent(event);
}
