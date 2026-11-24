// Shared pointer-driven reorder gesture (top bar pins, top bar controls, taskbar groups).
// Owns the captured geometry and the reactive drag fields; callers own what a drop means.
export type ReorderRect = { key: string; left: number; width: number };

export type ReorderDragConfig<K extends string> = {
  hasStarted(startX: number, currentX: number): boolean;
  delta(startX: number, currentX: number): number;
  orderFromDisplacement(id: K, original: readonly K[], rects: ReorderRect[], deltaX: number): readonly K[];
  captureTarget?(event: PointerEvent): HTMLElement;
};

export type ReorderMove = 'ignored' | 'idle' | 'started' | 'dragging';

export class PointerReorderDrag<K extends string> {
  id = $state<K | null>(null);
  started = $state(false);
  currentX = $state(0);
  pointerId: number | null = null;
  startX = 0;
  originalOrder: K[] = [];
  rects: ReorderRect[] = [];
  element: HTMLElement | null = null;
  readonly #config: ReorderDragConfig<K>;

  constructor(config: ReorderDragConfig<K>) {
    this.#config = config;
  }

  get deltaX(): number {
    return this.started ? this.#config.delta(this.startX, this.currentX) : 0;
  }

  /** Order shown while dragging, otherwise `fallback`. */
  previewOrder(fallback: readonly K[]): readonly K[] {
    return this.started && this.id
      ? this.#config.orderFromDisplacement(this.id, this.originalOrder, this.rects, this.deltaX)
      : fallback;
  }

  /** Order the drag would commit if released at `clientX`. */
  orderAt(clientX: number): readonly K[] | null {
    if (!this.id) return null;
    return this.#config.orderFromDisplacement(this.id, this.originalOrder, this.rects, this.#config.delta(this.startX, clientX));
  }

  begin(id: K, event: PointerEvent, originalOrder: K[], rects: ReorderRect[]) {
    this.pointerId = event.pointerId;
    this.startX = event.clientX;
    this.originalOrder = originalOrder;
    this.rects = rects;
    this.element = this.#config.captureTarget
      ? this.#config.captureTarget(event)
      : (event.currentTarget as HTMLElement);
    this.currentX = event.clientX;
    this.started = false;
    this.id = id;
  }

  /** Pointer capture is best effort: reorder still works while the pointer stays over the strip. */
  capture(pointerId: number) {
    try {
      this.element?.setPointerCapture(pointerId);
    } catch {
      // Capture can be refused for synthetic or already-released pointers.
    }
  }

  move(event: PointerEvent): ReorderMove {
    if (this.pointerId !== event.pointerId || !this.id) return 'ignored';
    this.currentX = event.clientX;
    let becameStarted = false;
    if (!this.started && this.#config.hasStarted(this.startX, event.clientX)) {
      this.started = true;
      becameStarted = true;
    }
    if (!this.started) return 'idle';
    return becameStarted ? 'started' : 'dragging';
  }

  releaseCapture() {
    if (!this.element || this.pointerId === null) return;
    try {
      if (this.element.hasPointerCapture(this.pointerId)) this.element.releasePointerCapture(this.pointerId);
    } catch {
      // Pointer capture can already be gone if the OS/browser canceled the pointer stream.
    }
  }

  reset() {
    this.pointerId = null;
    this.startX = 0;
    this.originalOrder = [];
    this.rects = [];
    this.element = null;
    this.currentX = 0;
    this.started = false;
    this.id = null;
  }
}
