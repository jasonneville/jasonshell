import type { StackEntry } from '../../lib/stackPopup';
import type { StackPopupCore } from './popupCore.svelte';

/** Same open delay as src/ui/Tooltip.svelte. */
export const SPREAD_HOVER_OPEN_DELAY_MS = 500;
/** Crossing the 1px gap between two cells keeps the open card instead of closing and re-delaying it. */
const GAP_GRACE_MS = 120;
const GAP_PX = 6;
const EDGE_PX = 4;
const CELL_SELECTOR = '.stack-spread-cell[data-stack-entry-path]';

type Shown = { path: string; list: string; anchor: DOMRect };

function cellOf(target: EventTarget | null): HTMLElement | null {
  return target instanceof Element ? target.closest<HTMLElement>(CELL_SELECTOR) : null;
}

/**
 * The one shared Spread hover card: a pointer-only, aria-hidden summary of the hovered cell (the inspector already
 * describes the lead for keyboard and AT users). Listeners are delegated on the Spread scroller (`track`); the card
 * shows only for the list it opened on, so a filter, sort, navigation or an added/removed item (`listKey`) drops it, as do retained rows and leaving Spread. `open`/`hide` are public seams for tests.
 */
export class SpreadHoverCard {
  private readonly core: StackPopupCore;
  private shown = $state.raw<Shown | null>(null);
  private timer: ReturnType<typeof setTimeout> | null = null;
  private pendingPath: string | null = null;
  /** The cell a press started on: it does not reopen until the pointer enters another cell (drag, marquee). */
  private pressedPath: string | null = null;

  constructor(core: StackPopupCore) {
    this.core = core;
  }

  /** Identity of the listed items and their order. Not the visibleEntries array itself: icon/Git hydration rebuilds
   *  it without moving any cell. */
  private listKey(): string {
    const core = this.core;
    return [core.currentPath, core.searchQuery, core.view.sortColumn, core.view.sortDirection, core.visibleEntries.length].join('|');
  }

  /** The entry the card describes, or null when it is not shown. */
  readonly entry = $derived.by<StackEntry | null>(() => {
    const shown = this.shown;
    const core = this.core;
    if (!shown || shown.list !== this.listKey() || core.hasRetainedRows || !core.c.spread.active) return null;
    return core.visibleEntries.find((entry) => entry.path === shown.path) ?? null;
  });

  private clearTimer(): void {
    if (this.timer !== null) clearTimeout(this.timer);
    this.timer = null;
    this.pendingPath = null;
  }

  /** Show the card for `path` next to `cell` now (no delay). Retained (disabled) rows never open it. */
  open(path: string, cell: Element): void {
    this.clearTimer();
    if (this.core.hasRetainedRows || cell.getAttribute('aria-disabled') === 'true') {
      this.shown = null;
      return;
    }
    this.shown = { path, list: this.listKey(), anchor: cell.getBoundingClientRect() };
  }

  hide = (): void => {
    this.clearTimer();
    this.shown = null;
  };

  private handleOver(event: PointerEvent): void {
    // No card while a button is held (drag, marquee).
    if (event.buttons || this.core.c.selection.marquee) {
      this.hide();
      return;
    }
    const cell = cellOf(event.target);
    if (!cell) return;
    const path = cell.dataset.stackEntryPath ?? '';
    if (path === this.pressedPath) return;
    this.pressedPath = null;
    if (this.entry) {
      // Open: another cell swaps at once; the same cell just cancels a pending gap-grace close.
      if (this.shown?.path !== path) this.open(path, cell);
      else this.clearTimer();
      return;
    }
    if (this.pendingPath === path) return;
    this.clearTimer();
    if (this.core.hasRetainedRows || cell.getAttribute('aria-disabled') === 'true') return;
    const list = this.listKey();
    this.pendingPath = path;
    this.timer = setTimeout(() => {
      this.timer = null;
      this.pendingPath = null;
      if (list === this.listKey() && cell.isConnected) this.open(path, cell);
    }, SPREAD_HOVER_OPEN_DELAY_MS);
  }

  private handleOut(event: PointerEvent, body: HTMLElement): void {
    const to = event.relatedTarget instanceof Element ? event.relatedTarget : null;
    const toCell = cellOf(to);
    if (!toCell && !(to && body.contains(to))) this.pressedPath = null; // left the grid
    if (toCell) return; // the next cell's pointerover takes over (same cell: a move between its children)
    if (to && body.contains(to) && this.entry) {
      // A gap inside the grid: close soon unless another cell is entered first.
      this.clearTimer();
      this.timer = setTimeout(this.hide, GAP_GRACE_MS);
      return;
    }
    this.hide();
  }

  /** Svelte attachment for the Spread scroller: delegated hover tracking plus every dismiss trigger. */
  track = (body: HTMLElement) => {
    const over = (event: PointerEvent) => this.handleOver(event);
    const out = (event: PointerEvent) => this.handleOut(event, body);
    // Escape closes the card but is not consumed: it still clears the filter, then closes the popup.
    const keydown = (event: KeyboardEvent) => { if (event.key === 'Escape') this.hide(); };
    body.addEventListener('pointerover', over);
    body.addEventListener('pointerout', out);
    const down = (event: PointerEvent) => {
      this.hide();
      this.pressedPath = cellOf(event.target)?.dataset.stackEntryPath ?? null;
    };
    body.addEventListener('pointerdown', down, true);
    body.addEventListener('contextmenu', this.hide, true);
    body.addEventListener('scroll', this.hide, { passive: true });
    window.addEventListener('keydown', keydown, true);
    window.addEventListener('resize', this.hide);
    return () => {
      body.removeEventListener('pointerover', over);
      body.removeEventListener('pointerout', out);
      body.removeEventListener('pointerdown', down, true);
      body.removeEventListener('contextmenu', this.hide, true);
      body.removeEventListener('scroll', this.hide);
      window.removeEventListener('keydown', keydown, true);
      window.removeEventListener('resize', this.hide);
      this.hide();
    };
  };

  /**
   * Svelte attachment for the card: below the cell (left-aligned) when it fits, else above, else beside it;
   * clamped to the viewport and never over the cell.
   */
  place = (node: HTMLElement) => {
    const anchor = this.shown?.anchor;
    if (!anchor) return;
    const width = node.offsetWidth;
    const height = node.offsetHeight;
    const viewWidth = window.innerWidth;
    const viewHeight = window.innerHeight;
    const clamp = (value: number, max: number) => Math.max(EDGE_PX, Math.min(value, max - EDGE_PX));
    let left: number;
    let top: number;
    if (anchor.bottom + GAP_PX + height <= viewHeight - EDGE_PX) {
      top = anchor.bottom + GAP_PX;
      left = clamp(anchor.left, viewWidth - width);
    } else if (anchor.top - GAP_PX - height >= EDGE_PX) {
      top = anchor.top - GAP_PX - height;
      left = clamp(anchor.left, viewWidth - width);
    } else {
      top = clamp(anchor.top, viewHeight - height);
      left = anchor.right + GAP_PX + width <= viewWidth - EDGE_PX ? anchor.right + GAP_PX : Math.max(EDGE_PX, anchor.left - GAP_PX - width);
    }
    node.style.left = `${Math.round(left)}px`;
    node.style.top = `${Math.round(top)}px`;
  };
}
