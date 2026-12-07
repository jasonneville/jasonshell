import { tick, untrack } from 'svelte';
import { STACK_BROWSER_ROW_HEIGHT_PX, stackBrowserVirtualWindow } from './viewModel';
import type { StackPopupCore } from './popupCore.svelte';

type Checkpoint = { path: string; search: string; scrollTop: number; height: number };

/**
 * The folder body's scroll viewport: the virtual row window, the scroll checkpoint kept across
 * editor/Git panes, folder search, and grid focus. The window is derived from the scrolled-to row,
 * not the raw pixel offset, so scrolling inside one row height recomputes nothing.
 */
export class ViewportController {
  private readonly core: StackPopupCore;

  scrollTop = $state(0);
  height = $state(0);

  private readonly firstRow = $derived(Math.floor(Math.max(0, Number.isFinite(this.scrollTop) ? this.scrollTop : 0) / STACK_BROWSER_ROW_HEIGHT_PX));
  readonly virtualWindow = $derived.by(() =>
    stackBrowserVirtualWindow(this.core.visibleEntries, this.firstRow * STACK_BROWSER_ROW_HEIGHT_PX, this.height)
  );

  private checkpoint: Checkpoint | null = null;

  constructor(core: StackPopupCore) {
    this.core = core;
  }

  // ----- focus -----

  focusGrid(): void {
    const core = this.core;
    window.requestAnimationFrame(() => {
      if (!core.rowMenu && !core.backgroundMenu) core.dom.detailsGrid?.focus({ preventScroll: true });
    });
  }

  focusGridAfterPageAppend(): void {
    const grid = this.core.dom.detailsGrid;
    if (!grid) return;
    const active = document.activeElement;
    if (active && (active === grid || grid.contains(active))) return;
    this.focusGrid();
  }

  // ----- scroll tracking -----

  /** Remember where the list was before an editor or Git pane replaces it. */
  captureCheckpoint(): void {
    const core = this.core;
    const body = core.dom.detailsBody;
    if (core.editorPath || core.gitStatusPopupOpen || !body) return;
    // Spread keeps its own horizontal scroll; never carry its offsets into the Details checkpoint.
    if (core.c.spread.active) {
      this.checkpoint = null;
      return;
    }
    this.scrollTop = body.scrollTop;
    this.height = body.getBoundingClientRect().height;
    this.checkpoint = { path: core.currentPath, search: core.searchQuery, scrollTop: this.scrollTop, height: this.height };
  }

  /** Svelte attachment for the folder body: re-apply a captured checkpoint when the list comes back. */
  restoreCheckpoint = (node: HTMLElement) => {
    return untrack(() => {
      const core = this.core;
      const checkpoint = this.checkpoint;
      if (!checkpoint || checkpoint.path !== core.currentPath || checkpoint.search !== core.searchQuery) {
        this.checkpoint = null;
        return;
      }
      this.scrollTop = checkpoint.scrollTop;
      this.height = checkpoint.height;
      // Let virtual spacers mount before applying the real DOM scroll offset.
      let cancelled = false;
      void tick().then(() => {
        if (this.checkpoint !== checkpoint) return;
        if (cancelled || checkpoint.path !== core.currentPath || checkpoint.search !== core.searchQuery) {
          // Abandoned restoration must not keep the destination viewport blocked.
          // Only release this callback's checkpoint, never a newer capture.
          this.checkpoint = null;
          return;
        }
        node.scrollTop = checkpoint.scrollTop;
        this.height = node.getBoundingClientRect().height;
        this.checkpoint = null;
        this.emitWindowChanged();
      });
      return () => { cancelled = true; };
    });
  };

  /** Re-measure the body after layout settles (new rows, resize). */
  updateSoon(): void {
    const core = this.core;
    window.requestAnimationFrame(() => {
      if (core.editorPath || core.gitStatusPopupOpen || this.checkpoint) return;
      const body = core.dom.detailsBody;
      if (!body) {
        this.scrollTop = 0;
        this.height = 0;
        this.emitWindowChanged();
        return;
      }
      this.scrollTop = body.scrollTop;
      this.height = body.getBoundingClientRect().height;
      this.emitWindowChanged();
    });
  }

  handleScroll = (): void => {
    const core = this.core;
    if (core.editorPath || core.gitStatusPopupOpen || this.checkpoint) return;
    const body = core.dom.detailsBody;
    this.scrollTop = body?.scrollTop ?? 0;
    this.height = body?.getBoundingClientRect().height ?? 0;
    this.emitWindowChanged();
  };

  /** Set the tracked offsets after a programmatic scroll (keyboard selection). */
  syncAfterProgrammaticScroll(scrollTop: number, height: number): void {
    this.scrollTop = scrollTop;
    this.height = height;
  }

  /** Prioritise icons for the rows on screen (no window event: nothing consumed it). */
  emitWindowChanged(): void {
    const core = this.core;
    core.c.icons.promoteVisible(core.currentPath, core.folderLoadSequence);
  }

  // ----- search -----

  private resetScrollForSearch(): void {
    this.checkpoint = null;
    this.scrollTop = 0;
    const body = this.core.dom.detailsBody;
    if (body) body.scrollTop = 0;
  }

  handleSearchInput = async (event: Event): Promise<void> => {
    const input = event.currentTarget as HTMLInputElement;
    this.core.searchQuery = input.value;
    this.resetScrollForSearch();
    this.core.c.spread.afterQueryChange();
    await tick();
    this.emitWindowChanged();
  };

  handleSearchKeydown = (event: KeyboardEvent): void => {
    const input = event.currentTarget as HTMLInputElement;
    if (event.key === 'Escape') {
      event.preventDefault();
      input.blur();
    }
    event.stopPropagation();
  };

  clearSearch = async (): Promise<void> => {
    this.checkpoint = null;
    this.core.searchQuery = '';
    this.scrollTop = 0;
    const body = this.core.dom.detailsBody;
    if (body) body.scrollTop = 0;
    this.core.c.spread.afterQueryChange();
    await tick();
    this.emitWindowChanged();
    this.core.dom.searchInput?.focus();
  };
}
