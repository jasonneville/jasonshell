import { EVENTS } from '../../ipc/events.js';
import { relayShellEvent } from '../../ipc/relay.js';

/** Task gallery -> taskbar notifications, relayed through Rust (target: bottom bar). */
export function emitTaskbarRefreshWindows(): Promise<void> {
  return relayShellEvent({ event: EVENTS.taskbarRefreshWindows });
}

export function emitGalleryHoverEnter(nonce: string): Promise<void> {
  return relayShellEvent({ event: EVENTS.taskPreviewHoverEnter, payload: { source: 'gallery', nonce } });
}
