import { listenHere, subscribeAll } from '../ipc/subscriptions';
import {
  ackSurfaceClosed,
  SURFACE_CLOSING_CANCELLED_EVENT,
  SURFACE_CLOSING_EVENT,
  SURFACE_SHOWN_EVENT,
  type SurfaceClosingCancelledEvent,
  type SurfaceClosingEvent
} from '../ipc/surfaceVisuals';

type Edge = 'top' | 'bottom';

/** Distance from the anchored edge. Whole pixels and no scale keep text sharp at 125% and 150%. */
const ENTER_TRAVEL = 14;
const EXIT_TRAVEL = 8;
/** A panel that grows from a pill travels less: the scale carries the motion. */
const GROW_TRAVEL = 4;
/** Native waits 180 ms for the acknowledgement; the exit itself never takes longer than this. */
const EXIT_MAX_MS = 140;
/** Past the animation's end: acknowledge even if it never reports finishing. */
const EXIT_GRACE_MS = 5;
/** Past native's hide deadline: a panel still on screen was not hidden after all. */
const UNHIDDEN_RESTORE_MS = 600;
/** A document that turned visible this recently is the same show native's first report is about. */
const SAME_SHOW_MS = 500;

const towards = (edge: Edge, distance: number) => `translateY(${edge === 'top' ? -distance : distance}px)`;

function motionAllowed(element: HTMLElement): boolean {
  return typeof element.animate === 'function'
    && !document.hidden
    && !window.matchMedia('(prefers-reduced-motion: reduce)').matches
    && !window.matchMedia('(forced-colors: active)').matches;
}

function milliseconds(style: CSSStyleDeclaration, token: string, fallback: number): number {
  const value = Number.parseFloat(style.getPropertyValue(token));
  return Number.isFinite(value) && value > 0 ? value : fallback;
}

function easing(style: CSSStyleDeclaration, token: string, fallback: string): string {
  return style.getPropertyValue(token).trim() || fallback;
}

const shownCallbacks = new Set<() => void>();
let stopShownEvents: (() => void) | undefined;

/** One native subscription per window, shared by its attachments. */
function onSurfaceShown(callback: () => void): () => void {
  shownCallbacks.add(callback);
  stopShownEvents ??= subscribeAll([
    () => listenHere(SURFACE_SHOWN_EVENT, () => { for (const notify of [...shownCallbacks]) notify(); })
  ]);
  return () => {
    shownCallbacks.delete(callback);
    if (shownCallbacks.size > 0) return;
    stopShownEvents?.();
    stopShownEvents = undefined;
  };
}

let panels = 0;

/** The document paints the panel's colour behind it while any panel is mounted. */
function holdPanelPlate(): () => void {
  const root = document.documentElement;
  panels += 1;
  root.toggleAttribute('data-shell-panel', true);
  return () => {
    panels -= 1;
    if (panels === 0) root.toggleAttribute('data-shell-panel', false);
  };
}

/**
 * Attachment that springs a panel in when its persistent native window is shown. Native says so
 * with its shown event; until the first one arrives, the document turning visible stands in.
 * The panel fills its window, so this also marks the document to paint the panel's colour behind it.
 */
export interface PanelEnterOptions {
  /**
   * Grow out of a smaller shape (the island pill): the enter starts at this scale, toward the element's own
   * `transform-origin`, and springs to full size. Transform only; text is sharp again once it settles.
   */
  fromScale?: { x: number; y: number };
}

export function panelEnter(edge: Edge = 'top', options: PanelEnterOptions = {}) {
  const scale = options.fromScale;
  const from = scale ? `${towards(edge, GROW_TRAVEL)} scale(${scale.x}, ${scale.y})` : towards(edge, ENTER_TRAVEL);
  return (element: HTMLElement) => {
    let animation: Animation | undefined;
    let nativeReports = false;
    /** Native showed the window while the document still counted as hidden, so nothing could play yet. */
    let pending = false;
    let visibleAt = -Infinity;

    function play() {
      animation?.cancel();
      animation = undefined;
      if (!motionAllowed(element)) return;
      const style = getComputedStyle(element);
      // Opacity must not overshoot, so it fades on its own curve while the position springs.
      animation = element.animate([
        { offset: 0, opacity: 0, easing: easing(style, '--js-ease-standard', 'ease') },
        { offset: 0, transform: from, easing: easing(style, '--js-ease-spring-enter', 'ease-out') },
        { offset: 0.5, opacity: 1 },
        { offset: 1, opacity: 1, transform: 'none' }
      ], { duration: milliseconds(style, '--js-duration-spring-enter', 240) });
    }

    function onShown() {
      const alreadyPlayed = !nativeReports && performance.now() - visibleAt < SAME_SHOW_MS;
      nativeReports = true;
      pending = document.hidden;
      if (!pending && !alreadyPlayed) play();
    }

    function onVisibility() {
      if (document.hidden) {
        visibleAt = -Infinity;
        return;
      }
      // Being uncovered by another window also turns the document visible; only native knows a show.
      if (nativeReports && !pending) return;
      pending = false;
      visibleAt = performance.now();
      play();
    }

    const releasePlate = holdPanelPlate();
    const stopShown = onSurfaceShown(onShown);
    document.addEventListener('visibilitychange', onVisibility);
    play();
    return () => {
      releasePlate();
      stopShown();
      document.removeEventListener('visibilitychange', onVisibility);
      animation?.cancel();
    };
  };
}

const isNonce = (value: unknown): value is number => Number.isSafeInteger(value) && (value as number) > 0;

/**
 * Attachment for the renderer half of the closing protocol: when native announces a hide, the
 * panel goes inert, plays a short exit and acknowledges once; native then hides the window.
 * Native owns the deadline, so a lost announcement or acknowledgement only costs the motion.
 *
 * Nothing here may leave a shown window invisible or inert. The panel is restored when native
 * shows the window or cancels the closing. Independent of native, it is also restored when the
 * document turns visible or the window takes focus again, when nothing hid the window in time,
 * and on unmount.
 */
export function panelExit(edge: Edge = 'top') {
  return (element: HTMLElement) => {
    /** `closed` is acknowledged: native is hiding the window, or has hidden it. */
    let phase: 'idle' | 'closing' | 'closed' = 'idle';
    let nonce = 0;
    let animation: Animation | undefined;
    let timer: ReturnType<typeof setTimeout> | undefined;
    let focused: HTMLElement | null = null;

    function setInert(inert: boolean) {
      element.toggleAttribute('inert', inert);
      if (inert) element.setAttribute('aria-hidden', 'true');
      else element.removeAttribute('aria-hidden');
    }

    function stop() {
      clearTimeout(timer);
      animation?.cancel();
      animation = undefined;
    }

    /** Let the panel take focus again; going inert had dropped it to the document. */
    function wake() {
      setInert(false);
      const target = focused;
      focused = null;
      const lost = document.activeElement === null || document.activeElement === document.body;
      if (target?.isConnected && lost) target.focus({ preventScroll: true });
    }

    /** Hidden: the next open event must be able to focus the panel before it turns visible. */
    function wakeIfHidden() {
      if (phase === 'closed' && document.hidden) wake();
    }

    function restore() {
      if (phase === 'idle') return;
      phase = 'idle';
      stop();
      wake();
    }

    function acknowledge(finished: number) {
      if (phase !== 'closing' || nonce !== finished) return;
      phase = 'closed';
      clearTimeout(timer);
      // The finished exit holds its last frame, so the panel cannot flash before the native hide.
      timer = setTimeout(() => { if (!document.hidden) restore(); }, UNHIDDEN_RESTORE_MS);
      ackSurfaceClosed(finished).catch(() => undefined);
      wakeIfHidden();
    }

    function play(budget: number): number {
      const style = getComputedStyle(element);
      const duration = Math.min(budget, milliseconds(style, '--js-duration-exit', EXIT_MAX_MS));
      // Start from the painted state: an exit may interrupt an enter that is still running.
      const opacity = style.opacity || '1';
      const transform = style.transform || 'none';
      for (const running of element.getAnimations?.() ?? []) running.cancel();
      animation = element.animate([
        { offset: 0, opacity, easing: easing(style, '--js-ease-standard', 'ease') },
        { offset: 0, transform, easing: easing(style, '--js-ease-exit', 'ease-in') },
        { offset: 1, opacity: 0, transform: towards(edge, EXIT_TRAVEL) }
      ], { duration, fill: 'forwards' });
      return duration;
    }

    function close(payload: SurfaceClosingEvent | null) {
      if (!payload || !isNonce(payload.nonce) || payload.nonce === nonce) return;
      stop();
      nonce = payload.nonce;
      phase = 'closing';
      const current = nonce;
      const active = document.activeElement;
      if (active instanceof HTMLElement && element.contains(active)) focused = active;
      setInert(true);
      const budget = Number.isFinite(payload.maxMs) ? Math.min(payload.maxMs, EXIT_MAX_MS) : EXIT_MAX_MS;
      if (budget <= 0 || !motionAllowed(element)) return acknowledge(current);
      const duration = play(budget);
      animation?.finished.then(() => acknowledge(current), () => undefined);
      timer = setTimeout(() => acknowledge(current), duration + EXIT_GRACE_MS);
    }

    function onVisibility() {
      if (!document.hidden) return restore();
      acknowledge(nonce);
      wakeIfHidden();
    }

    function onFocus() {
      if (phase === 'closed') restore();
    }

    document.addEventListener('visibilitychange', onVisibility);
    window.addEventListener('focus', onFocus);
    const stopShown = onSurfaceShown(restore);
    const unsubscribe = subscribeAll([
      () => listenHere<SurfaceClosingEvent | null>(SURFACE_CLOSING_EVENT, ({ payload }) => close(payload)),
      () => listenHere<SurfaceClosingCancelledEvent | null>(SURFACE_CLOSING_CANCELLED_EVENT, ({ payload }) => {
        if (payload?.nonce === nonce) restore();
      })
    ]);
    return () => {
      unsubscribe();
      stopShown();
      document.removeEventListener('visibilitychange', onVisibility);
      window.removeEventListener('focus', onFocus);
      focused = null;
      restore();
    };
  };
}
