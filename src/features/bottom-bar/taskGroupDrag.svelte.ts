import { PointerReorderDrag } from '../../lib/pointerReorderDrag.svelte';
import {
  hasTaskbarGroupDragStarted,
  taskbarGroupDragDelta,
  taskbarGroupDropTargetFromDisplacement,
  taskbarGroupOrderFromDisplacement,
  taskbarGroupReorderOffset,
  type TaskWindowGroup
} from '../../lib/taskbarGroups';
import {
  clearTaskGalleryClickSuppressionOnPointerDown,
  pendingTaskGalleryPointer,
  pendingTaskbarTilePointer,
  resolveTaskGalleryPointerRelease,
  resolveTaskbarTilePointerRelease,
  shouldSuppressTaskbarTileClick,
  shouldSuppressTaskGalleryClick
} from '../../lib/taskbarTilePointer';
import type { TaskbarWindow } from '../../lib/taskbarWindows';
import type { TaskbarModel } from './taskbarModel.svelte';
import type { TaskGalleryController } from './taskbarGallery.svelte';
import type { TaskPreviewController } from './taskbarPreview.svelte';
import type { TaskStripController } from './taskStrip.svelte';

export type TaskGroupDragDeps = {
  model: TaskbarModel;
  strip: TaskStripController;
  gallery: TaskGalleryController;
  preview: TaskPreviewController;
};

/**
 * Pointer interaction on task tiles and capsules: drag-reorder of groups, tile activation on release,
 * capsule gallery toggling, and suppression of the click that trails a drag.
 */
export class TaskGroupDragController {
  readonly drag = new PointerReorderDrag<string>({
    hasStarted: (start, current) => hasTaskbarGroupDragStarted(start, current),
    delta: taskbarGroupDragDelta,
    orderFromDisplacement: taskbarGroupOrderFromDisplacement
  });
  dropTargetKey = $state<string | null>(null);
  previewOrder = $derived.by(() => this.drag.previewOrder(this.#deps.model.groupOrder));
  #pendingWindowHwnd: string | null = null;
  #pendingGalleryGroupKey: string | null = null;
  #suppressClickWindowHwnd: string | null = null;
  #suppressClickGalleryGroupKey: string | null = null;
  readonly #deps: TaskGroupDragDeps;

  constructor(deps: TaskGroupDragDeps) {
    this.#deps = deps;
  }

  get pointerActive() {
    return this.drag.pointerId !== null;
  }

  isDragging(groupKey: string) {
    return this.drag.id === groupKey && this.drag.started;
  }

  styleFor(group: TaskWindowGroup): string {
    const index = this.previewOrder.indexOf(group.key);
    const windowCountStyle = `--task-window-count: ${Math.max(group.windows.length, 1)}; --task-direct-count: ${Math.max(group.windows.length, 1)};`;
    if (!this.isDragging(group.key)) {
      return `${windowCountStyle}${index >= 0 ? ` order: ${index};` : ''}`;
    }
    const offset = taskbarGroupReorderOffset(group.key, [...this.previewOrder], this.drag.rects);
    return `${windowCountStyle} order: ${index}; transform: translate3d(${this.drag.deltaX + offset}px, -1px, 0); z-index: 2;`;
  }

  #applyPlacement(clientX: number) {
    const id = this.drag.id;
    if (!id) return;
    const rects = this.drag.rects.length ? this.drag.rects : this.#deps.strip.groupRects();
    const target = taskbarGroupDropTargetFromDisplacement(
      id,
      this.drag.originalOrder,
      rects,
      taskbarGroupDragDelta(this.drag.startX, clientX)
    );
    if (target) this.dropTargetKey = target.targetKey;
  }

  #reset() {
    this.drag.reset();
    this.dropTargetKey = null;
    this.#pendingWindowHwnd = null;
    this.#pendingGalleryGroupKey = null;
  }

  cancel = () => {
    // Escape/capture cancellation can still be followed by a native pointer click on the capsule.
    // Retire that gesture just as normal release does; keyboard clicks remain independent and a
    // fresh press clears suppression.
    if (this.#pendingGalleryGroupKey) this.#suppressClickGalleryGroupKey = this.#pendingGalleryGroupKey;
    this.drag.releaseCapture();
    if (this.drag.started && this.drag.originalOrder.length) {
      this.#deps.model.groupOrder = this.drag.originalOrder;
    }
    this.#reset();
  };

  handleLostCapture = (event: PointerEvent) => {
    if (this.drag.pointerId === event.pointerId) this.cancel();
  };

  start(group: TaskWindowGroup, event: PointerEvent) {
    const { model, strip, gallery } = this.#deps;
    if (event.button !== 0 || model.activatingHwnd) return;
    gallery.cancelOpen();
    const capsule = strip.display(group) === 'capsule';
    this.#suppressClickGalleryGroupKey = clearTaskGalleryClickSuppressionOnPointerDown(
      this.#suppressClickGalleryGroupKey,
      event.button,
      capsule
    );
    this.drag.begin(group.key, event, model.groups.map((item) => item.key), strip.groupRects());
    this.dropTargetKey = group.key;
    this.#pendingGalleryGroupKey = pendingTaskGalleryPointer(event.button, group.key, capsule);
    // Capture immediately so crossing a neighbor before the drag threshold does not drop rightward moves.
    this.drag.capture(event.pointerId);
  }

  handleWindowPointerDown(taskWindow: TaskbarWindow, event: PointerEvent) {
    this.#pendingWindowHwnd = pendingTaskbarTilePointer(event.button, taskWindow.hwnd);
  }

  move = (event: PointerEvent) => {
    const result = this.drag.move(event);
    if (result === 'ignored') return;
    if (result === 'started') {
      this.#deps.preview.clearShowTimer();
      void this.#deps.preview.hide();
    }
    if (!this.drag.started) return;
    event.preventDefault();
    this.#applyPlacement(event.clientX);
  };

  finish = (event: PointerEvent) => {
    const { model, gallery } = this.#deps;
    if (this.drag.pointerId !== event.pointerId) return;
    const releasedGroupKey = this.drag.id;
    const didDrag = this.drag.started;
    const releaseResult = resolveTaskbarTilePointerRelease(this.#pendingWindowHwnd, didDrag);
    const galleryReleaseResult = resolveTaskGalleryPointerRelease(this.#pendingGalleryGroupKey, didDrag);
    const galleryAnchor = this.drag.element;
    if (didDrag && releasedGroupKey) {
      this.#applyPlacement(event.clientX);
      const nextOrder = this.drag.orderAt(event.clientX);
      if (nextOrder) model.groupOrder = [...nextOrder];
    }
    this.drag.releaseCapture();
    this.#reset();
    this.#suppressClickWindowHwnd = releaseResult.suppressClickHwnd;
    this.#suppressClickGalleryGroupKey = galleryReleaseResult.suppressClickGroupKey
      ?? (didDrag ? releasedGroupKey : null);
    if (releaseResult.activateHwnd) {
      const taskWindow = model.openWindows.find((item) => item.hwnd === releaseResult.activateHwnd);
      if (taskWindow) void model.toggleWindow(taskWindow);
    }
    if (galleryReleaseResult.openGroupKey) {
      const galleryGroup = gallery.resolveOpenGroup(galleryReleaseResult.openGroupKey);
      if (galleryGroup) {
        if (gallery.openGroupKey === galleryGroup.key) void gallery.close();
        else void gallery.open(galleryGroup, galleryAnchor, true);
      }
    }
  };

  handleWindowClick(taskWindow: TaskbarWindow, event: MouseEvent) {
    if (shouldSuppressTaskbarTileClick(this.#suppressClickWindowHwnd, taskWindow.hwnd)) {
      event.preventDefault();
      event.stopPropagation();
      this.#suppressClickWindowHwnd = null;
      return;
    }
    void this.#deps.model.toggleWindow(taskWindow);
  }

  handleGalleryClick(group: TaskWindowGroup, event: MouseEvent) {
    const { gallery } = this.#deps;
    event.stopPropagation();
    gallery.cancelOpen();
    const hasMatchingSuppression = this.#suppressClickGalleryGroupKey === group.key;
    const shouldSuppress = shouldSuppressTaskGalleryClick(this.#suppressClickGalleryGroupKey, group.key, event.detail);
    if (hasMatchingSuppression) this.#suppressClickGalleryGroupKey = null;
    if (shouldSuppress) {
      event.preventDefault();
      return;
    }
    if (gallery.openGroupKey === group.key) {
      void gallery.close();
      return;
    }
    void gallery.open(group, event.currentTarget as HTMLElement | null, true);
  }
}
