import { flushSync, untrack } from 'svelte';
import type { StackEntry } from '../../lib/stackPopup';
import { selectStackEntry, type StackPopupViewState, type StackSortColumn } from '../../lib/stackPopupState';
import { stackAttributeLabels, stackGitStatusFromIndex, type StackGitStatusIndex } from '../../lib/stackRowDisplay';
import {
  STACK_SPREAD_MOVE_KEYS,
  stackSpreadAutoFits,
  stackSpreadLayout,
  stackSpreadMarqueeIndexes,
  stackSpreadMove,
  stackSpreadRowsPerColumn,
  stackSpreadVisibleColumns,
  type StackSpreadMoveKey,
  type StackSpreadRect
} from '../../lib/stackSpreadLayout';
import { STACK_BROWSER_ROW_HEIGHT_PX } from './viewModel';
import type { StackPopupCore } from './popupCore.svelte';

export type StackViewMode = 'auto' | 'spread' | 'details';
export type StackSpreadColumn = { index: number; width: number; items: Array<{ entry: StackEntry; index: number }> };

/** One Spread cell is one Details row tall (the .stack-spread-row CSS height matches). */
export const STACK_SPREAD_CELL_HEIGHT_PX = STACK_BROWSER_ROW_HEIGHT_PX;
const COLUMN_MIN_PX = 144;
const COLUMN_MAX_PX = 288;
/** Space around a name inside a column: cell inline padding (2 x 8), icon (16), icon gap (6), column gap (4). */
const CELL_CHROME_PX = 42;
const GIT_MARK_PX = 18;
const ATTRIBUTE_BADGE_PX = 52;
/** The Spread panel border (1px each side) sits between the view host and the scroller. */
const PANEL_BORDER_PX = 2;
/** Inspector strip height when it has not been measured yet: --js-control-md. */
const INSPECTOR_FALLBACK_PX = 28;
const OVERSCAN_COLUMNS = 2;
const FALLBACK_CHAR_PX = 7.4;
const FALLBACK_FONT_PX = 13;

type MeasureContext = { font: string; measureText(text: string): { width: number } };

function cssPixels(value: string, fallback: number): number {
  const parsed = Number.parseFloat(value);
  return Number.isFinite(parsed) && parsed > 0 ? parsed : fallback;
}

/** Name widths for column sizing: canvas text metrics where available, a character estimate otherwise. */
class NameMeter {
  private context: MeasureContext | null | undefined;
  private family = 'sans-serif';
  private size = FALLBACK_FONT_PX;
  private readonly cache = new Map<string, number>();

  configure(family: string, size: number): boolean {
    if (family === this.family && size === this.size) return false;
    this.family = family || 'sans-serif';
    this.size = size;
    this.cache.clear();
    return true;
  }

  private contextFor(): MeasureContext | null {
    if (this.context !== undefined) return this.context;
    try {
      this.context = typeof OffscreenCanvas === 'function' ? (new OffscreenCanvas(1, 1).getContext('2d') as MeasureContext | null) : null;
    } catch {
      this.context = null;
    }
    return this.context;
  }

  width(text: string, strong: boolean): number {
    const key = `${strong ? 1 : 0}${text}`;
    const cached = this.cache.get(key);
    if (cached !== undefined) return cached;
    const context = this.contextFor();
    let width: number;
    if (context) {
      context.font = `${strong ? 600 : 400} ${this.size}px ${this.family}`;
      width = context.measureText(text).width;
    } else {
      width = text.length * FALLBACK_CHAR_PX * (this.size / FALLBACK_FONT_PX) * (strong ? 1.06 : 1);
    }
    if (this.cache.size > 20000) this.cache.clear();
    this.cache.set(key, width);
    return width;
  }
}

/**
 * Spread view state for one popup instance: the Auto/Spread/Details choice (in memory, never persisted),
 * the measured geometry, the column-major layout and its column window, plus the Spread-only keyboard,
 * live type-to-filter, range selection and marquee hit testing. Details keeps its own controllers untouched.
 */
export class SpreadController {
  private readonly core: StackPopupCore;

  mode = $state<StackViewMode>('auto');

  hostWidth = $state(0);
  hostHeight = $state(0);
  bodyWidth = $state(0);
  /** Outer (border-box) height of the scroller: unlike clientHeight it does not shrink when the horizontal
   *  scrollbar appears, so the row count cannot flip-flop as overflow toggles the scrollbar. */
  bodyHeight = $state(0);
  /** Height the horizontal scrollbar takes: measured while one is shown, else a one-time probe (0 for overlay scrollbars). */
  private scrollbarHeight = $state(0);
  private scrollbarProbe: number | null = null;
  scrollLeft = $state(0);
  private inspectorHeight = $state(INSPECTOR_FALLBACK_PX);
  /** The host has been measured at least once (possibly as 0x0): Auto can decide. */
  hostMeasured = $state(false);
  /** Grid typing latches Auto on Spread so editing the filter never swaps the view under the caret. */
  private latched = $state(false);
  /** A size/modified sort chosen from the Spread "Sort by" bar while in Auto: Auto may keep Spread for it
   *  (the width fit test still applies). Any other sort (Details headers included) and an explicit mode choice clear it. */
  private sortBypass = $state(false);
  private fontVersion = $state(0);

  private readonly meter = new NameMeter();
  private bodyEl: HTMLDivElement | null = null;
  private scrollPath: string | null = null;
  private lastAutoFit: boolean | null = null;

  constructor(core: StackPopupCore) {
    this.core = core;
  }

  private readonly estimatedBodyHeight = $derived(this.hostHeight - PANEL_BORDER_PX - this.inspectorHeight);
  private readonly autoRows = $derived(stackSpreadRowsPerColumn(this.estimatedBodyHeight, STACK_SPREAD_CELL_HEIGHT_PX));

  /**
   * Auto shows Spread only for a name/type sort (or a size/modified sort picked from the Spread sort bar)
   * whose whole filtered list fits the measured width.
   * null = undecided (not measured yet, or the first folder is still loading): the body shows a loading state.
   */
  readonly autoFits = $derived.by<boolean | null>(() => {
    const core = this.core;
    if (!this.hostMeasured) return null;
    const measured = this.hostWidth > 0 && this.hostHeight > 0 && this.estimatedBodyHeight > 0;
    // A folder load in flight keeps the previous choice so navigating does not flash the other view.
    if (measured && core.loadingPath && !core.entries.length) return untrack(() => this.lastAutoFit);
    const sort = core.view.sortColumn;
    const width = this.hostWidth - PANEL_BORDER_PX;
    let fits = false;
    if ((sort === 'name' || sort === 'type' || this.sortBypass) && measured) {
      const entries = core.visibleEntries;
      const rows = this.autoRows;
      fits = Math.ceil(entries.length / rows) * COLUMN_MIN_PX <= width && stackSpreadAutoFits(this.columnWidthsFor(entries, rows), width);
    }
    this.lastAutoFit = fits;
    return fits;
  });

  readonly resolved = $derived.by<'spread' | 'details' | 'pending'>(() => {
    if (this.mode !== 'auto') return this.mode;
    if (this.latched) return 'spread';
    const fits = this.autoFits;
    return fits === null ? 'pending' : fits ? 'spread' : 'details';
  });
  /** Spread is the list on screen (no editor or Git pane replacing it). */
  readonly active = $derived.by(() => this.resolved === 'spread' && !this.core.editorPath && !this.core.gitStatusPopupOpen);

  /*
   * Rows are a function of the current size only (no history, so no flip-flop): with every row the outer height
   * allows, do the columns overflow the width? If not, use them (this is exactly Auto's fit test). If they do, the
   * horizontal scrollbar will show, so drop the rows it would cover.
   */
  private readonly outerBodyHeight = $derived(this.bodyHeight > 0 ? this.bodyHeight : this.estimatedBodyHeight);
  private readonly viewportWidth = $derived(this.bodyWidth > 0 ? this.bodyWidth : this.hostWidth - PANEL_BORDER_PX);
  private readonly fullRows = $derived(stackSpreadRowsPerColumn(this.outerBodyHeight, STACK_SPREAD_CELL_HEIGHT_PX));
  private readonly fullWidths = $derived.by(() => this.columnWidthsFor(this.core.visibleEntries, this.fullRows));
  readonly overflows = $derived.by(() => !stackSpreadAutoFits(this.fullWidths, this.viewportWidth));
  readonly rows = $derived.by(() =>
    this.overflows ? stackSpreadRowsPerColumn(this.outerBodyHeight - this.scrollbarHeight, STACK_SPREAD_CELL_HEIGHT_PX) : this.fullRows
  );
  readonly layout = $derived.by(() => stackSpreadLayout(this.core.visibleEntries.length, this.rows));
  readonly columnWidths = $derived.by(() => (this.rows === this.fullRows ? this.fullWidths : this.columnWidthsFor(this.core.visibleEntries, this.rows)));
  private readonly columnWindow = $derived(
    stackSpreadVisibleColumns(this.columnWidths, this.scrollLeft, this.bodyWidth > 0 ? this.bodyWidth : this.hostWidth - PANEL_BORDER_PX, OVERSCAN_COLUMNS)
  );
  // Primitives: scrolling within the same column window changes none of these, so the columns are not rebuilt.
  private readonly windowStart = $derived(this.columnWindow.start);
  private readonly windowEnd = $derived(this.columnWindow.end);
  readonly beforeWidth = $derived(this.columnWindow.beforeWidth);
  readonly afterWidth = $derived(this.columnWindow.afterWidth);
  readonly columns = $derived.by<StackSpreadColumn[]>(() => {
    const entries = this.core.visibleEntries;
    const rows = this.layout.rowsPerColumn;
    const start = this.windowStart;
    const end = this.windowEnd;
    const columns: StackSpreadColumn[] = [];
    for (let column = start; column < end; column++) {
      const items: StackSpreadColumn['items'] = [];
      for (let index = column * rows; index < Math.min(entries.length, (column + 1) * rows); index++) items.push({ entry: entries[index], index });
      columns.push({ index: column, width: this.columnWidths[column], items });
    }
    return columns;
  });
  readonly filtered = $derived.by(() => this.core.searchQuery.trim().length > 0);

  setMode(mode: StackViewMode): void {
    if (this.mode === mode) return;
    this.mode = mode;
    this.latched = false;
    this.sortBypass = false;
  }

  /**
   * Sort from the Spread "Sort by" bar: the shared Details sort (same state, order and aria-sort), plus the Auto
   * bypass for size/modified so the bar does not swap the view out from under the click. The shared sort
   * clears the bypass on every call, so name/type (accepted by Auto anyway) and any Details-header sort drop it.
   * Focus stays on the sort button (in the grid, typing would start filtering).
   */
  sortBy(column: StackSortColumn): void {
    this.core.c.listing.sortBy(column, { focusGrid: false }); // clears the bypass first
    if (this.mode === 'auto' && (column === 'size' || column === 'modified')) this.sortBypass = true;
  }

  /** Called by every shared sort (Details headers included), so a bypass never outlives the Spread-bar click. */
  clearSortBypass(): void {
    this.sortBypass = false;
  }

  /** Entries currently rendered as cells (icon hydration promotes these first). */
  renderedEntries(): StackEntry[] {
    return this.columns.flatMap((column) => column.items.map((item) => item.entry));
  }

  // ----- geometry -----

  private entryWidth(entry: StackEntry, gitIndex: StackGitStatusIndex | null): number {
    const folder = entry.entryType === 'Folder';
    let width = this.meter.width(entry.name, folder) + CELL_CHROME_PX;
    if (gitIndex && stackGitStatusFromIndex(gitIndex, entry)) width += GIT_MARK_PX;
    width += stackAttributeLabels(entry).length * ATTRIBUTE_BADGE_PX;
    return width;
  }

  private gitIndex(): StackGitStatusIndex | null {
    return this.core.c?.git?.statusIndex ?? null;
  }

  private columnWidthsFor(entries: readonly StackEntry[], rows: number): number[] {
    void this.fontVersion;
    const gitIndex = this.gitIndex();
    const widths: number[] = [];
    for (let start = 0; start < entries.length; start += rows) {
      let widest = 0;
      const end = Math.min(entries.length, start + rows);
      for (let index = start; index < end; index++) widest = Math.max(widest, this.entryWidth(entries[index], gitIndex));
      widths.push(Math.min(COLUMN_MAX_PX, Math.max(COLUMN_MIN_PX, Math.ceil(widest))));
    }
    return widths;
  }

  /** Svelte attachment for [data-stack-view-host]: measured on mount, on resize and by ResizeObserver. */
  observeHost = (node: HTMLElement) => untrack(() => {
    const measure = () => {
      const rect = node.getBoundingClientRect();
      this.hostWidth = rect.width;
      this.hostHeight = rect.height;
      this.hostMeasured = true;
      const style = getComputedStyle(node);
      this.inspectorHeight = cssPixels(style.getPropertyValue('--js-control-md'), INSPECTOR_FALLBACK_PX);
      if (this.meter.configure(style.fontFamily, cssPixels(style.getPropertyValue('--js-text-body'), FALLBACK_FONT_PX))) this.fontVersion += 1;
    };
    measure();
    const observer = typeof ResizeObserver === 'function' ? new ResizeObserver(measure) : null;
    observer?.observe(node);
    window.addEventListener('resize', measure);
    return () => {
      observer?.disconnect();
      window.removeEventListener('resize', measure);
    };
  });

  /** Svelte attachment for the Spread scroller: measures it, restores or resets its scroll, reveals the lead. */
  observeBody = (node: HTMLDivElement) => untrack(() => {
    this.bodyEl = node;
    const measure = () => {
      this.bodyWidth = node.clientWidth;
      this.bodyHeight = this.outerHeight(node);
      this.measureScrollbar(node);
    };
    measure();
    if (this.scrollPath === this.core.currentPath) node.scrollLeft = this.scrollLeft;
    else this.resetScroll();
    const observer = typeof ResizeObserver === 'function' ? new ResizeObserver(measure) : null;
    observer?.observe(node);
    window.addEventListener('resize', measure);
    // Wheel: vertical deltas scroll the columns horizontally (non-passive so the page does not scroll).
    const wheel = (event: WheelEvent) => this.handleWheel(event);
    node.addEventListener('wheel', wheel, { passive: false });
    // Focus leaving the grid with an empty query ends a grid-typing latch.
    const focusout = (event: FocusEvent) => {
      if (!node.contains(event.relatedTarget as Node | null) && !this.core.searchQuery) this.latched = false;
    };
    node.addEventListener('focusout', focusout);
    window.requestAnimationFrame(() => { if (this.bodyEl === node) this.revealLead(); });
    return () => {
      observer?.disconnect();
      window.removeEventListener('resize', measure);
      node.removeEventListener('wheel', wheel);
      node.removeEventListener('focusout', focusout);
      if (this.bodyEl === node) this.bodyEl = null;
    };
  });

  private measureScrollbar(node: HTMLElement): void {
    if (this.scrollbarProbe === null) {
      // One-time probe in the scroller (so it inherits the themed scrollbar width).
      const probe = document.createElement('div');
      probe.style.cssText = 'position:absolute;visibility:hidden;pointer-events:none;overflow-x:scroll;width:64px;height:64px;left:0;top:0';
      node.appendChild(probe);
      this.scrollbarProbe = Math.max(0, probe.offsetHeight - probe.clientHeight);
      probe.remove();
    }
    const shown = (node.offsetHeight || 0) - node.clientHeight;
    this.scrollbarHeight = node.offsetHeight > 0 && shown > 0 ? shown : this.scrollbarProbe;
  }

  private outerHeight(node: HTMLElement): number {
    return node.offsetHeight || node.getBoundingClientRect().height;
  }

  /** A different folder starts at the first column. */
  syncFolder(path: string): void {
    if (this.scrollPath !== path) {
      this.resetScroll();
      this.latched = false;
    }
  }

  private resetScroll(): void {
    this.scrollPath = this.core.currentPath;
    this.scrollLeft = 0;
    if (this.bodyEl) this.bodyEl.scrollLeft = 0;
  }

  handleScroll = (): void => {
    const body = this.bodyEl;
    if (!body) return;
    this.scrollLeft = body.scrollLeft;
    this.bodyWidth = body.clientWidth;
    this.bodyHeight = this.outerHeight(body);
    this.measureScrollbar(body);
    this.core.c.viewport.emitWindowChanged();
  };

  private handleWheel(event: WheelEvent): void {
    const body = this.bodyEl;
    if (!body || event.ctrlKey || Math.abs(event.deltaY) <= Math.abs(event.deltaX)) return;
    if (body.scrollWidth <= body.clientWidth) return;
    const unit = event.deltaMode === 1 ? STACK_SPREAD_CELL_HEIGHT_PX : event.deltaMode === 2 ? body.clientWidth : 1;
    event.preventDefault();
    body.scrollLeft += event.deltaY * unit;
    this.handleScroll();
  }

  /** Scroll so the column holding flow index `index` is fully visible. */
  revealIndex(index: number): void {
    const body = this.bodyEl;
    if (!body || index < 0 || index >= this.layout.count) return;
    const column = Math.floor(index / this.layout.rowsPerColumn);
    let left = 0;
    for (let i = 0; i < column; i++) left += this.columnWidths[i];
    const right = left + (this.columnWidths[column] ?? 0);
    const viewport = body.clientWidth || this.bodyWidth;
    let next = body.scrollLeft;
    if (left < next) next = left;
    else if (viewport > 0 && right > next + viewport) next = right - viewport;
    if (next !== body.scrollLeft) {
      body.scrollLeft = next;
      this.scrollLeft = body.scrollLeft;
      this.core.c.viewport.emitWindowChanged();
    }
  }

  revealLead(): void {
    const lead = this.core.view.selectedPath;
    if (lead) this.revealIndex(this.leadIndex());
  }

  // ----- selection -----

  private leadIndex(): number {
    const lead = this.core.view.selectedPath;
    return lead ? this.core.visibleEntries.findIndex((entry) => entry.path === lead) : -1;
  }

  /** Range in flow (visible) order from the anchor; a deselected anchor falls back to the lead. */
  private rangeTo(path: string): StackPopupViewState {
    const view = this.core.view;
    const paths = this.core.visibleEntries.map((entry) => entry.path);
    const selected = this.core.selectedPathSet;
    const anchor = [view.selectionAnchorPath, view.selectedPath].find((candidate) => candidate && selected.has(candidate) && paths.includes(candidate));
    const from = anchor ? paths.indexOf(anchor) : -1;
    const to = paths.indexOf(path);
    if (from < 0 || to < 0) return selectStackEntry(view, path);
    return { ...view, selectedPath: path, selectedPaths: paths.slice(Math.min(from, to), Math.max(from, to) + 1), selectionAnchorPath: anchor ?? path };
  }

  selectFromMouse = (event: MouseEvent, entry: StackEntry): void => {
    if (this.core.hasRetainedRows) return;
    if (event.shiftKey) this.core.view = this.rangeTo(entry.path);
    else this.core.c.selection.selectFromMouse(event, entry);
  };

  private select(index: number, range: boolean): void {
    const core = this.core;
    const entry = core.visibleEntries[index];
    if (!entry || core.hasRetainedRows) return;
    const focusInGrid = this.focusInGrid();
    core.view = range ? this.rangeTo(entry.path) : selectStackEntry(core.view, entry.path);
    this.revealIndex(index);
    if (focusInGrid) this.focusLead();
  }

  private focusInGrid(): boolean {
    const body = this.bodyEl;
    const active = document.activeElement;
    return !!body && !!active && (active === body || body.contains(active));
  }

  /** Roving focus: the lead cell once rendered, else the grid itself. */
  private focusLead(): void {
    flushSync();
    const body = this.bodyEl;
    if (!body) return;
    const lead = this.core.view.selectedPath;
    for (const cell of body.querySelectorAll<HTMLElement>('.stack-spread-cell[data-stack-entry-path]')) {
      if (cell.dataset.stackEntryPath === lead) {
        cell.focus({ preventScroll: true });
        return;
      }
    }
    body.focus({ preventScroll: true });
  }

  /** Marquee rectangle in client coordinates -> selected paths, using column-major geometry (not row math). */
  marqueePaths(rect: StackSpreadRect, baseSelection: readonly string[], additive: boolean): string[] {
    const body = this.bodyEl;
    if (!body) return additive ? [...baseSelection] : [];
    const bounds = body.getBoundingClientRect();
    const originX = bounds.left + body.clientLeft - body.scrollLeft;
    const originY = bounds.top + body.clientTop;
    const content = { left: rect.left - originX, right: rect.right - originX, top: rect.top - originY, bottom: rect.bottom - originY };
    const entries = this.core.visibleEntries;
    const hits = stackSpreadMarqueeIndexes(content, this.layout, this.columnWidths, STACK_SPREAD_CELL_HEIGHT_PX).map((index) => entries[index].path);
    if (!additive) return hits;
    const seen = new Set(baseSelection);
    return [...baseSelection, ...hits.filter((path) => !seen.has(path))];
  }

  /** Horizontal marquee autoscroll step near the left/right edges (0 away from them). */
  autoscrollStep(pointerX: number): number {
    const body = this.bodyEl;
    if (!body) return 0;
    const bounds = body.getBoundingClientRect();
    const edge = 32;
    const maxStep = 24;
    if (pointerX < bounds.left + edge) return -Math.ceil(maxStep * (1 - Math.max(0, pointerX - bounds.left) / edge));
    if (pointerX > bounds.right - edge) return Math.ceil(maxStep * (1 - Math.max(0, bounds.right - pointerX) / edge));
    return 0;
  }

  scrollBy(step: number): void {
    const body = this.bodyEl;
    if (!body) return;
    body.scrollLeft += step;
    this.handleScroll();
  }

  isScrollbarTarget(event: PointerEvent): boolean {
    const body = this.bodyEl;
    return !!body && event.target === body && body.scrollWidth > body.clientWidth && event.offsetY >= body.clientHeight;
  }

  // ----- live type-to-filter -----

  private setQuery(value: string): void {
    // Typing in the grid holds Auto on Spread until the query is cleared and focus leaves the grid.
    if (this.mode === 'auto' && value) this.latched = true;
    this.core.searchQuery = value;
    this.afterQueryChange();
  }

  private focusInAnyGrid(): boolean {
    const grid = this.core.dom.detailsGrid;
    const active = document.activeElement;
    return !!grid && !!active && (active === grid || grid.contains(active));
  }

  /**
   * After the folder query changes (grid typing or the toolbar input): reset the Spread scroll, drop hidden
   * selections, keep a matching lead or take the top match. If the change flips the Auto view, focus that was
   * in the old grid moves to the new one.
   */
  afterQueryChange(): void {
    const core = this.core;
    const wasActive = this.active;
    const focusWasInGrid = this.focusInAnyGrid();
    this.scrollLeft = 0;
    if (this.bodyEl) this.bodyEl.scrollLeft = 0;
    if (!core.searchQuery && !focusWasInGrid) this.latched = false;
    flushSync();
    if (this.active) {
      this.reconcileSelection();
      flushSync();
      this.revealLead();
      if (focusWasInGrid) this.focusLead();
    } else if (wasActive && focusWasInGrid) {
      core.c.viewport.focusGrid();
    }
  }

  /** Spread just became the shown view (toggle, Auto flip or remount). */
  activated(): void {
    if (!this.active) return;
    this.reconcileSelection();
  }

  /**
   * While a filter hides items in Spread, the selection holds only visible items (so Delete/Cut/Copy never act
   * on hidden ones); a hidden or missing lead is replaced by the top match.
   */
  private reconcileSelection(): void {
    const core = this.core;
    if (!this.filtered || core.hasRetainedRows) return;
    const visible = core.visibleEntries;
    const visiblePaths = new Set(visible.map((entry) => entry.path));
    const view = core.view;
    const kept = view.selectedPaths.filter((path) => visiblePaths.has(path));
    const lead = view.selectedPath && kept.includes(view.selectedPath) ? view.selectedPath : null;
    if (!lead) {
      core.view = visible.length ? selectStackEntry(view, visible[0].path) : { ...view, selectedPath: null, selectedPaths: [], selectionAnchorPath: null };
      return;
    }
    if (kept.length === view.selectedPaths.length) return;
    const anchor = view.selectionAnchorPath && visiblePaths.has(view.selectionAnchorPath) ? view.selectionAnchorPath : lead;
    core.view = { ...view, selectedPaths: kept, selectedPath: lead, selectionAnchorPath: anchor };
  }

  private typingTarget(target: EventTarget | null): boolean {
    if (!(target instanceof Element)) return true;
    if (target === document.body || target === document.documentElement || target === this.core.dom.surface) return true;
    return !!this.bodyEl && this.bodyEl.contains(target);
  }

  /** Spread-only keys. Returns true when the key was consumed; anything else falls through to the shared shortcuts. */
  handleKeydown(event: KeyboardEvent): boolean {
    const core = this.core;
    if (!this.active) return false;
    const key = event.key;
    // Windows AltGr arrives as Ctrl+Alt with the AltGraph modifier state: it types characters, it is not a chord.
    const altGraph = typeof event.getModifierState === 'function' && event.getModifierState('AltGraph');
    const primary = (event.ctrlKey || event.metaKey) && !altGraph;
    const alt = event.altKey && !altGraph;
    if (key === 'Escape') {
      if (!core.searchQuery || core.createFolderDraft !== null || core.renameDraft !== null || core.rowMenu || core.backgroundMenu || core.c.menus.openWithOpen) return false;
      event.preventDefault();
      this.setQuery('');
      return true;
    }
    if (key === 'Backspace') {
      if (!core.searchQuery || primary || alt) return false;
      event.preventDefault();
      this.setQuery(core.searchQuery.slice(0, -1));
      return true;
    }
    if ((STACK_SPREAD_MOVE_KEYS as readonly string[]).includes(key) && !event.altKey && !primary) {
      event.preventDefault();
      this.select(stackSpreadMove(this.leadIndex(), key as StackSpreadMoveKey, this.layout), event.shiftKey);
      return true;
    }
    if (primary && !alt && !event.shiftKey && key.toLowerCase() === 'a' && this.filtered) {
      event.preventDefault();
      const paths = core.visibleEntries.map((entry) => entry.path);
      core.view = { ...core.view, selectedPath: paths[0] ?? null, selectedPaths: paths, selectionAnchorPath: paths[0] ?? null };
      return true;
    }
    if (!primary && !alt && key.length === 1 && !event.isComposing && this.typingTarget(event.target)) {
      event.preventDefault();
      if (key === ' ' && !core.searchQuery) return true;
      this.setQuery(core.searchQuery + key);
      return true;
    }
    return false;
  }
}
