import { EVENTS } from '../ipc/events.js';
import { invoke } from '../ipc/invoke.js';
import { IPC_COMMANDS } from '../ipc/commands.js';

export type ShowTopBarPinContextMenuRequest = {
  path: string;
  x: number;
  y: number;
};

export type TopBarPinMenuActionPayload = {
  action: 'open' | 'openInVscode' | 'unpin';
  path: string;
};

export const TOP_BAR_PIN_MENU_ACTION_EVENT = EVENTS.topBarPinMenuAction;

export type TaskWindowAction = 'focus' | 'minimize' | 'close' | 'request-close' | 'pin' | 'process';

export function runTaskWindowAction(hwnd: string, action: TaskWindowAction, processId: number | null = null): Promise<void> {
  return invoke(IPC_COMMANDS.runTaskWindowAction, { request: { hwnd, action, processId } });
}

export function showTopBarPinContextMenu(
  request: ShowTopBarPinContextMenuRequest
): Promise<void> {
  return invoke(IPC_COMMANDS.showTopBarPinContextMenu, { request });
}
