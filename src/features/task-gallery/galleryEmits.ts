import { EVENTS } from '../../ipc/events.js';
import { relayShellEvent } from '../../ipc/relay.js';

/** Task gallery -> taskbar hover notification, relayed through Rust (target: task preview). */
export function emitGalleryHoverEnter(nonce: string): Promise<void> {
  return relayShellEvent({ event: EVENTS.taskPreviewHoverEnter, payload: { source: 'gallery', nonce } });
}
