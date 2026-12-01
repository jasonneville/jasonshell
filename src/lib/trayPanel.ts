import { EVENTS } from '../ipc/events.js';
import { invoke } from '../ipc/invoke.js';
import { IPC_COMMANDS } from '../ipc/commands.js';
import { relayShellEvent } from '../ipc/relay.js';
import {
  invokeSystemTrayIcon,
  trayClickRequest,
  type SystemTrayIconSnapshot,
  type SystemTrayMouseButton
} from './systemTray.js';

export type { SystemTrayIconSnapshot, SystemTrayMouseButton };

export interface ShowTrayPanelRequest {
  anchorLeft: number;
  anchorWidth: number;
  /** Omitted or true: show and focus (pinned). False: a non-activating hover preview. */
  activate?: boolean;
}

export const TRAY_PANEL_CLOSED_EVENT = EVENTS.trayPanelClosed;
export const TRAY_PANEL_OPEN_EVENT = EVENTS.trayPanelOpen;
export const TRAY_PANEL_HOVER_EVENT = EVENTS.trayPanelHover;
/** Same timings as the bottom-bar task hover preview. */
export const TRAY_HOVER_SHOW_DELAY_MS = 180;
export const TRAY_HOVER_HIDE_DELAY_MS = 140;

export type TrayHoverState = 'enter' | 'leave' | 'pin';

/** Tray panel -> top bar pointer/pin notifications, relayed through Rust (fixed target). */
export function emitTrayHover(state: TrayHoverState): Promise<void> {
  return relayShellEvent({ event: TRAY_PANEL_HOVER_EVENT, payload: { state } });
}

export function showTrayPanel(request: ShowTrayPanelRequest): Promise<void> {
  return invoke(IPC_COMMANDS.showTrayPanel, { request });
}

export function hideTrayPanel(): Promise<void> {
  return invoke(IPC_COMMANDS.hideTrayPanel);
}

export async function invokeTrayPanelIcon(id: string, button: SystemTrayMouseButton): Promise<void> {
  await invokeSystemTrayIcon(trayClickRequest(id, button));
}
