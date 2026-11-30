import { IPC_COMMANDS } from '../ipc/commands.js';
import { invoke } from '../ipc/invoke.js';

/** Plays one bundled completion chime for the Settings preview; never saves anything. */
export function previewCompletionSound(sound: string): Promise<void> {
  return invoke(IPC_COMMANDS.previewCompletionSound, { sound });
}
