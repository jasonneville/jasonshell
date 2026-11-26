import { tick } from 'svelte';
import { folderPathsFromTransfer, hasFolderDragPayload, normalizeDroppedPath } from '../../lib/folderDrag';
import { showContextMenuOverlay, type ContextMenuOverlaySelection } from '../../lib/contextMenuOverlay';
import { PointerReorderDrag, type ReorderRect } from '../../lib/pointerReorderDrag.svelte';
import { stateFeed } from '../../lib/stateFeed.svelte';
import {
  beginStackPopupFocusLossHold,
  endStackPopupFocusLossHold,
  openStackFolderInVscode,
  pinStackFolder,
  reorderStackPins,
  unpinStackFolder,
  type StackPin
} from '../../lib/stackPopup';
import {
  hasTaskbarGroupDragStarted,
  taskbarGroupDragDelta,
  taskbarGroupOrderFromDisplacement,
  taskbarGroupReorderOffset
} from '../../lib/taskbarGroups';
import { keyboardReorderStep, reorderAnnouncement, type KeyboardReorderStep } from '../../lib/keyboardReorder';
import { reorderPinnedFolders, stackPinRevealPath } from '../../lib/topBarPins';
import type { TopBarRefs } from './topBarRefs';

const PIN_REORDER_DRAG_THRESHOLD_PX = 4;
const PIN_DROP_STATUS_MS = 2_800;
const RAIL_SCROLL_SETTLE_MS = 160;
/** Longest a pending reorder save may hold back newer `stack-pins` frames before the feed wins again. */
export const PIN_REORDER_FRAME_HOLD_MS = 5_000;

export type PinsDeps = {
  refs: TopBarRefs;
  openStackPath(path: string, target: EventTarget | null): Promise<void>;
  /** Speaks a completed keyboard move in the top bar's polite live region. */
  announce?(message: string): void;
};

/**
 * Pinned-folder rail: pin list, drag reorder, folder drop, rail scrolling, keyboard focus and the pin menu.
 * The list follows the Rust `stack-pins` feed only: pin, unpin and reorder commands change it in Rust, and
 * what they return is never used as state.
 */
export class PinsController {
  stackPins = $state.raw<StackPin[]>([]);
  railHover = $state(false);
  showScrollLeft = $state(false);
  showScrollRight = $state(false);
  dropStatus = $state('');
  dropStatusKind = $state<'info' | 'error'>('info');
  readonly drag = new PointerReorderDrag<string>({
    hasStarted: (start, current) => hasTaskbarGroupDragStarted(start, current, PIN_REORDER_DRAG_THRESHOLD_PX),
    delta: taskbarGroupDragDelta,
    orderFromDisplacement: taskbarGroupOrderFromDisplacement
  });
  previewOrder = $derived.by(() => this.drag.previewOrder(this.stackPins.map((pin) => pin.path)));
  readonly #feed = stateFeed('stack-pins');
  #stopFeed: (() => void) | null = null;
  #loaded = false;
  #pendingVisiblePath: string | null = null;
  #contextMenu: { pin: StackPin; token: string } | null = null;
  #focusedIndex: number | null = null;
  #suppressClickPath: string | null = null;
  #focusHoldActive = false;
  #focusHoldPromise: Promise<void> | null = null;
  #dropStatusTimer: number | null = null;
  #railScrollTimer: number | null = null;
  #disposed = false;
  /** Reorder saves still in flight; while any is, feed frames wait in `#deferredFrame` (see `apply`). */
  #pendingSaves = 0;
  #deferredFrame: StackPin[] | null = null;
  #saveFailed = false;
  #holdTimer: number | null = null;
  /** Set when the hold timed out: frames apply directly and late saves settle without touching the list. */
  #holdExpired = false;
  readonly #deps: PinsDeps;

  constructor(deps: PinsDeps) {
    this.#deps = deps;
  }

  mount() {
    this.#disposed = false;
    if (this.#stopFeed) return;
    // The first snapshot is the current list (no pull, no event); later ones follow every pin change.
    const stopListening = this.#feed.onSnapshot((pins) => {
      void this.apply(pins).catch((error) => console.error('Failed to apply stack pins update', error));
    });
    const release = this.#feed.start();
    this.#stopFeed = () => {
      stopListening();
      release();
    };
  }

  dispose() {
    this.#disposed = true;
    this.#clearHoldTimer();
    this.#stopFeed?.();
    this.#stopFeed = null;
    if (this.#railScrollTimer !== null) {
      window.clearTimeout(this.#railScrollTimer);
      this.#railScrollTimer = null;
    }
    if (this.#dropStatusTimer !== null) window.clearTimeout(this.#dropStatusTimer);
    this.#releaseFocusHold();
  }

  /** Applies a feed snapshot. A pin that appears after the first one is revealed in the rail. */
  async apply(nextPins: StackPin[]) {
    if (this.#pendingSaves > 0 && !this.#holdExpired) {
      // A frame published before our reorder committed would undo the optimistic order and make the next
      // keyboard move start from a stale list. Hold the newest one until every save has settled, but never
      // longer than PIN_REORDER_FRAME_HOLD_MS: a save that never answers must not freeze the rail.
      this.#deferredFrame = nextPins;
      this.#loaded = true;
      this.#holdTimer ??= window.setTimeout(this.#expireHold, PIN_REORDER_FRAME_HOLD_MS);
      return;
    }
    const addedPinPath = stackPinRevealPath(this.stackPins, nextPins, this.#pendingVisiblePath, this.#loaded);
    this.#loaded = true;
    this.stackPins = nextPins;
    this.#pendingVisiblePath = null;
    if (addedPinPath) {
      await this.#reveal(addedPinPath);
      return;
    }
    await tick();
    this.#updateScrollButtons();
  }

  async pinSearchFolder(folderPath: string) {
    // The rail reveals the new pin when the feed delivers it.
    this.#pendingVisiblePath = folderPath;
    try {
      await pinStackFolder(folderPath);
    } catch (error) {
      this.#pendingVisiblePath = null;
      throw error;
    }
  }

  isPinTarget = (target: Node | null) => {
    const element = target instanceof Element ? target : target?.parentElement ?? null;
    const pinnedFolderButton = element?.closest('button[data-path]');
    return !!pinnedFolderButton && !!this.#deps.refs.pinRail?.contains(pinnedFolderButton);
  };

  // ---- folder drop -------------------------------------------------------------------------

  #showDropStatus(message: string, kind: 'info' | 'error' = 'info') {
    this.dropStatus = message;
    this.dropStatusKind = kind;
    if (this.#dropStatusTimer !== null) window.clearTimeout(this.#dropStatusTimer);
    this.#dropStatusTimer = window.setTimeout(() => {
      this.dropStatus = '';
      this.#dropStatusTimer = null;
    }, PIN_DROP_STATUS_MS);
  }

  async pinAndOpenDroppedFolders(paths: string[], target: EventTarget | null) {
    const normalizedPaths = paths
      .map((path) => normalizeDroppedPath(path))
      .filter((path): path is string => Boolean(path));
    const pinnedPaths: string[] = [];
    for (const path of paths) {
      const normalizedPath = normalizeDroppedPath(path);
      if (!normalizedPath) continue;
      await pinStackFolder(normalizedPath).then(() => {
        pinnedPaths.push(normalizedPath);
      }).catch((error) => {
        console.error(`Failed to pin dropped folder ${path}`, error);
      });
    }
    if (!pinnedPaths.length) {
      this.#showDropStatus(
        normalizedPaths.length ? 'Drop a folder path, not a file or unavailable location' : 'Drop a folder to pin it',
        'error'
      );
      return;
    }
    this.#showDropStatus(pinnedPaths.length === 1 ? 'Pinned folder' : `Pinned ${pinnedPaths.length} folders`);
    this.#pendingVisiblePath = pinnedPaths[pinnedPaths.length - 1] ?? null;
    await this.#deps.openStackPath(pinnedPaths[0], target);
  }

  handleRailDragOver = (event: DragEvent) => {
    if (!this.drag.id && !hasFolderDragPayload(event.dataTransfer)) return;
    event.preventDefault();
    this.railHover = !this.drag.id;
    if (event.dataTransfer) event.dataTransfer.dropEffect = this.drag.id ? 'move' : 'copy';
  };

  handleRailDrop = (event: DragEvent) => {
    if (this.drag.id) {
      this.drag.id = null;
      this.railHover = false;
      return;
    }
    if (!hasFolderDragPayload(event.dataTransfer)) {
      this.railHover = false;
      return;
    }
    event.preventDefault();
    this.railHover = false;
    void this.pinAndOpenDroppedFolders(folderPathsFromTransfer(event.dataTransfer), event.currentTarget);
  };

  handleRailDragLeave = () => {
    this.railHover = false;
  };

  // ---- reorder drag ------------------------------------------------------------------------

  #rects(): ReorderRect[] {
    return Array.from(this.#deps.refs.pinRail?.querySelectorAll<HTMLElement>('button[data-path]') ?? [])
      .map((element) => {
        const rect = element.getBoundingClientRect();
        return { key: element.dataset.path ?? '', left: rect.left, width: rect.width };
      })
      .filter((rect) => rect.key);
  }

  styleFor(pin: StackPin): string {
    const index = this.previewOrder.indexOf(pin.path);
    if (this.drag.id !== pin.path || !this.drag.started) {
      return index >= 0 ? `order: ${index};` : '';
    }
    const offset = taskbarGroupReorderOffset(pin.path, [...this.previewOrder], this.drag.rects);
    return `order: ${index}; transform: translate3d(${this.drag.deltaX + offset}px, -1px, 0); z-index: 2;`;
  }

  cancelDrag = () => {
    this.#releaseFocusHold();
    this.drag.releaseCapture();
    this.drag.reset();
    this.railHover = false;
  };

  handleLostCapture = (event: PointerEvent) => {
    if (this.drag.pointerId === event.pointerId) this.cancelDrag();
  };

  handleWindowKeydown = (event: KeyboardEvent) => {
    if (event.key === 'Escape' && this.drag.pointerId !== null) {
      event.preventDefault();
      this.cancelDrag();
    }
  };

  startDrag(pin: StackPin, event: PointerEvent) {
    if (event.button !== 0) return;
    event.preventDefault();
    this.#beginFocusHold();
    this.drag.begin(pin.path, event, this.stackPins.map((item) => item.path), this.#rects());
    this.drag.capture(event.pointerId);
  }

  moveDrag = (event: PointerEvent) => {
    if (this.drag.move(event) === 'ignored') return;
    if (this.drag.started) event.preventDefault();
  };

  /**
   * Optimistically moves a pin and saves the new list. Resolves true when Rust accepted it, false when the save
   * failed, and null when the move changed nothing (no save sent).
   */
  async #persistReorder(sourcePath: string, targetIndex: number): Promise<boolean | null> {
    const nextPins = reorderPinnedFolders(this.stackPins, sourcePath, targetIndex);
    if (nextPins === this.stackPins) return null;
    // Optimistic order until the feed delivers Rust's committed list.
    this.stackPins = nextPins;
    this.#pendingSaves += 1;
    let saved = false;
    try {
      await reorderStackPins(nextPins.map((pin) => pin.path));
      saved = true;
    } catch (error) {
      console.error('Failed to reorder stack pins', error);
      this.#saveFailed = true;
    } finally {
      this.#pendingSaves -= 1;
      if (this.#pendingSaves === 0) await this.#settleSaves();
    }
    return saved;
  }

  #clearHoldTimer() {
    if (this.#holdTimer !== null) window.clearTimeout(this.#holdTimer);
    this.#holdTimer = null;
  }

  /** The hold ran out with saves still pending: show the newest frame and follow the feed from now on. */
  #expireHold = () => {
    this.#holdTimer = null;
    if (this.#disposed || this.#pendingSaves === 0) return;
    this.#holdExpired = true;
    const frame = this.#deferredFrame;
    this.#deferredFrame = null;
    if (frame) void this.apply(frame).catch((error) => console.error('Failed to apply stack pins update', error));
  };

  /** Every save settled: show the newest feed frame, or after a failure the last list Rust delivered. */
  async #settleSaves() {
    const frame = this.#deferredFrame;
    const failed = this.#saveFailed;
    const expired = this.#holdExpired;
    this.#clearHoldTimer();
    this.#deferredFrame = null;
    this.#saveFailed = false;
    this.#holdExpired = false;
    // After a timed-out hold the rail already follows the feed: a late result never rolls back over it.
    if (this.#disposed || expired) return;
    const latest = frame ?? (failed ? this.#feed.value : undefined);
    if (latest) await this.apply(latest);
  }

  finishDrag = (event: PointerEvent) => {
    if (this.drag.pointerId !== event.pointerId) return;
    const sourcePath = this.drag.id;
    const didDrag = this.drag.started;
    let targetIndex = -1;
    if (didDrag && sourcePath) targetIndex = this.drag.orderAt(event.clientX)?.indexOf(sourcePath) ?? -1;
    this.drag.releaseCapture();
    this.drag.reset();
    this.railHover = false;
    if (didDrag && sourcePath) {
      this.#suppressClickPath = sourcePath;
      this.#releaseFocusHold();
      if (targetIndex >= 0) void this.#persistReorder(sourcePath, targetIndex);
      return;
    }
    if (sourcePath) {
      this.#suppressClickPath = sourcePath;
      const sourceIndex = this.stackPins.findIndex((pin) => pin.path === sourcePath);
      this.#focusedIndex = sourceIndex >= 0 ? sourceIndex : null;
      void this.#deps.openStackPath(sourcePath, event.currentTarget).finally(() => this.#releaseFocusHold());
      return;
    }
    this.#releaseFocusHold();
  };

  handleClick(event: MouseEvent, pin: StackPin, index: number) {
    event.preventDefault();
    event.stopPropagation();
    if (this.#suppressClickPath === pin.path) {
      this.#suppressClickPath = null;
      return;
    }
    this.#focusedIndex = index;
    void this.#deps.openStackPath(pin.path, event.currentTarget);
  }

  #beginFocusHold() {
    if (this.#focusHoldActive) return;
    this.#focusHoldActive = true;
    this.#focusHoldPromise = beginStackPopupFocusLossHold().catch((error) => {
      this.#focusHoldActive = false;
      this.#focusHoldPromise = null;
      console.error('Failed to hold stack popup focus while pressing pinned folder', error);
    });
  }

  #releaseFocusHold() {
    if (!this.#focusHoldActive) return;
    this.#focusHoldActive = false;
    const pendingHold = this.#focusHoldPromise;
    this.#focusHoldPromise = null;
    void (pendingHold ?? Promise.resolve())
      .then(() => endStackPopupFocusLossHold())
      .catch((error) => {
        console.error('Failed to release stack popup focus hold after pinned folder press', error);
      });
  }

  // ---- rail scrolling and keyboard ---------------------------------------------------------

  #updateScrollButtons() {
    if (this.#disposed) return;
    const el = this.#deps.refs.pinRail;
    if (!el) {
      this.showScrollLeft = false;
      this.showScrollRight = false;
      return;
    }
    this.showScrollLeft = el.scrollLeft > 2;
    this.showScrollRight = el.scrollWidth - el.clientWidth - el.scrollLeft > 2;
  }

  #scrollBy(delta: number) {
    const el = this.#deps.refs.pinRail;
    if (!el) return;
    el.scrollBy({ left: delta, behavior: 'smooth' });
    if (this.#railScrollTimer !== null) window.clearTimeout(this.#railScrollTimer);
    this.#railScrollTimer = window.setTimeout(() => {
      this.#railScrollTimer = null;
      this.#updateScrollButtons();
    }, RAIL_SCROLL_SETTLE_MS);
  }

  scrollLeft = () => {
    const el = this.#deps.refs.pinRail;
    if (el) this.#scrollBy(-Math.max(120, Math.floor(el.clientWidth * 0.6)));
  };

  scrollRight = () => {
    const el = this.#deps.refs.pinRail;
    if (el) this.#scrollBy(Math.max(120, Math.floor(el.clientWidth * 0.6)));
  };

  handleWheel = (event: WheelEvent) => {
    const el = this.#deps.refs.pinRail;
    if (!el) return;
    // Let genuine horizontal scroll happen; translate vertical wheel to horizontal scroll.
    if (Math.abs(event.deltaX) > Math.abs(event.deltaY)) return;
    event.preventDefault();
    el.scrollLeft += event.deltaY;
    this.#updateScrollButtons();
  };

  handleKeydown = (event: KeyboardEvent) => {
    const pins = this.stackPins;
    if (!pins.length) return;
    const reorderStep = keyboardReorderStep(event);
    if (reorderStep !== null) {
      event.preventDefault();
      event.stopPropagation();
      void this.#moveByKeyboard(event.target, reorderStep);
      return;
    }
    const rail = this.#deps.refs.pinRail;
    const focusAt = (index: number) => {
      this.#focusedIndex = index;
      (rail?.querySelectorAll('button')[index] as HTMLElement | undefined)?.focus();
      this.#updateScrollButtons();
    };
    if (event.key === 'ArrowRight') {
      event.preventDefault();
      focusAt(this.#focusedIndex === null ? 0 : Math.min(pins.length - 1, this.#focusedIndex + 1));
    } else if (event.key === 'ArrowLeft') {
      event.preventDefault();
      focusAt(this.#focusedIndex === null ? pins.length - 1 : Math.max(0, this.#focusedIndex - 1));
    } else if (event.key === 'Enter' || event.key === ' ') {
      event.preventDefault();
      const index = this.#focusedIndex ?? 0;
      const pin = pins[index];
      if (pin) void this.#deps.openStackPath(pin.path, rail?.querySelectorAll('button')[index] ?? null);
    }
  };

  /**
   * Alt+Shift+ArrowLeft/Right moves the pin under focus (the event target, not the remembered index, which
   * is null after a direct focus) through the same optimistic save as a pointer drag. Clamped moves send nothing.
   */
  async #moveByKeyboard(target: EventTarget | null, step: KeyboardReorderStep) {
    if (this.drag.pointerId !== null) return;
    const button = target instanceof Element ? target.closest<HTMLElement>('button[data-path]') : null;
    const path = button && this.#deps.refs.pinRail?.contains(button) ? button.dataset.path : undefined;
    if (!path) return;
    const pins = this.stackPins;
    const sourceIndex = pins.findIndex((pin) => pin.path === path);
    const targetIndex = sourceIndex + step;
    if (sourceIndex < 0 || targetIndex < 0 || targetIndex >= pins.length) return;
    const { name } = pins[sourceIndex];
    this.#focusedIndex = targetIndex;
    const persisted = this.#persistReorder(path, targetIndex);
    await tick();
    if (this.#disposed) return;
    this.#keepPinFocus(path);
    const saved = await persisted;
    if (this.#disposed || saved === null) return;
    // Spoken only once Rust has the order, and from the list shown now, so quick repeats end on the true position.
    const index = this.stackPins.findIndex((pin) => pin.path === path);
    this.#deps.announce?.(saved
      ? reorderAnnouncement(name, index >= 0 ? index : targetIndex, this.stackPins.length)
      : `${name} could not be moved`);
    await tick();
    this.#keepPinFocus(path);
    this.#updateScrollButtons();
  }

  /** Keeps focus on the moved pin across re-renders, unless the user has already moved focus elsewhere. */
  #keepPinFocus(path: string) {
    if (this.#disposed) return;
    const button = this.#pinButton(path);
    const active = document.activeElement;
    const focusLeftRail = active && active !== document.body && !this.#deps.refs.pinRail?.contains(active);
    if (!button || active === button || focusLeftRail) return;
    button.focus();
    button.scrollIntoView({ block: 'nearest', inline: 'nearest' });
    this.#focusedIndex = this.stackPins.findIndex((pin) => pin.path === path);
  }

  #pinButton(path: string) {
    return Array.from(this.#deps.refs.pinRail?.querySelectorAll<HTMLElement>('button[data-path]') ?? [])
      .find((button) => button.dataset.path === path) ?? null;
  }

  async #reveal(path: string) {
    await tick();
    window.requestAnimationFrame(() => {
      this.#pinButton(path)?.scrollIntoView({ block: 'nearest', inline: 'nearest', behavior: 'smooth' });
      this.#updateScrollButtons();
    });
  }

  // ---- context menu ------------------------------------------------------------------------

  handleContextMenu(event: MouseEvent, pin: StackPin) {
    event.preventDefault();
    event.stopPropagation();
    const token = crypto.randomUUID();
    this.#contextMenu = { pin, token };
    void showContextMenuOverlay({ source: 'top-bar', kind: 'pin', token, x: event.clientX, y: event.clientY })
      .catch((error) => {
        if (this.#contextMenu?.token === token) this.#contextMenu = null;
        console.error('Failed to show top bar context menu overlay', error);
      });
  }

  async handleContextMenuSelection(selection: ContextMenuOverlaySelection) {
    const menu = this.#contextMenu;
    if (selection.source !== 'top-bar' || selection.kind !== 'pin' || selection.token !== menu?.token) return;
    const { path } = menu.pin;
    this.#contextMenu = null;
    if (selection.action === 'open') {
      await this.#deps.openStackPath(path, this.#pinButton(path));
    } else if (selection.action === 'openInVscode') {
      await openStackFolderInVscode(path);
    } else if (selection.action === 'unpin') {
      await unpinStackFolder(path).catch((error) => {
        console.error('Failed to unpin folder', error);
      });
    }
  }
}
