// Closing motion and panel backdrop contract (native side: `surface_hide` and `backdrop`).
// Names come from the generated inventory; the payload shapes below mirror what native emits.
import { COMMAND_NAMES, commands, EVENTS, type BackdropActive, type BackdropReason, type BackdropStatus } from './bindings.js';
import { invoke } from './invoke.js';

/** Native asks this window's panel to play its exit; `SurfaceClosingEvent`. */
export const SURFACE_CLOSING_EVENT = EVENTS.surfaceClosing;
/** A newer show or focus superseded that exit; `SurfaceClosingCancelledEvent`. */
export const SURFACE_CLOSING_CANCELLED_EVENT = EVENTS.surfaceClosingCancelled;
/** Native just took this window from hidden to shown; no payload fields. */
export const SURFACE_SHOWN_EVENT = EVENTS.surfaceShown;
/** This window's applied system backdrop changed; `BackdropChangedEvent`. */
export const BACKDROP_CHANGED_EVENT = EVENTS.backdropChanged;

export interface SurfaceClosingEvent {
  nonce: number;
  reason: 'escape' | 'closeButton' | 'toggleOff' | 'focusLoss';
  maxMs: number;
}

export interface SurfaceClosingCancelledEvent {
  nonce: number;
}

export type BackdropEffect = BackdropActive;
export type { BackdropReason, BackdropStatus };

export interface BackdropChangedEvent {
  active: BackdropEffect;
}

/** The exit for `nonce` has played; native may hide the window now. A stale nonce is a no-op. */
export function ackSurfaceClosed(nonce: number): Promise<void> {
  return invoke<void>(COMMAND_NAMES.surfaceClosedAck, { nonce });
}

export function getBackdropStatus(): Promise<BackdropStatus> {
  return commands.getBackdropStatus();
}
