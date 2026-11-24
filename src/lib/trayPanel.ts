import { EVENTS } from '../ipc/events.js';
import { invoke } from '../ipc/invoke.js';
import { IPC_COMMANDS } from '../ipc/commands.js';
import {
  invokeSystemTrayIcon,
  listSystemTrayIcons,
  trayClickRequest,
  type SystemTrayIconSnapshot,
  type SystemTrayMouseButton
} from './systemTray.js';

export type { SystemTrayIconSnapshot, SystemTrayMouseButton };

export interface ShowTrayPanelRequest {
  anchorLeft: number;
  anchorWidth: number;
}

export const TRAY_PANEL_CLOSED_EVENT = EVENTS.trayPanelClosed;
export const TRAY_PANEL_OPEN_EVENT = EVENTS.trayPanelOpen;

export function showTrayPanel(request: ShowTrayPanelRequest): Promise<void> {
  return invoke(IPC_COMMANDS.showTrayPanel, { request });
}

export function hideTrayPanel(): Promise<void> {
  return invoke(IPC_COMMANDS.hideTrayPanel);
}

export async function listTrayPanelIcons(): Promise<SystemTrayIconSnapshot[]> {
  return listSystemTrayIcons();
}

export async function invokeTrayPanelIcon(id: string, button: SystemTrayMouseButton): Promise<void> {
  await invokeSystemTrayIcon(trayClickRequest(id, button));
}
