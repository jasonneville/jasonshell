// Shared harness for the movable-panel component tests (tests/components/movable-panel-*.test.ts).
// Pure test support: a fake PanelGeometry, a fake `set_panel_geometry` (clamps like Rust, independently of the code under
// test), a manual requestAnimationFrame queue and a SCREEN-coordinate pointer helper. No production imports.
import { vi } from 'vitest';

export interface Geometry {
  centerX: number; width: number; height: number; anchorCenterX: number; dockCenterX: number;
  workLeft: number; workRight: number; maxWidth: number; maxHeight: number;
  bounds: { minWidth: number; minHeight: number; maxWidth: number; maxHeight: number; defaultWidth: number; defaultHeight: number };
  anchorLabel: string; docked: boolean; adjusted: boolean;
}
export interface Request { centerX: number; width: number; height: number; commit: boolean }

const M = 8;
const clamp = (value: number, low: number, high: number) => Math.min(Math.max(value, low), high);

/** Work area 0..1000, panel 400x300 docked under an anchor at x=500 (label "Mic"), limits 200x150 .. 900x600. */
export function geometry(over: Partial<Geometry> = {}): Geometry {
  return {
    centerX: 500, width: 400, height: 300, anchorCenterX: 500, dockCenterX: 500, workLeft: 0, workRight: 1000, maxWidth: 900, maxHeight: 600,
    bounds: { minWidth: 200, minHeight: 150, maxWidth: 900, maxHeight: 600, defaultWidth: 400, defaultHeight: 300 },
    anchorLabel: 'Mic', docked: true, adjusted: false, ...over
  };
}

/** What Rust answers: sizes clamped into the limits and the work area, the centre kept 8 px inside both walls. */
export function rustReply(base: Geometry, request: Request): Geometry {
  const width = clamp(request.width, base.bounds.minWidth, base.maxWidth);
  const height = clamp(request.height, base.bounds.minHeight, base.maxHeight);
  const centerX = clamp(request.centerX, base.workLeft + M + width / 2, base.workRight - M - width / 2);
  const dockCenterX = clamp(base.anchorCenterX, base.workLeft + M + width / 2, base.workRight - M - width / 2);
  return { ...base, centerX, width, height, dockCenterX, docked: Math.abs(centerX - dockCenterX) < 1, adjusted: false };
}

export interface Bridge {
  requests: Request[];
  commits: () => Request[];
  live: () => Request[];
  /** Hold every reply until `release()` (one in-flight request). */
  hold: () => void;
  release: () => Promise<void>;
  send: (request: Request) => Promise<Geometry>;
}

export function createBridge(base: Geometry = geometry()): Bridge {
  const requests: Request[] = [];
  let gate: Array<() => void> | null = null;
  const bridge: Bridge = {
    requests,
    commits: () => requests.filter((request) => request.commit),
    live: () => requests.filter((request) => !request.commit),
    hold: () => { gate = []; },
    release: async () => { const pending = gate ?? []; gate = null; pending.forEach((resolve) => resolve()); await flushMicrotasks(); },
    send: async (request) => {
      requests.push(structuredClone(request));
      if (gate) await new Promise<void>((resolve) => gate!.push(resolve));
      return rustReply(base, request);
    }
  };
  return bridge;
}

export const flushMicrotasks = async () => { for (let i = 0; i < 6; i += 1) await Promise.resolve(); };

/** Manual animation frames: callbacks run only when the test says so (one `frame()` = one browser frame). */
export function installFrames() {
  let queue: Array<{ id: number; callback: FrameRequestCallback }> = [];
  let next = 1;
  vi.stubGlobal('requestAnimationFrame', (callback: FrameRequestCallback) => { const id = next++; queue.push({ id, callback }); return id; });
  vi.stubGlobal('cancelAnimationFrame', (id: number) => { queue = queue.filter((entry) => entry.id !== id); });
  return {
    pending: () => queue.length,
    /** Runs the frame callbacks queued so far, then lets replies settle. */
    frame: async () => { const run = queue; queue = []; run.forEach((entry) => entry.callback(performance.now())); await flushMicrotasks(); }
  };
}

/** jsdom has no pointer capture. */
export function stubPointerCapture() {
  const proto = HTMLElement.prototype as unknown as Record<string, unknown>;
  proto.setPointerCapture = vi.fn();
  proto.releasePointerCapture = vi.fn();
  proto.hasPointerCapture = () => true;
}

let pointerId = 7;
export const nextPointer = () => { pointerId += 1; return pointerId; };

/** A pointer event with SCREEN coordinates. Client coordinates default to a constant (they lie while the window moves). */
export function pointer(type: string, target: Element | Window, init: { screenX?: number; screenY?: number; clientX?: number; clientY?: number; button?: number; altKey?: boolean; pointerId?: number } = {}) {
  const event = new MouseEvent(type, {
    bubbles: true, cancelable: true, button: init.button ?? 0, buttons: type === 'pointerup' || type === 'pointercancel' ? 0 : 1,
    screenX: init.screenX ?? 0, screenY: init.screenY ?? 0, clientX: init.clientX ?? 0, clientY: init.clientY ?? 0, altKey: init.altKey ?? false
  });
  Object.defineProperty(event, 'pointerId', { value: init.pointerId ?? pointerId });
  Object.defineProperty(event, 'isPrimary', { value: true });
  Object.defineProperty(event, 'pointerType', { value: 'mouse' });
  target.dispatchEvent(event);
  return event;
}

export function key(target: Element, name: string, init: { altKey?: boolean; shiftKey?: boolean } = {}) {
  const event = new KeyboardEvent('keydown', { key: name, bubbles: true, cancelable: true, altKey: init.altKey ?? false, shiftKey: init.shiftKey ?? false });
  target.dispatchEvent(event);
  return event;
}

/** The readout as `{t, v}` segments with text values trimmed (spacing around <b>/<em> is CSS, not content). */
export const trimmed = (segments: Array<{ t: string; v: string }>) => segments.map((segment) => ({ t: segment.t, v: segment.v.trim() }));
