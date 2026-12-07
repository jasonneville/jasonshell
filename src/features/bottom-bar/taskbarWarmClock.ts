import {
  TASK_PREVIEW_DELAY_MS,
  TASK_PREVIEW_WARM_DELAY_MS,
  TASK_PREVIEW_WARM_WINDOW_MS
} from '../../lib/taskbarUi';

/**
 * Cold/warm hover clock shared by the tile preview and the capsule gallery (H1/H7). The bar is "warm" while
 * either flyout is up, or for `TASK_PREVIEW_WARM_WINDOW_MS` after the last one went away: then the next hover
 * opens after the short warm dwell instead of the cold one, so sweeping across tiles feels instant.
 */
export class TaskbarWarmClock {
  #previewActive = false;
  #galleryActive = false;
  #hiddenAt = Number.NEGATIVE_INFINITY;

  get warm(): boolean {
    return this.#previewActive || this.#galleryActive || Date.now() - this.#hiddenAt < TASK_PREVIEW_WARM_WINDOW_MS;
  }

  /** Dwell before the next hover opens a flyout, read when the pointer (or focus) enters. */
  delay(): number {
    return this.warm ? TASK_PREVIEW_WARM_DELAY_MS : TASK_PREVIEW_DELAY_MS;
  }

  setPreviewActive(active: boolean) {
    if (this.#previewActive && !active) this.#hiddenAt = Date.now();
    this.#previewActive = active;
  }

  setGalleryActive(active: boolean) {
    if (this.#galleryActive && !active) this.#hiddenAt = Date.now();
    this.#galleryActive = active;
  }
}
