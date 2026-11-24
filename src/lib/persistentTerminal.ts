import {
  listStackTerminals,
  renameStackTerminal,
  resizeStackTerminal,
  startStackTerminal,
  stopStackTerminal,
  stopTerminalPanelSessions,
  writeStackTerminal,
  type StackTerminalSession
} from './stackPopup';
import { invoke } from '../ipc/invoke.js';
import { IPC_COMMANDS } from '../ipc/commands.js';

export type {
  StackTerminalSession
};

export function startPersistentTerminal(): Promise<StackTerminalSession> {
  return invoke<StackTerminalSession>(IPC_COMMANDS.startPersistentTerminal);
}

export {
  listStackTerminals,
  renameStackTerminal,
  resizeStackTerminal,
  startStackTerminal,
  stopStackTerminal,
  stopTerminalPanelSessions,
  writeStackTerminal
};
