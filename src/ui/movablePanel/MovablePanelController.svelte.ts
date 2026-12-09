// Move and symmetric resize for a top-bar panel window (mockup concept #1, "whole header is the handle":
// docs/mockups/resizable-panel-move-symmetric-mockups.html section m1). Rust owns the native window: every step asks
// `set_panel_geometry` for a center and size, at most one request is in flight (the latest wins), and each gesture ends
// with one `commit: true` so Rust remembers it. Pointer deltas use screen coordinates because the window moves under the
// pointer while it drags.
import type { Attachment } from 'svelte/attachments';
import {
  FLASH_MS,
  KEY_COMMIT_DELAY_MS,
  KEY_READOUT_MS,
  KEY_STEP,
  MOVE_THRESHOLD,
  READOUT_FADE_MS,
  cancelledReadout,
  chipState,
  clampCenter,
  commitAnnouncement,
  defaultSizeReadout,
  dockCenter,
  dockedReadout,
  heightLimits,
  widthLimits,
  moveReadout,
  moveTo,
  resizeReadout,
  resizeSymmetric,
  type HitSize,
  type HitX,
  type PanelView,
  type ReadoutSegment,
  type ResizeDir
} from '../../lib/panelGeometry';
import { setPanelGeometry, type PanelGeometry, type SetPanelGeometryRequest } from '../../lib/panelGeometryIpc';

export type { ResizeDir, ReadoutSegment };

export interface MovablePanelControllerOptions {
  send?: (request: SetPanelGeometryRequest) => Promise<PanelGeometry>;
  /** A rail drag started (`true`) or ended (`false`); the terminal defers PTY resizes in between. */
  onSizeGesture?: (active: boolean) => void;
}

/** Elements that keep their own pointer behaviour: a press on one never starts a move. */
export const INTERACTIVE_SELECTOR =
  'button,a[href],input,textarea,select,[contenteditable]:not([contenteditable=false]),[role=tab],[role=button],[role=menuitem],[role=slider],[role=switch],[data-no-drag]';
const EDITABLE_SELECTOR = 'input,textarea,select,[contenteditable]:not([contenteditable=false])';
const ROOT_CLASSES = ['js-movable-panel', 'grab-header'] as const;
const DEFAULT_RAIL_TOP = 30;

type Kind = 'move' | 'size';
interface Drag {
  kind: 'move' | 'resize';
  dir: ResizeDir | null;
  pointerId: number;
  x: number;
  y: number;
  start: PanelView;
  latest: PanelView;
  started: boolean;
  capture: Element | null;
}

const changed = (a: PanelView, b: PanelView) =>
  Math.abs(a.centerX - b.centerX) > 0.1 || Math.abs(a.width - b.width) > 0.1 || Math.abs(a.height - b.height) > 0.1;
const sameRequest = (a: SetPanelGeometryRequest | null, b: PanelView) =>
  !!a && a.centerX === b.centerX && a.width === b.width && a.height === b.height;
const frame = (callback: () => void): (() => void) => {
  if (typeof requestAnimationFrame === 'function') {
    const id = requestAnimationFrame(callback);
    return () => cancelAnimationFrame(id);
  }
  const id = setTimeout(callback, 16);
  return () => clearTimeout(id);
};
const isElement = (value: EventTarget | null): value is Element => !!value && (value as Node).nodeType === 1;

export class MovablePanelController {
  /** The geometry Rust last reported (placed or applied). */
  geometry = $state.raw<PanelGeometry | null>(null);
  /** What the panel shows and steps from: the requested geometry while a gesture runs, else Rust's. */
  view = $state<PanelView>({ centerX: 0, width: 0, height: 0 });
  /** A header move passed the threshold and is running. */
  moving = $state(false);
  /** Both side rails light together (a side rail is held). */
  symHover = $state(false);
  /** Keyboard focus ring on the panel. */
  kbdFocus = $state(false);
  /** The rail currently held. */
  activeRail = $state<ResizeDir | null>(null);
  /** Limits the current gesture pushed against. */
  hit = $state<{ x: HitX | null; w: HitSize | null; h: HitSize | null }>({ x: null, w: null, h: null });
  readout = $state<{ segments: ReadoutSegment[]; on: boolean }>({ segments: [], on: false });
  /** The state chip shows `Saved` for a moment after each commit. */
  flash = $state(false);
  /** A remembered center had to move to fit at the last placement. Cleared by a finished drag or a redock. */
  adjusted = $state(false);
  /** Polite announcement after each commit. */
  announcement = $state('');
  /** Viewport y of the handle's bottom edge: the side rails start there. */
  railTop = $state(DEFAULT_RAIL_TOP);

  chip = $derived.by(() => {
    if (this.flash) return { label: 'Saved', icon: true, flash: true };
    const geometry = this.geometry;
    if (!geometry) return { label: 'Default', icon: false, flash: false };
    return { ...chipState(this.view, geometry, this.adjusted), flash: false };
  });

  readonly #send: (request: SetPanelGeometryRequest) => Promise<PanelGeometry>;
  readonly #onSizeGesture: ((active: boolean) => void) | undefined;
  #inFlight = false;
  #queued: SetPanelGeometryRequest | null = null;
  /** Generation of the queued request: the one current when it was asked for. */
  #queuedGeneration = 0;
  /** Bumped by every placement; a response to a request from an earlier placement is discarded. */
  #generation = 0;
  #lastSent: SetPanelGeometryRequest | null = null;
  #drag: Drag | null = null;
  #cancelFrame: (() => void) | null = null;
  #commitTimer: ReturnType<typeof setTimeout> | null = null;
  #commitKind: Kind = 'size';
  #readoutTimer: ReturnType<typeof setTimeout> | null = null;
  #keyTimer: ReturnType<typeof setTimeout> | null = null;
  #flashTimer: ReturnType<typeof setTimeout> | null = null;
  #swallowClick = false;
  #root: HTMLElement | null = null;
  #handle: HTMLElement | null = null;

  constructor(options: MovablePanelControllerOptions = {}) {
    this.#send = options.send ?? setPanelGeometry;
    this.#onSizeGesture = options.onSizeGesture;
  }

  /** Native placed and showed the panel: adopt its geometry (any gesture in progress is dropped). */
  applyPlaced(geometry: PanelGeometry) {
    if (this.#drag) this.#endDrag(null);
    this.#clearTimer('commit');
    this.#generation += 1;
    this.geometry = geometry;
    this.adjusted = geometry.adjusted;
    this.view = { centerX: geometry.centerX, width: geometry.width, height: geometry.height };
    this.#lastSent = null;
    this.#setHits(null, null, null);
    this.#measureRailTop();
  }

  // ------------------------------------------------------------------------------------------------ requests

  #request(request: SetPanelGeometryRequest, generation = this.#generation) {
    this.#lastSent = request;
    if (this.#inFlight) {
      // Latest geometry wins; a commit already waiting is never downgraded to a live step.
      this.#queued = { ...request, commit: request.commit || (this.#queued?.commit ?? false) };
      this.#queuedGeneration = generation;
      return;
    }
    this.#inFlight = true;
    let pending: Promise<PanelGeometry>;
    try {
      pending = Promise.resolve(this.#send(request));
    } catch (error) {
      pending = Promise.reject(error);
    }
    void pending
      .then((geometry) => {
        // Answers to requests made before the latest placement describe a window that is gone.
        if (!geometry || generation !== this.#generation) return;
        this.geometry = geometry;
        // Rust clamps; once nothing newer is pending and no gesture runs, its answer is what the window shows.
        if (!this.#queued && !this.#drag && this.#commitTimer === null) {
          this.view = { centerX: geometry.centerX, width: geometry.width, height: geometry.height };
        }
      })
      .catch((error) => console.error('Movable panel: set_panel_geometry failed', error))
      .finally(() => {
        this.#inFlight = false;
        const next = this.#queued;
        this.#queued = null;
        if (next) this.#request(next, this.#queuedGeneration);
      });
  }

  #sendView(commit: boolean) {
    const { centerX, width, height } = this.view;
    this.#request({ centerX, width, height, commit });
  }

  #setView(next: PanelView) {
    this.view = { centerX: next.centerX, width: Math.round(next.width), height: Math.round(next.height) };
  }

  #clearTimer(which: 'commit' | 'readout' | 'key' | 'flash') {
    const field = which === 'commit' ? this.#commitTimer : which === 'readout' ? this.#readoutTimer : which === 'key' ? this.#keyTimer : this.#flashTimer;
    if (field !== null) clearTimeout(field);
    if (which === 'commit') this.#commitTimer = null;
    else if (which === 'readout') this.#readoutTimer = null;
    else if (which === 'key') this.#keyTimer = null;
    else this.#flashTimer = null;
  }

  #showReadout(segments: ReadoutSegment[], hold: boolean) {
    this.#clearTimer('readout');
    this.readout = { segments, on: true };
    if (!hold) {
      this.#readoutTimer = setTimeout(() => {
        this.#readoutTimer = null;
        this.readout.on = false;
      }, READOUT_FADE_MS);
    }
  }

  #setHits(w: HitSize | null, h: HitSize | null, x: HitX | null) {
    this.hit = { x, w, h };
    this.#syncRoot();
  }

  /** One commit: save now, announce it and flash the chip. */
  #commit(kind: Kind) {
    this.#clearTimer('commit');
    this.#sendView(true);
    const geometry = this.geometry;
    if (geometry) this.announcement = commitAnnouncement(kind, this.view, geometry);
    this.flash = true;
    this.#clearTimer('flash');
    this.#flashTimer = setTimeout(() => {
      this.#flashTimer = null;
      this.flash = false;
    }, FLASH_MS);
  }

  // ------------------------------------------------------------------------------------------------ actions

  /** Rail double-click and Alt+Home: the default size around the current center, committed at once. */
  resetSize = () => {
    const geometry = this.geometry;
    if (!geometry || this.#drag) return;
    // The default size, clamped to what fits this work area (as Rust will), then the center re-clamped for it.
    const widths = widthLimits(geometry);
    const heights = heightLimits(geometry);
    const width = Math.min(Math.max(geometry.bounds.defaultWidth, widths.min), widths.max);
    const height = Math.min(Math.max(geometry.bounds.defaultHeight, heights.min), heights.max);
    this.#setView({ width, height, centerX: clampCenter(this.view.centerX, width, geometry) });
    this.#commit('size');
    this.#showReadout(defaultSizeReadout(this.view), false);
  };

  /** Alt+Shift+Home: back under the anchor, committed at once. */
  redock = () => {
    const geometry = this.geometry;
    if (!geometry || this.#drag) return;
    this.#setView({ ...this.view, centerX: dockCenter(this.view.width, geometry) });
    this.adjusted = false;
    this.#commit('move');
    this.#showReadout(dockedReadout(geometry), false);
  };

  /** The panel closed (or the surface unmounts): finish a drag and send a pending commit now. */
  flush() {
    if (this.#drag) this.#endDrag(false);
    if (this.#commitTimer !== null) this.#commit(this.#commitKind);
  }

  // ------------------------------------------------------------------------------------------------ root

  #syncRoot() {
    const root = this.#root;
    if (!root) return;
    for (const name of ROOT_CLASSES) if (!root.classList.contains(name)) root.classList.add(name);
    if (root.classList.contains('moving') !== this.moving) root.classList.toggle('moving', this.moving);
    if (root.classList.contains('sym-hover') !== this.symHover) root.classList.toggle('sym-hover', this.symHover);
    if (root.classList.contains('kbd-focus') !== this.kbdFocus) root.classList.toggle('kbd-focus', this.kbdFocus);
    for (const [key, value] of [['hitx', this.hit.x], ['hitw', this.hit.w], ['hith', this.hit.h]] as const) {
      const name = `data-${key}`;
      if (value) {
        if (root.getAttribute(name) !== value) root.setAttribute(name, value);
      } else if (root.hasAttribute(name)) root.removeAttribute(name);
    }
  }

  #measureRailTop() {
    const handle = this.#handle;
    if (!handle) return;
    // Layout position, not getBoundingClientRect: the panel measures while its enter transform still scales it, and a
    // transform never fires the ResizeObserver, so a rect taken then would leave the side rails at the wrong top.
    let bottom = handle.offsetHeight;
    for (let node: HTMLElement | null = handle; node; node = node.offsetParent as HTMLElement | null) {
      bottom += node.offsetTop + (node.offsetParent instanceof HTMLElement ? node.offsetParent.clientTop : 0);
    }
    if (!(bottom > 0) && typeof handle.getBoundingClientRect === 'function') bottom = handle.getBoundingClientRect().bottom;
    bottom = Math.round(bottom);
    if (bottom > 0 && bottom !== this.railTop) this.railTop = bottom;
  }

  #setKbdFocus(on: boolean) {
    if (this.kbdFocus === on) return;
    this.kbdFocus = on;
    this.#syncRoot();
  }

  #focusRoot() {
    this.#root?.focus({ preventScroll: true });
  }

  /** The panel root: state classes, keyboard map, focus ring and the click swallowed after a move. */
  root: Attachment<HTMLElement> = (node) => {
    this.#root = node;
    if (!node.hasAttribute('tabindex')) node.setAttribute('tabindex', '-1');
    this.#syncRoot();
    // A surface `class={...}` rewrite drops classes set here; put them back.
    const observer = typeof MutationObserver === 'function' ? new MutationObserver(() => this.#syncRoot()) : null;
    observer?.observe(node, { attributes: true, attributeFilter: ['class'] });

    const onClick = (event: MouseEvent) => {
      if (!this.#swallowClick) return;
      this.#swallowClick = false;
      event.stopPropagation();
      event.preventDefault();
    };
    const onRingKey = (event: KeyboardEvent) => {
      if (event.key === 'Tab') this.#setKbdFocus(true);
      else if ((/^Arrow/.test(event.key) || event.key === 'Alt') && !this.#ignoredTarget(event.target)) this.#setKbdFocus(true);
    };
    const onFocusIn = (event: FocusEvent) => {
      // An editable focused on open (Settings search, centered search query) matches :focus-visible but is not a
      // keyboard arrival; Tab and keyboard focus on anything else still ring the panel.
      if (isElement(event.target) && !event.target.matches(EDITABLE_SELECTOR) && event.target.matches(':focus-visible')) {
        this.#setKbdFocus(true);
      }
    };
    const onFocusOut = (event: FocusEvent) => {
      const next = event.relatedTarget;
      if (next instanceof Node) {
        if (!node.contains(next)) this.#setKbdFocus(false);
        return;
      }
      // No target: focus went outside the document, or a focused element was removed (a keyed block swapping its
      // content), which fires focusout synchronously inside Svelte's effect teardown where writing $state is forbidden.
      // Settle after the flush, against where focus really is.
      queueMicrotask(() => {
        const active = document.activeElement;
        if (!(active instanceof Node) || active === document.body || !node.contains(active)) this.#setKbdFocus(false);
      });
    };
    // The movable keys run last: bubbling on window, after Svelte's delegated `onkeydown` handlers (Quick Commands
    // reorder, the terminal keybinding recorder) have had the key. Anything they consumed is left alone.
    const onWindowKey = (event: KeyboardEvent) => {
      if (event.defaultPrevented || !(event.target instanceof Node) || !node.contains(event.target)) return;
      this.#onKeydown(event);
    };
    const onEnter = () => this.#measureRailTop();
    node.addEventListener('click', onClick, true);
    node.addEventListener('keydown', onRingKey, true);
    window.addEventListener('keydown', onWindowKey);
    node.addEventListener('focusin', onFocusIn);
    node.addEventListener('focusout', onFocusOut);
    node.addEventListener('pointerenter', onEnter);
    window.addEventListener('resize', onEnter);
    return () => {
      observer?.disconnect();
      node.removeEventListener('click', onClick, true);
      node.removeEventListener('keydown', onRingKey, true);
      window.removeEventListener('keydown', onWindowKey);
      node.removeEventListener('focusin', onFocusIn);
      node.removeEventListener('focusout', onFocusOut);
      node.removeEventListener('pointerenter', onEnter);
      window.removeEventListener('resize', onEnter);
      if (this.#root === node) this.#root = null;
    };
  };

  /** The header: a press on any non-interactive part moves the panel horizontally. */
  handle: Attachment<HTMLElement> = (node) => {
    this.#handle = node;
    node.classList.add('ph');
    const onDown = (event: PointerEvent) => {
      if (event.button !== 0 || this.#drag || !this.geometry) return;
      const target = isElement(event.target) ? event.target : null;
      const interactive = target?.closest(INTERACTIVE_SELECTOR);
      if (interactive && (interactive === node || node.contains(interactive))) return;
      event.preventDefault();
      this.#focusRoot();
      node.setPointerCapture?.(event.pointerId);
      const start = { ...this.view };
      this.#beginDrag({ kind: 'move', dir: null, pointerId: event.pointerId, x: event.screenX, y: event.screenY, start, latest: start, started: false, capture: node });
    };
    const resize = typeof ResizeObserver === 'function' ? new ResizeObserver(() => this.#measureRailTop()) : null;
    resize?.observe(node);
    this.#measureRailTop();
    node.addEventListener('pointerdown', onDown);
    node.addEventListener('pointermove', this.#onPointerMove);
    node.addEventListener('pointerup', this.#onPointerUp);
    node.addEventListener('pointercancel', this.#onPointerCancel);
    node.addEventListener('lostpointercapture', this.#onLostCapture);
    return () => {
      resize?.disconnect();
      node.removeEventListener('pointerdown', onDown);
      node.removeEventListener('pointermove', this.#onPointerMove);
      node.removeEventListener('pointerup', this.#onPointerUp);
      node.removeEventListener('pointercancel', this.#onPointerCancel);
      node.removeEventListener('lostpointercapture', this.#onLostCapture);
      if (this.#handle === node) this.#handle = null;
    };
  };

  /** Event attributes for one resize rail (`l`, `r`, `b`, `bl`, `br`). */
  railHandlers(dir: ResizeDir) {
    return {
      onpointerdown: (event: PointerEvent) => {
        if (event.button !== 0 || event.altKey || this.#drag || !this.geometry) return;
        event.preventDefault();
        this.#focusRoot();
        const rail = event.currentTarget instanceof Element ? event.currentTarget : null;
        rail?.setPointerCapture?.(event.pointerId);
        const start = { ...this.view };
        this.#beginDrag({ kind: 'resize', dir, pointerId: event.pointerId, x: event.screenX, y: event.screenY, start, latest: start, started: true, capture: rail });
        this.activeRail = dir;
        if (dir === 'l' || dir === 'r') this.symHover = true;
        this.#syncRoot();
        this.#onSizeGesture?.(true);
        this.#showReadout(resizeReadout(this.view), true);
      },
      onpointermove: this.#onPointerMove,
      onpointerup: this.#onPointerUp,
      onpointercancel: this.#onPointerCancel,
      onlostpointercapture: this.#onLostCapture,
      ondblclick: () => this.resetSize()
    };
  }

  // ------------------------------------------------------------------------------------------------ pointer

  #beginDrag(drag: Drag) {
    this.#clearTimer('commit');
    this.#clearTimer('key');
    this.#drag = drag;
    window.addEventListener('keydown', this.#onEscape, true);
    if (drag.kind === 'resize' && drag.capture) {
      document.documentElement.style.cursor = getComputedStyle(drag.capture).cursor;
    }
  }

  #step(drag: Drag, event: PointerEvent) {
    const geometry = this.geometry;
    if (!geometry) return;
    const dx = event.screenX - drag.x;
    if (drag.kind === 'move') {
      if (!drag.started) {
        if (Math.abs(dx) < MOVE_THRESHOLD) return;
        drag.started = true;
        this.moving = true;
        document.documentElement.style.cursor = 'grabbing';
        this.#syncRoot();
      }
      // Whole logical px: a pointer path that started on a fractional spot (mid panel-enter transform) must not leak
      // float noise like 1049.9999961 into the centre Rust is asked for (and remembers).
      const moved = moveTo(drag.start.centerX + Math.round(dx), drag.start.width, geometry);
      drag.latest = { ...drag.start, centerX: moved.centerX };
      this.#setView(drag.latest);
      this.#setHits(null, null, moved.hitX);
      this.#showReadout(moveReadout(this.view.centerX, geometry, moved.hitX), true);
    } else if (drag.dir) {
      const next = resizeSymmetric(drag.dir, dx, event.screenY - drag.y, drag.start, geometry);
      drag.latest = { centerX: next.centerX, width: Math.round(next.width), height: Math.round(next.height) };
      this.#setView(drag.latest);
      this.#setHits(next.hitW, next.hitH, null);
      this.#showReadout(resizeReadout(this.view, next.hitW ?? next.hitH), true);
    }
  }

  #onPointerMove = (event: PointerEvent) => {
    const drag = this.#drag;
    if (!drag || event.pointerId !== drag.pointerId) return;
    this.#step(drag, event);
    if (!drag.started || this.#cancelFrame) return;
    // One request per frame; the latest position wins.
    this.#cancelFrame = frame(() => {
      this.#cancelFrame = null;
      const current = this.#drag;
      if (current?.started && !sameRequest(this.#lastSent, this.view)) this.#sendView(false);
    });
  };

  #onPointerUp = (event: PointerEvent) => {
    const drag = this.#drag;
    if (!drag || event.pointerId !== drag.pointerId) return;
    this.#step(drag, event);
    this.#endDrag(false);
  };

  #onPointerCancel = (event: PointerEvent) => {
    const drag = this.#drag;
    if (!drag || event.pointerId !== drag.pointerId) return;
    this.#endDrag(true);
  };

  /** Capture lost without an up or cancel (the window lost it): finish like a release. */
  #onLostCapture = (event: PointerEvent) => {
    const drag = this.#drag;
    if (!drag || event.pointerId !== drag.pointerId) return;
    this.#endDrag(false);
  };

  #onEscape = (event: KeyboardEvent) => {
    if (event.key !== 'Escape' || !this.#drag) return;
    if (!this.#drag.started) {
      this.#endDrag(null);
      return;
    }
    event.preventDefault();
    event.stopImmediatePropagation();
    this.#endDrag(true);
  };

  /** `cancel`: true restores the start geometry, false keeps where it ended, null drops the gesture silently. */
  #endDrag(cancel: boolean | null) {
    const drag = this.#drag;
    if (!drag) return;
    this.#cancelFrame?.();
    this.#cancelFrame = null;
    this.#drag = null;
    window.removeEventListener('keydown', this.#onEscape, true);
    const capture = drag.capture;
    if (capture?.hasPointerCapture?.(drag.pointerId)) capture.releasePointerCapture?.(drag.pointerId);
    document.documentElement.style.cursor = '';
    this.moving = false;
    this.symHover = false;
    this.activeRail = null;
    this.#setHits(null, null, null);
    if (drag.kind === 'resize') this.#onSizeGesture?.(false);
    if (!drag.started) return; // under the threshold: it was a click
    if (drag.kind === 'move') {
      // The click that ends a move must not reach the header's controls.
      this.#swallowClick = true;
      setTimeout(() => { this.#swallowClick = false; }, 0);
    }
    const geometry = this.geometry;
    if (cancel === null || !geometry) return;
    if (cancel) {
      this.#setView(drag.start);
      if (!sameRequest(this.#lastSent, this.view)) this.#sendView(false);
      this.#showReadout(cancelledReadout(), false);
      return;
    }
    this.#showReadout(drag.kind === 'move' ? moveReadout(this.view.centerX, geometry) : resizeReadout(this.view), false);
    this.adjusted = false;
    if (changed(this.view, drag.start)) this.#commit(drag.kind === 'move' ? 'move' : 'size');
    else if (!sameRequest(this.#lastSent, this.view)) this.#sendView(false);
  }

  // ------------------------------------------------------------------------------------------------ keyboard

  #ignoredTarget(target: EventTarget | null) {
    return isElement(target) && (target.matches(EDITABLE_SELECTOR) || target.closest('.xterm') !== null);
  }

  #onKeydown = (event: KeyboardEvent) => {
    if (!event.altKey || event.ctrlKey || event.metaKey || this.#ignoredTarget(event.target)) return;
    const key = event.key;
    let kind: 'move' | 'redock' | 'size' | 'size-reset' | null = null;
    if (event.shiftKey && (key === 'ArrowLeft' || key === 'ArrowRight' || key === 'Home')) kind = key === 'Home' ? 'redock' : 'move';
    else if (!event.shiftKey && (/^Arrow/.test(key) || key === 'Home')) kind = key === 'Home' ? 'size-reset' : 'size';
    const geometry = this.geometry;
    if (!kind || !geometry) return;
    event.preventDefault();
    event.stopPropagation();
    if (this.#drag) return;
    if (kind === 'redock') { this.#clearTimer('commit'); this.redock(); return; }
    if (kind === 'size-reset') { this.#clearTimer('commit'); this.resetSize(); return; }
    if (kind === 'move') {
      const moved = moveTo(this.view.centerX + (key === 'ArrowLeft' ? -1 : 1) * KEY_STEP, this.view.width, geometry);
      this.#setView({ ...this.view, centerX: moved.centerX });
      this.#setHits(null, null, moved.hitX);
      this.#showReadout(moveReadout(this.view.centerX, geometry, moved.hitX), true);
    } else {
      const start = { ...this.view };
      // Symmetric panel: Right widens and Left narrows (both edges move); Down is taller, Up shorter.
      const next = key === 'ArrowRight' ? resizeSymmetric('r', KEY_STEP / 2, 0, start, geometry)
        : key === 'ArrowLeft' ? resizeSymmetric('r', -KEY_STEP / 2, 0, start, geometry)
        : key === 'ArrowDown' ? resizeSymmetric('b', 0, KEY_STEP, start, geometry)
        : resizeSymmetric('b', 0, -KEY_STEP, start, geometry);
      this.#setView(next);
      this.#setHits(next.hitW, next.hitH, null);
      this.#showReadout(resizeReadout(this.view, next.hitW ?? next.hitH), true);
    }
    if (!sameRequest(this.#lastSent, this.view)) this.#sendView(false);
    this.#clearTimer('key');
    this.#keyTimer = setTimeout(() => {
      this.#keyTimer = null;
      this.#setHits(null, null, null);
      this.readout.on = false;
    }, KEY_READOUT_MS);
    this.#commitKind = kind === 'move' ? 'move' : 'size';
    this.#clearTimer('commit');
    this.#commitTimer = setTimeout(() => {
      this.#commitTimer = null;
      this.#commit(this.#commitKind);
    }, KEY_COMMIT_DELAY_MS);
  };
}
