import { tick } from 'svelte';
import { PointerReorderDrag, type ReorderRect } from '../../lib/pointerReorderDrag.svelte';
import { taskbarGroupReorderOffset } from '../../lib/taskbarGroups';
import { keyboardReorderStep, moveOrderedItem, reorderAnnouncement } from '../../lib/keyboardReorder';
import { readStringList, saveStringList, uiState } from '../../lib/uiState';
import {
  DEFAULT_TOP_BAR_CONTROL_ORDER,
  TOP_BAR_CONTROL_DRAG_THRESHOLD_PX,
  TOP_BAR_CONTROL_NAMES,
  normalizeTopBarControlOrder,
  resolveTopBarControlPointerCaptureTarget,
  resolveTopBarControlPointerRelease,
  shouldSuppressTopBarControlClick,
  topBarControlOrderFromDisplacement,
  type TopBarControlId
} from '../../lib/topBarControls';
import type { LiveAnnouncer } from '../../lib/liveAnnouncer.svelte';
import type { TopBarRefs } from './topBarRefs';

/** Longest a pending order save may hold back a newer `controlOrder` frame before the stored order wins again. */
export const CONTROL_ORDER_FRAME_HOLD_MS = 5_000;

/** User-reorderable right-hand controls (terminal, commands, tray, mic, processes, sound, snip). */
export class ControlOrderController {
  order = $state.raw<TopBarControlId[]>([...DEFAULT_TOP_BAR_CONTROL_ORDER]);
  readonly drag = new PointerReorderDrag<TopBarControlId>({
    hasStarted: (start, current) => Math.abs(current - start) >= TOP_BAR_CONTROL_DRAG_THRESHOLD_PX,
    delta: (start, current) => current - start,
    orderFromDisplacement: topBarControlOrderFromDisplacement,
    captureTarget: (event) =>
      resolveTopBarControlPointerCaptureTarget(event.target, event.currentTarget as HTMLElement) as HTMLElement
  });
  previewOrder = $derived.by(() => this.drag.previewOrder(this.order));
  #suppressClickId: TopBarControlId | null = null;
  readonly #refs: TopBarRefs;
  readonly #announcer: LiveAnnouncer | null;

  constructor(refs: TopBarRefs, announcer: LiveAnnouncer | null = null) {
    this.#refs = refs;
    this.#announcer = announcer;
  }

  #stopFollowing: (() => void) | null = null;
  /** Order saves still in flight; a `controlOrder` frame seen meanwhile is re-read once they settle. */
  #pendingSaves = 0;
  #frameDeferred = false;
  #holdTimer: number | null = null;
  /** Set when the hold timed out: frames apply directly and late saves settle quietly. */
  #holdExpired = false;
  #disposed = false;

  #readOrder(): TopBarControlId[] {
    return normalizeTopBarControlOrder(JSON.stringify(readStringList('controlOrder')));
  }

  mount() {
    this.#disposed = false;
    try {
      // First paint from the cache; Rust's confirmed order replaces it (and follows
      // later changes) as soon as the shared UI state loads.
      this.order = this.#readOrder();
      this.#stopFollowing = uiState().subscribe((_snapshot, changed) => {
        if (!changed.has('controlOrder') || this.drag.started) return;
        // A frame from before our own save would undo a quick keyboard move; follow it after the saves settle.
        if (this.#pendingSaves > 0 && !this.#holdExpired) {
          this.#frameDeferred = true;
          this.#holdTimer ??= window.setTimeout(this.#expireHold, CONTROL_ORDER_FRAME_HOLD_MS);
        } else this.order = this.#readOrder();
      });
      void uiState().load().then(() => {
        if (!this.drag.started) this.order = this.#readOrder();
        this.#persist();
      }).catch((error) => console.warn('Top bar control order is using the first-paint cache', error));
    } catch (error) {
      this.order = [...DEFAULT_TOP_BAR_CONTROL_ORDER];
      console.error('Failed to load top bar control order', error);
    }
  }

  dispose() {
    this.#disposed = true;
    this.#clearHoldTimer();
    this.#stopFollowing?.();
    this.#stopFollowing = null;
    this.cancel();
  }

  #persist() {
    // The untouched default is never written into an absent section: a window with nothing of its
    // own must not claim the section before a real order (local copy, another window) exists.
    this.#pendingSaves += 1;
    saveStringList('controlOrder', this.order, uiState(), { skipWhenAbsentAndEqualTo: DEFAULT_TOP_BAR_CONTROL_ORDER }).catch((error) => {
      console.error('Failed to persist top bar control order', error);
    }).finally(() => {
      this.#pendingSaves -= 1;
      if (this.#pendingSaves > 0) return;
      const deferred = this.#frameDeferred && !this.#holdExpired;
      this.#clearHoldTimer();
      this.#frameDeferred = false;
      this.#holdExpired = false;
      // Only assigns what Rust holds now (never saves from a frame), so this cannot loop.
      if (deferred && !this.#disposed && !this.drag.started) this.order = this.#readOrder();
    });
  }

  #clearHoldTimer() {
    if (this.#holdTimer !== null) window.clearTimeout(this.#holdTimer);
    this.#holdTimer = null;
  }

  /** The hold ran out with a save still pending: show the stored order and follow frames from now on. */
  #expireHold = () => {
    this.#holdTimer = null;
    if (this.#disposed || this.#pendingSaves === 0) return;
    this.#holdExpired = true;
    if (this.#frameDeferred && !this.drag.started) this.order = this.#readOrder();
    this.#frameDeferred = false;
  };

  #rects(): ReorderRect[] {
    return Array.from(this.#refs.controls?.querySelectorAll<HTMLElement>('[data-top-bar-control]') ?? [])
      .map((element) => {
        const rect = element.getBoundingClientRect();
        return { key: element.dataset.topBarControl ?? '', left: rect.left, width: rect.width };
      })
      .filter((rect) => rect.key);
  }

  styleFor(id: TopBarControlId): string {
    const index = this.previewOrder.indexOf(id);
    if (this.drag.id !== id || !this.drag.started) return `order: ${index};`;
    const offset = taskbarGroupReorderOffset(id, [...this.previewOrder], this.drag.rects);
    return `order: ${index}; transform: translate3d(${this.drag.deltaX + offset}px, -1px, 0); z-index: 2;`;
  }

  start(id: TopBarControlId, event: PointerEvent) {
    if (event.button !== 0) return;
    this.drag.begin(id, event, [...this.order], this.#rects());
    this.drag.capture(event.pointerId);
  }

  move = (event: PointerEvent) => {
    if (this.drag.move(event) === 'ignored') return;
    if (this.drag.started) event.preventDefault();
  };

  finish = (event: PointerEvent) => {
    if (this.drag.pointerId !== event.pointerId) return;
    const sourceId = this.drag.id;
    const didDrag = this.drag.started;
    const nextOrder = sourceId && didDrag ? this.drag.orderAt(event.clientX) : null;
    this.drag.releaseCapture();
    this.drag.reset();
    this.#suppressClickId = resolveTopBarControlPointerRelease(sourceId, didDrag).suppressClickId;
    if (didDrag && nextOrder) {
      this.order = [...nextOrder];
      this.#persist();
    }
  };

  /**
   * Alt+Shift+ArrowLeft/Right moves the focused control one slot through the same order and save path as
   * a pointer drag. A move at either end is clamped: no wrap, no save, no announcement.
   */
  handleKeydown(id: TopBarControlId, event: KeyboardEvent) {
    const step = keyboardReorderStep(event);
    if (step === null || this.drag.pointerId !== null) return;
    event.preventDefault();
    event.stopPropagation();
    const moved = moveOrderedItem(this.order, id, step);
    if (!moved) return;
    const button = event.target instanceof Element ? event.target.closest<HTMLElement>('button') : null;
    this.order = moved.order;
    this.#persist();
    this.#announcer?.announce(reorderAnnouncement(TOP_BAR_CONTROL_NAMES[id], moved.index, moved.order.length));
    // The keyed list moves the item's DOM node, which can drop focus: put it back on the moved control.
    void tick().then(() => {
      const target = button?.isConnected
        ? button
        : this.#refs.controls?.querySelector<HTMLElement>(`[data-top-bar-control="${id}"] button`);
      if (target && document.activeElement !== target) target.focus();
    });
  }

  cancel = () => {
    this.drag.releaseCapture();
    this.drag.reset();
  };

  handleLostCapture = (event: PointerEvent) => {
    if (this.drag.pointerId === event.pointerId) this.cancel();
  };

  /** True when this click is the tail of a drag that just reordered `id`. */
  isClickSuppressed(id: TopBarControlId, event: { detail: number }) {
    return shouldSuppressTopBarControlClick(this.#suppressClickId, id, event);
  }

  handleClickCapture(id: TopBarControlId, event: MouseEvent) {
    if (!this.isClickSuppressed(id, event)) return;
    this.#suppressClickId = null;
    event.preventDefault();
    event.stopPropagation();
  }
}
