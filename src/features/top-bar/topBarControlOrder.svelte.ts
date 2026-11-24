import { PointerReorderDrag, type ReorderRect } from '../../lib/pointerReorderDrag.svelte';
import { taskbarGroupReorderOffset } from '../../lib/taskbarGroups';
import { readStringList, saveStringList, uiState } from '../../lib/uiState';
import {
  DEFAULT_TOP_BAR_CONTROL_ORDER,
  TOP_BAR_CONTROL_DRAG_THRESHOLD_PX,
  normalizeTopBarControlOrder,
  resolveTopBarControlPointerCaptureTarget,
  resolveTopBarControlPointerRelease,
  shouldSuppressTopBarControlClick,
  topBarControlOrderFromDisplacement,
  type TopBarControlId
} from '../../lib/topBarControls';
import type { TopBarRefs } from './topBarRefs';

/** User-reorderable right-hand controls (terminal, commands, tray, mic, sound, snip). */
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

  constructor(refs: TopBarRefs) {
    this.#refs = refs;
  }

  #stopFollowing: (() => void) | null = null;

  #readOrder(): TopBarControlId[] {
    return normalizeTopBarControlOrder(JSON.stringify(readStringList('controlOrder')));
  }

  mount() {
    try {
      // First paint from the cache; Rust's confirmed order replaces it (and follows
      // later changes) as soon as the shared UI state loads.
      this.order = this.#readOrder();
      this.#stopFollowing = uiState().subscribe((_snapshot, changed) => {
        if (changed.has('controlOrder') && !this.drag.started) this.order = this.#readOrder();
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
    this.#stopFollowing?.();
    this.#stopFollowing = null;
    this.cancel();
  }

  #persist() {
    // The untouched default is never written into an absent section: a window with nothing of its
    // own must not claim the section before a real order (local copy, another window) exists.
    saveStringList('controlOrder', this.order, uiState(), { skipWhenAbsentAndEqualTo: DEFAULT_TOP_BAR_CONTROL_ORDER }).catch((error) => {
      console.error('Failed to persist top bar control order', error);
    });
  }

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
