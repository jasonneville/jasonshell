import { findTypeToSelectPath, selectStackEntry, selectStackEntryPaths } from '../../lib/stackPopupState';
import type { StackEntry } from '../../lib/stackPopup';
import {
  classifyStackMarqueeStartTarget,
  stackBrowserMarqueeRect,
  stackBrowserMarqueeSelectedVirtualPaths,
  stackBrowserScrollTopForIndex,
  type StackBrowserMarqueePoint
} from './viewModel';
import type { StackPopupCore } from './popupCore.svelte';

type MarqueeSelection = {
  pointerId: number;
  start: StackBrowserMarqueePoint;
  current: StackBrowserMarqueePoint;
  additive: boolean;
  baseSelection: string[];
  folderPath: string;
};

const TYPE_TO_SELECT_RESET_MS = 700;

/** Row selection by mouse, keyboard and type-ahead, plus the rubber-band (marquee) gesture. */
export class SelectionController {
  marquee = $state.raw<MarqueeSelection | null>(null);
  marqueeRect = $derived(this.marquee ? stackBrowserMarqueeRect(this.marquee.start, this.marquee.current) : null);

  private typeToSelectBuffer = '';
  private typeToSelectTimer: number | null = null;
  private autoscrollFrame: number | null = null;

  constructor(private readonly core: StackPopupCore) {}

  dispose(): void {
    if (this.typeToSelectTimer !== null) window.clearTimeout(this.typeToSelectTimer);
    this.stopAutoscroll();
  }

  // ----- click and keyboard -----

  selectFromMouse = (event: MouseEvent, entry: StackEntry): void => {
    const core = this.core;
    if (core.hasRetainedRows) return;
    const mode = event.shiftKey ? 'range' : event.ctrlKey || event.metaKey ? 'toggle' : 'single';
    core.view = selectStackEntry(core.view, entry.path, mode);
  };

  selectByIndex(index: number, range = false): void {
    const core = this.core;
    if (core.hasRetainedRows) return;
    const entries = core.entries;
    const normalizedIndex = Math.max(0, Math.min(entries.length - 1, index));
    const entry = entries[normalizedIndex];
    if (entry) {
      core.view = selectStackEntry(core.view, entry.path, range ? 'range' : 'single');
      this.scrollIndexIntoView(normalizedIndex);
    }
  }

  selectedIndex(): number {
    return this.core.entries.findIndex((entry) => entry.path === this.core.view.selectedPath);
  }

  selectAdjacent(direction: 1 | -1): void {
    const core = this.core;
    if (core.hasRetainedRows) return;
    const entries = core.view.entries;
    const idx = entries.findIndex((entry) => entry.path === core.view.selectedPath);
    let next = idx;
    if (next === -1) next = direction === 1 ? 0 : entries.length - 1;
    else next = Math.max(0, Math.min(entries.length - 1, idx + direction));
    const entry = entries[next];
    if (entry) {
      core.view = selectStackEntry(core.view, entry.path);
      this.scrollIndexIntoView(next);
    }
  }

  typeToSelect(key: string): void {
    const core = this.core;
    if (core.hasRetainedRows) return;
    if (this.typeToSelectTimer !== null) window.clearTimeout(this.typeToSelectTimer);
    this.typeToSelectBuffer += key;
    this.typeToSelectTimer = window.setTimeout(() => {
      this.typeToSelectBuffer = '';
      this.typeToSelectTimer = null;
    }, TYPE_TO_SELECT_RESET_MS);
    const path = findTypeToSelectPath(core.entries, this.typeToSelectBuffer, core.view.selectedPath);
    if (path) {
      core.view = selectStackEntry(core.view, path);
      this.scrollIndexIntoView(core.entries.findIndex((entry) => entry.path === path));
    }
  }

  scrollIndexIntoView(index: number): void {
    const core = this.core;
    const body = core.dom.detailsBody;
    if (!body || index < 0 || !core.entries.length) return;
    const viewport = core.c.viewport;
    const viewportHeight = viewport.height || body.getBoundingClientRect().height;
    const nextScrollTop = stackBrowserScrollTopForIndex(index, body.scrollTop, viewportHeight, core.entries.length);
    if (nextScrollTop !== body.scrollTop) {
      body.scrollTop = nextScrollTop;
      viewport.syncAfterProgrammaticScroll(nextScrollTop, viewportHeight);
    }
  }

  // ----- marquee -----

  private isScrollbarTarget(event: PointerEvent): boolean {
    const body = this.core.dom.detailsBody;
    if (!body || event.target !== body) return false;
    if (body.scrollHeight <= body.clientHeight) return false;
    return event.offsetX >= body.clientWidth;
  }

  private isStartTarget(target: EventTarget | null): boolean {
    if (!(target instanceof Element)) return false;
    const dom = this.core.dom;
    return classifyStackMarqueeStartTarget({
      self: target === dom.detailsBody || target === dom.surface,
      closest: (selector) => Boolean(target.closest(selector))
    }) !== 'blocked';
  }

  beginMarquee = (event: PointerEvent): void => {
    const core = this.core;
    const dom = core.dom;
    if (
      event.button !== 0 || core.hasRetainedRows || !dom.detailsGrid || !dom.detailsBody ||
      this.isScrollbarTarget(event) || !this.isStartTarget(event.target)
    ) return;

    core.c.menus.closeMenus();
    event.preventDefault();
    event.stopPropagation();
    const start = { x: event.clientX, y: event.clientY };
    this.marquee = {
      pointerId: event.pointerId,
      start,
      current: start,
      additive: event.ctrlKey || event.metaKey,
      baseSelection: [...core.selectedPaths],
      folderPath: core.currentPath
    };
    try {
      dom.detailsGrid.setPointerCapture(event.pointerId);
    } catch {
      this.marquee = null;
      return;
    }
    this.updateMarquee();
  };

  moveMarquee = (event: PointerEvent): void => {
    if (!this.marquee || event.pointerId !== this.marquee.pointerId) return;
    event.preventDefault();
    this.marquee = { ...this.marquee, current: { x: event.clientX, y: event.clientY } };
    this.updateMarquee();
    this.scheduleAutoscroll(event.clientY);
  };

  endMarquee = (event: PointerEvent): void => {
    if (!this.marquee || event.pointerId !== this.marquee.pointerId) return;
    event.preventDefault();
    const dom = this.core.dom;
    try {
      if (dom.detailsGrid?.hasPointerCapture(event.pointerId)) dom.detailsGrid.releasePointerCapture(event.pointerId);
      else if (dom.detailsBody?.hasPointerCapture(event.pointerId)) dom.detailsBody.releasePointerCapture(event.pointerId);
    } finally {
      this.stopAutoscroll();
      this.marquee = null;
    }
  };

  private updateMarquee(): void {
    const core = this.core;
    const marquee = this.marquee;
    const body = core.dom.detailsBody;
    if (!marquee || !body || marquee.folderPath !== core.currentPath) {
      this.marquee = null;
      this.stopAutoscroll();
      return;
    }
    const rect = stackBrowserMarqueeRect(marquee.start, marquee.current);
    const bounds = body.getBoundingClientRect();
    const selected = stackBrowserMarqueeSelectedVirtualPaths(
      core.entries.map((entry) => entry.path),
      rect,
      {
        rowHeight: core.c.viewport.virtualWindow.rowHeight,
        rowLeft: bounds.left,
        rowRight: bounds.right,
        viewportTop: bounds.top,
        scrollTop: body.scrollTop,
        existingSelection: marquee.additive ? marquee.baseSelection : undefined,
        additive: marquee.additive
      }
    );
    core.view = selectStackEntryPaths(core.view, selected);
  }

  private scheduleAutoscroll(pointerY: number): void {
    const body = this.core.dom.detailsBody;
    if (!body) return;
    const bounds = body.getBoundingClientRect();
    const edgeSize = 32;
    const maxStep = 18;
    let step = 0;
    if (pointerY < bounds.top + edgeSize) {
      step = -Math.ceil(maxStep * (1 - Math.max(0, pointerY - bounds.top) / edgeSize));
    } else if (pointerY > bounds.bottom - edgeSize) {
      step = Math.ceil(maxStep * (1 - Math.max(0, bounds.bottom - pointerY) / edgeSize));
    }
    if (!step) {
      this.stopAutoscroll();
      return;
    }
    if (this.autoscrollFrame !== null) return;
    this.autoscrollFrame = window.requestAnimationFrame(() => {
      this.autoscrollFrame = null;
      const liveBody = this.core.dom.detailsBody;
      if (!this.marquee || !liveBody) return;
      liveBody.scrollTop += step;
      this.core.c.viewport.handleScroll();
      this.updateMarquee();
      if (this.marquee) this.scheduleAutoscroll(this.marquee.current.y);
    });
  }

  private stopAutoscroll(): void {
    if (this.autoscrollFrame !== null) {
      window.cancelAnimationFrame(this.autoscrollFrame);
      this.autoscrollFrame = null;
    }
  }
}
