import type { EventCallback, UnlistenFn } from '@tauri-apps/api/event';
import { EVENTS } from '../ipc/events.js';
import { invoke } from '../ipc/invoke.js';
import { listenHere } from '../ipc/subscriptions.js';

/** Mirrors Rust `panel_geometry::PanelBounds` (logical px). */
export interface PanelBounds {
  minWidth: number;
  minHeight: number;
  maxWidth: number;
  maxHeight: number;
  defaultWidth: number;
  defaultHeight: number;
}

/**
 * Mirrors Rust `panel_geometry::PanelGeometry`: the placed window in logical px, x relative to the left edge of the monitor
 * that holds the top bar. `maxWidth`/`maxHeight` are what fits in the work area; `docked` means the center sits under the
 * anchor; `adjusted` means a remembered center had to move to fit.
 */
export interface PanelGeometry {
  centerX: number;
  width: number;
  height: number;
  anchorCenterX: number;
  dockCenterX: number;
  workLeft: number;
  workRight: number;
  maxWidth: number;
  maxHeight: number;
  bounds: PanelBounds;
  anchorLabel: string;
  docked: boolean;
  adjusted: boolean;
}

/** Mirrors Rust `panel_geometry::SetPanelGeometryRequest`; Rust clamps and never rejects a size. */
export interface SetPanelGeometryRequest {
  centerX: number;
  width: number;
  height: number;
  commit: boolean;
}

/**
 * Ask Rust to move and size this window's panel (the label comes from the calling window, never the payload). Live steps
 * send `commit: false`; one `commit: true` per gesture saves it in the `panelGeometry` UI-state section. Resolves with the
 * geometry Rust applied.
 */
export function setPanelGeometry(request: SetPanelGeometryRequest): Promise<PanelGeometry> {
  return invoke<PanelGeometry>('set_panel_geometry', {
    request: { centerX: request.centerX, width: Math.round(request.width), height: Math.round(request.height), commit: request.commit }
  });
}

/** Generated event inventory, read by key so this module builds before and after the Rust event is generated. */
const generatedEvents: Readonly<Partial<Record<string, string>>> = EVENTS;

/** Native placed and showed this panel (`panel-geometry:placed`, addressed to this window only). */
export function listenPanelGeometryPlaced(callback: (geometry: PanelGeometry) => void): Promise<UnlistenFn> {
  const name = generatedEvents.panelGeometryPlaced;
  if (!name) return Promise.reject(new Error('The panel-geometry placed event is not in the generated bindings'));
  const handler: EventCallback<PanelGeometry> = (event) => callback(event.payload);
  return listenHere<PanelGeometry>(name, handler);
}
