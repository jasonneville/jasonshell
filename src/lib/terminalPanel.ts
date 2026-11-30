import { EVENTS } from '../ipc/events.js';
import { invoke } from '../ipc/invoke.js';
import { IPC_COMMANDS } from '../ipc/commands.js';

export const TERMINAL_PANEL_CLOSED_EVENT = EVENTS.terminalPanelClosed;

export type ShowTerminalPanelRequest = {
  anchorLeft: number;
  anchorWidth: number;
};

export function showTerminalPanel(request: ShowTerminalPanelRequest): Promise<void> {
  return invoke(IPC_COMMANDS.showTerminalPanel, { request });
}

export function hideTerminalPanel(): Promise<void> {
  return invoke(IPC_COMMANDS.hideTerminalPanel);
}

export function readTerminalHistory(): Promise<string[]> {
  return invoke(IPC_COMMANDS.readTerminalHistory);
}
