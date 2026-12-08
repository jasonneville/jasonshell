// Resize grip of the island panel: pointer drag and keyboard steps that ask Rust for a WINDOW size through
// `resize_island_panel` (src/lib/islandPanel.ts). Rust owns the window; this keeps the size the user asked for, sends at most
// one request at a time (the latest size wins) and sends `commit: true` once a gesture ends, so Rust saves the size for the
// next open. The size the panel actually has comes back through the surface's ResizeObserver (`observe`).
import {
  PANEL_DEFAULT_HEIGHT,
  PANEL_DEFAULT_WIDTH,
  dragSize,
  gripKeySize,
  type PanelSize
} from '../../features/island/panelLayout';
import { resizeIslandPanel } from '../../lib/islandPanel';

/** Quiet time after the last key step before the size is committed. */
export const KEY_COMMIT_DELAY_MS = 400;

type Request = { width: number; height: number; commit: boolean };
type Sender = (request: Request) => Promise<void>;

const same = (a: PanelSize, b: PanelSize) => a.width === b.width && a.height === b.height;
const frame = (callback: () => void): (() => void) => {
  if (typeof requestAnimationFrame === 'function') {
    const id = requestAnimationFrame(callback);
    return () => cancelAnimationFrame(id);
  }
  const id = setTimeout(callback, 16);
  return () => clearTimeout(id);
};

export class PanelResizeController {
  /** The window size the grip shows and steps from (the requested size while resizing, else the measured one). */
  size = $state<PanelSize>({ width: PANEL_DEFAULT_WIDTH, height: PANEL_DEFAULT_HEIGHT });
  /** A pointer drag is in progress. */
  dragging = $state(false);
  /** Polite announcement of the last size the user asked for ("500 by 700"). */
  announcement = $state('');

  readonly #send: Sender;
  #inFlight = false;
  #queued: Request | null = null;
  /** The last size measured while a request was in flight, re-applied once the requests settle. */
  #measured: PanelSize | null = null;
  #commitTimer: ReturnType<typeof setTimeout> | null = null;
  #drag: { pointerId: number; x: number; y: number; start: PanelSize; latest: PanelSize; moved: boolean } | null = null;
  #cancelFrame: (() => void) | null = null;

  constructor(send: Sender = resizeIslandPanel) {
    this.#send = send;
  }

  /** A measured WINDOW size. Ignored while the user is resizing, so a late report never undoes a step. */
  observe(size: PanelSize) {
    if (this.#inFlight) this.#measured = { width: size.width, height: size.height };
    if (this.#drag || this.#commitTimer !== null || this.#inFlight) return;
    this.#measured = null;
    if (!same(size, this.size)) this.size = size;
  }

  // ------------------------------------------------------------------------------------------------ requests

  #request(request: Request) {
    if (this.#inFlight) {
      // Latest size wins; a commit already waiting is never downgraded to a live step.
      this.#queued = { ...request, commit: request.commit || (this.#queued?.commit ?? false) };
      return;
    }
    this.#inFlight = true;
    // Only a measurement taken after this request can describe its result.
    this.#measured = null;
    let pending: Promise<void>;
    try {
      pending = Promise.resolve(this.#send(request));
    } catch (error) {
      pending = Promise.reject(error);
    }
    void pending
      .catch((error) => console.error('Island panel: resize failed', error))
      .finally(() => {
        this.#inFlight = false;
        const next = this.#queued;
        this.#queued = null;
        if (next) {
          this.#request(next);
          return;
        }
        // Nothing queued: the window may have settled somewhere other than asked (Rust clamps to the work area), so the
        // last measurement wins; a pending trailing commit then commits that size.
        const measured = this.#measured;
        this.#measured = null;
        if (measured && !this.#drag && !same(measured, this.size)) this.size = measured;
      });
  }

  #apply(next: PanelSize, commit: boolean) {
    this.size = next;
    this.#request({ width: next.width, height: next.height, commit });
  }

  #clearCommitTimer() {
    if (this.#commitTimer !== null) clearTimeout(this.#commitTimer);
    this.#commitTimer = null;
  }

  #announce(size: PanelSize) {
    this.announcement = `${size.width} by ${size.height}`;
  }

  // ------------------------------------------------------------------------------------------------ keyboard

  /** Arrows step 20 (Shift 100), End jumps to the maximum, Home resets; handled keys never reach the panel's own keys. */
  keydown = (event: KeyboardEvent) => {
    if (event.altKey || event.ctrlKey || event.metaKey) return;
    const next = gripKeySize(this.size, event.key, event.shiftKey);
    if (!next) return;
    event.preventDefault();
    event.stopPropagation();
    if (this.#drag) return;
    if (event.key === 'Home') {
      this.reset();
      return;
    }
    if (same(next, this.size)) return;
    this.#apply(next, false);
    this.#announce(next);
    this.#clearCommitTimer();
    this.#commitTimer = setTimeout(() => {
      this.#commitTimer = null;
      this.#request({ ...this.size, commit: true });
    }, KEY_COMMIT_DELAY_MS);
  };

  /** Home and double-click: the default size, committed at once (it replaces any trailing commit). */
  reset = () => {
    const next = { width: PANEL_DEFAULT_WIDTH, height: PANEL_DEFAULT_HEIGHT };
    if (same(next, this.size)) return;
    this.#clearCommitTimer();
    this.#apply(next, true);
    this.#announce(next);
  };

  // ------------------------------------------------------------------------------------------------ pointer

  pointerdown = (event: PointerEvent) => {
    if (event.button !== 0 || this.#drag) return;
    // No focus move, text selection or compatibility mouse events while dragging.
    event.preventDefault();
    this.#clearCommitTimer();
    (event.target as Element | null)?.setPointerCapture?.(event.pointerId);
    this.#drag = { pointerId: event.pointerId, x: event.screenX, y: event.screenY, start: { ...this.size }, latest: { ...this.size }, moved: false };
    this.dragging = true;
  };

  pointermove = (event: PointerEvent) => {
    const drag = this.#drag;
    if (!drag || event.pointerId !== drag.pointerId) return;
    // Screen coordinates: the window moves while it resizes, so client coordinates would drift.
    drag.latest = dragSize(drag.start, event.screenX - drag.x, event.screenY - drag.y);
    if (this.#cancelFrame) return;
    this.#cancelFrame = frame(() => {
      this.#cancelFrame = null;
      const current = this.#drag;
      if (current && !same(current.latest, this.size)) {
        current.moved = true;
        this.#apply(current.latest, false);
      }
    });
  };

  pointerup = (event: PointerEvent) => {
    const drag = this.#drag;
    if (!drag || event.pointerId !== drag.pointerId) return;
    if (event.type === 'pointerup') drag.latest = dragSize(drag.start, event.screenX - drag.x, event.screenY - drag.y);
    const target = event.target as Element | null;
    if (target?.hasPointerCapture?.(event.pointerId)) target.releasePointerCapture?.(event.pointerId);
    this.#finishDrag();
  };

  #finishDrag() {
    const drag = this.#drag;
    if (!drag) return;
    this.#cancelFrame?.();
    this.#cancelFrame = null;
    this.#drag = null;
    this.dragging = false;
    // A cancelled pointer keeps the size the user last saw; a release keeps where the pointer ended. A gesture that never
    // changed the window sends nothing; one that did is committed even if it ended back at the start size.
    const final = drag.latest;
    if (!drag.moved && same(final, drag.start)) return;
    this.#apply(final, true);
    this.#announce(final);
  }

  /** The panel closed (or the surface unmounts): end a drag and send a pending commit now. */
  flush() {
    if (this.#drag) this.#finishDrag();
    if (this.#commitTimer !== null) {
      this.#clearCommitTimer();
      this.#request({ ...this.size, commit: true });
    }
  }
}
