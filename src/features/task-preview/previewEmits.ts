import { EVENTS } from '../../ipc/events.js';
import { relayShellEvent } from '../../ipc/relay.js';

/** Task preview -> taskbar/gallery notifications, relayed through Rust (fixed targets). */
export function emitPreviewHideRequest(mode: 'schedule' | 'immediate', preserveGallery: boolean): Promise<void> {
  return relayShellEvent({ event: EVENTS.taskPreviewHideRequest, payload: { mode, preserveGallery } });
}

export function emitTaskbarRefreshWindows(): Promise<void> {
  return relayShellEvent({ event: EVENTS.taskbarRefreshWindows });
}

export function emitPreviewHoverEnter(): Promise<void> {
  return relayShellEvent({ event: EVENTS.taskPreviewHoverEnter, payload: { source: 'preview' } });
}
