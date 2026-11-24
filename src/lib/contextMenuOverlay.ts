import { EVENTS } from '../ipc/events.js';
import { invoke } from '../ipc/invoke.js';
import { relayShellEvent } from '../ipc/relay.js';
import { IPC_COMMANDS } from '../ipc/commands.js';

export const CONTEXT_MENU_OVERLAY_LABEL = 'context-menu-overlay';
export const CONTEXT_MENU_OVERLAY_OPEN_EVENT = EVENTS.contextMenuOverlayOpen;
export const CONTEXT_MENU_OVERLAY_SELECT_EVENT = EVENTS.contextMenuOverlaySelect;

export type ContextMenuOverlaySource = 'top-bar' | 'bottom-bar';
export type ContextMenuOverlayKind = 'pin' | 'task-window' | 'task-group';

export type ContextMenuOverlayRequest = {
  source: ContextMenuOverlaySource;
  kind: ContextMenuOverlayKind;
  token: string;
  x: number;
  y: number;
  isMinimized?: boolean;
  processId?: number | null;
};

export type ContextMenuOverlaySelection = Pick<ContextMenuOverlayRequest, 'source' | 'kind' | 'token'> & {
  action: string;
};

export async function showContextMenuOverlay(
  request: ContextMenuOverlayRequest,
  isCurrent: () => boolean = () => true
): Promise<void> {
  if (!isCurrent()) return;
  await invoke(IPC_COMMANDS.showContextMenuOverlay, { request });
  // Native preparation can finish after a newer origin request. Never publish
  // that obsolete presentation back into the shared overlay.
  if (!isCurrent()) return;
  // Rust checks the source against the calling window and records the open menu's token.
  await relayShellEvent({ event: CONTEXT_MENU_OVERLAY_OPEN_EVENT, payload: request });
}

export function hideContextMenuOverlay(
  source?: ContextMenuOverlaySource,
  restoreOriginFocus = false
): Promise<void> {
  return invoke(IPC_COMMANDS.hideContextMenuOverlay, { request: { source, restoreOriginFocus } });
}

export function dispatchContextMenuOverlaySelection(selection: ContextMenuOverlaySelection): Promise<void> {
  return relayShellEvent({ event: CONTEXT_MENU_OVERLAY_SELECT_EVENT, payload: selection });
}
