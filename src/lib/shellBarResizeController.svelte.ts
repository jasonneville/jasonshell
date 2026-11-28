import {
  clampShellBarHeight,
  createShellBarResizeScheduler,
  resizeShellBar,
  shellBarHeightForSettingsUpdate,
  shellBarHeightFromDrag
} from './shellBarResize';
import { saveShellBarHeight, type ShellSettings } from './settings';

type Edge = 'top' | 'bottom';

const DEFAULT_HEIGHT: Record<Edge, number> = { top: 23.4, bottom: 32.4 };

/** Height state and drag-resize gesture for one shell bar. */
export class ShellBarResizeController {
  heightLogical = $state(0);
  locked = $state(true);
  readonly #edge: Edge;
  readonly #scheduler: ReturnType<typeof createShellBarResizeScheduler>;
  #settings: ShellSettings | null = null;
  #pointerId: number | null = null;
  #startY = 0;
  #startHeight: number;
  #pendingPersisted: number | null = null;

  constructor(edge: Edge) {
    this.#edge = edge;
    this.heightLogical = DEFAULT_HEIGHT[edge];
    this.#startHeight = DEFAULT_HEIGHT[edge];
    this.#scheduler = createShellBarResizeScheduler(edge, (error) => {
      console.error(`Failed to resize ${edge} bar`, error);
    });
  }

  #heightSetting(settings: ShellSettings): number {
    return this.#edge === 'top' ? settings.ui.topBarHeightLogical : settings.ui.bottomBarHeightLogical;
  }

  async applySettings(settings: ShellSettings) {
    this.#settings = settings;
    this.locked = this.#edge === 'top' ? settings.ui.lockTopBarHeight : settings.ui.lockBottomBarHeight;
    const persistedHeight = clampShellBarHeight(this.#edge, this.#heightSetting(settings));
    const pendingHeightSettled = this.#pendingPersisted === persistedHeight;
    this.heightLogical = shellBarHeightForSettingsUpdate(
      this.#edge,
      persistedHeight,
      this.heightLogical,
      this.#pointerId !== null || (this.#pendingPersisted !== null && !pendingHeightSettled)
    );
    if (pendingHeightSettled) this.#pendingPersisted = null;
    try {
      await resizeShellBar({ edge: this.#edge, heightLogical: this.heightLogical });
    } catch (error) {
      // The native resize can be refused while the shell is busy (fullscreen
      // transition, layout relayout) or exiting; the next settings or drag update
      // re-applies the height, so log instead of leaving an unhandled rejection.
      console.error(`Failed to resize ${this.#edge} bar`, error);
    }
  }

  start = (event: PointerEvent) => {
    if (this.locked || event.button !== 0) return;
    event.preventDefault();
    this.#pointerId = event.pointerId;
    this.#startY = event.clientY;
    this.#startHeight = this.heightLogical;
    (event.currentTarget as HTMLElement).setPointerCapture(event.pointerId);
  };

  move = (event: PointerEvent) => {
    if (this.#pointerId !== event.pointerId || this.locked) return;
    const nextHeight = shellBarHeightFromDrag(this.#edge, this.#startHeight, this.#startY, event.clientY);
    if (nextHeight === this.heightLogical) return;
    this.heightLogical = nextHeight;
    this.#scheduler.schedule(nextHeight);
  };

  finish = (event: PointerEvent) => {
    if (this.#pointerId !== event.pointerId) return;
    this.#pointerId = null;
    const nextHeight = clampShellBarHeight(this.#edge, this.heightLogical);
    void this.#scheduler.flush(nextHeight);
    if (!this.#settings) return;
    this.#pendingPersisted = nextHeight;
    const ui = this.#edge === 'top'
      ? { ...this.#settings.ui, topBarHeightLogical: nextHeight }
      : { ...this.#settings.ui, bottomBarHeightLogical: nextHeight };
    this.#settings = { ...this.#settings, ui };
    void saveShellBarHeight(this.#edge, nextHeight)
      .then((savedSettings) => {
        this.#settings = savedSettings;
        if (clampShellBarHeight(this.#edge, this.#heightSetting(savedSettings)) === this.#pendingPersisted) {
          this.#pendingPersisted = null;
        }
      })
      .catch((error) => {
        this.#pendingPersisted = null;
        console.error(`Failed to save ${this.#edge} bar height`, error);
      });
  }
}
