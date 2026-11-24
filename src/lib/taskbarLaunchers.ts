import { invoke } from '../ipc/invoke.js';
import { IPC_COMMANDS } from '../ipc/commands.js';

export type PinnedTaskbarLauncher = {
  id: string;
  name: string;
  shortcutPath: string;
  targetPath: string | null;
  iconUrl: string;
};

export function listPinnedTaskbarLaunchers(): Promise<PinnedTaskbarLauncher[]> {
  return invoke(IPC_COMMANDS.listPinnedTaskbarApps);
}

