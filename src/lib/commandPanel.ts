import { EVENTS } from '../ipc/events.js';
import { invoke } from '../ipc/invoke.js';
import { IPC_COMMANDS } from '../ipc/commands.js';

export interface ShowCommandPanelRequest {
  anchorLeft: number;
  anchorWidth: number;
  notificationId?: string;
  /** A notification-center entry the flyout activated; Rust holds the run it opens. */
  centerNotificationId?: string;
  /** Saved command to show without opening or starting a run. */
  commandId?: string;
  /** With `commandId`: open that command's inputs form (declared inputs still need a value). */
  focusInputs?: boolean;
}

export const COMMAND_PANEL_CLOSED_EVENT = EVENTS.commandPanelClosed;

export function showCommandPanel(request: ShowCommandPanelRequest): Promise<void> {
  return invoke(IPC_COMMANDS.showCommandPanel, { request });
}

export function hideCommandPanel(): Promise<void> {
  return invoke(IPC_COMMANDS.hideCommandPanel);
}

export function saveCommandPanelSize(widthPhysical: number, heightPhysical: number): Promise<unknown> {
  return invoke(IPC_COMMANDS.saveCommandPanelSize, { widthPhysical, heightPhysical });
}

export function pickQuickCommandArtifactLocation(): Promise<string | null> {
  return invoke<string | null>(IPC_COMMANDS.pickQuickCommandArtifactLocation);
}
