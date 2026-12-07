import type { StackFolderListing } from '../../lib/stackPopup';
import {
  applyStackFolderListing,
  commitValidatedStackFolderListing,
  mergeStackFolderListings,
  stackSortHeaderState,
  updateStackSort,
  type StackSortColumn
} from '../../lib/stackPopupState';
import { operationErrorMessage } from './stackBrowserHelpers';
import type { StackBrowserApi } from './stackBrowserApi';
import type { StackPopupCore } from './popupCore.svelte';

type PendingRead = { sequence: number; promise: Promise<StackFolderListing> };

/**
 * Folder reads: paged loads that stream rows into the view, the typed-path load, refresh, and the
 * in-place refresh used after mutations and watcher events. Every read is fenced by the core's
 * `folderLoadSequence`, so only the newest navigation can commit rows or clear the loading state.
 */
export class ListingController {
  private readonly core: StackPopupCore;
  private readonly api: StackBrowserApi;

  /** Header sort state per column, derived from the view so it can never go stale (aria-sort). */
  sortHeaders = $derived.by(() => ({
    name: stackSortHeaderState(this.core.view, 'name'),
    type: stackSortHeaderState(this.core.view, 'type'),
    size: stackSortHeaderState(this.core.view, 'size'),
    modified: stackSortHeaderState(this.core.view, 'modified')
  }));

  pendingRead: PendingRead | null = null;
  private sortLockedByUser = false;

  constructor(core: StackPopupCore, api: StackBrowserApi) {
    this.core = core;
    this.api = api;
  }

  /** Header sort; `focusGrid: false` leaves focus on the caller (the Spread sort bar keeps its focused button). */
  sortBy(column: StackSortColumn, { focusGrid = true }: { focusGrid?: boolean } = {}): void {
    this.sortLockedByUser = true;
    // Every sort drops the Spread-bar Auto bypass; SpreadController.sortBy re-arms it after this call.
    this.core.c.spread.clearSortBypass();
    this.core.view = updateStackSort(this.core.view, column);
    if (focusGrid) this.core.c.viewport.focusGrid();
  }

  /** Server-reported default sort applies to the first page unless the user already chose a sort. */
  private adoptPageSort(page: { offset: number; sortColumn?: StackSortColumn | null; sortDirection?: 'asc' | 'desc' | null }): void {
    if (page.offset === 0 && !this.sortLockedByUser && page.sortColumn && page.sortDirection) {
      this.core.view = { ...this.core.view, sortColumn: page.sortColumn, sortDirection: page.sortDirection };
    }
  }

  private settle(loadSequence: number, folderPath: string): void {
    const core = this.core;
    if (this.pendingRead?.sequence === loadSequence) this.pendingRead = null;
    if (loadSequence === core.folderLoadSequence && core.loadingPath === folderPath) core.loadingPath = null;
  }

  async loadFolder(folderPath: string): Promise<void> {
    const core = this.core;
    if (core.disposed || !folderPath) return;
    const { icons, git, viewport } = core.c;

    core.deleteConfirmation = null;
    const loadSequence = ++core.folderLoadSequence;
    this.sortLockedByUser = false;
    icons.startSession(folderPath);
    const listingStartedAt = performance.now();
    let firstPaintDurationMs = 0;
    let mergedListing: StackFolderListing | null = null;
    core.loadingPath = folderPath;
    core.errorMessage = '';
    void git.resolveFolderContext(folderPath);
    try {
      const read = this.api.listFolder(folderPath, async (page) => {
        if (core.disposed || loadSequence !== core.folderLoadSequence) return;
        mergedListing = mergeStackFolderListings(mergedListing, page);
        this.adoptPageSort(page);
        if (!firstPaintDurationMs && mergedListing.entries.length > 0) {
          firstPaintDurationMs = Math.max(0, performance.now() - listingStartedAt);
        }
        git.prepareForFolderCommit(folderPath);
        core.view = applyStackFolderListing(core.view, folderPath, mergedListing);
        icons.scheduleVisible(folderPath, loadSequence);
        viewport.updateSoon();
        viewport.focusGridAfterPageAppend();
      });
      this.pendingRead = { sequence: loadSequence, promise: read };
      const listing = await read;
      if (core.disposed || loadSequence !== core.folderLoadSequence) return;
      icons.recordListingTimings(
        folderPath,
        firstPaintDurationMs || Math.max(0, performance.now() - listingStartedAt),
        Math.max(0, performance.now() - listingStartedAt)
      );
      git.prepareForFolderCommit(folderPath);
      core.view = applyStackFolderListing(core.view, folderPath, mergedListing ?? listing);
      icons.scheduleVisible(folderPath, loadSequence);
      viewport.updateSoon();
      viewport.focusGridAfterPageAppend();
    } catch (error) {
      console.error('Failed to load stack folder', error);
      if (loadSequence === core.folderLoadSequence && core.loadingPath === folderPath) {
        core.errorMessage = error instanceof Error ? error.message : String(error || 'Folder unavailable');
      }
    } finally {
      this.settle(loadSequence, folderPath);
    }
  }

  /** Load a path the user typed: unlike `loadFolder`, the folder only becomes current once the whole listing validates. */
  async loadTypedFolder(folderPath: string): Promise<void> {
    const core = this.core;
    const { icons, git, viewport, path } = core.c;
    core.c.menus.closeMenus();
    core.deleteConfirmation = null;
    const loadSequence = ++core.folderLoadSequence;
    this.sortLockedByUser = false;
    icons.startSession(folderPath);
    const listingStartedAt = performance.now();
    let firstPaintDurationMs = 0;
    core.loadingPath = folderPath;
    core.errorMessage = '';
    try {
      const read = this.api.listFolder(folderPath, async (page) => {
        if (core.disposed || loadSequence !== core.folderLoadSequence) return;
        this.adoptPageSort(page);
        if (!firstPaintDurationMs && page.entries.length) {
          firstPaintDurationMs = Math.max(0, performance.now() - listingStartedAt);
        }
        viewport.focusGridAfterPageAppend();
      });
      this.pendingRead = { sequence: loadSequence, promise: read };
      const listing = await read;
      if (core.disposed || loadSequence !== core.folderLoadSequence) return;
      icons.recordListingTimings(
        folderPath,
        firstPaintDurationMs || Math.max(0, performance.now() - listingStartedAt),
        Math.max(0, performance.now() - listingStartedAt)
      );
      git.prepareForFolderCommit(folderPath);
      core.view = commitValidatedStackFolderListing(core.view, folderPath, listing);
      void git.resolveFolderContext(folderPath);
      icons.scheduleVisible(folderPath, loadSequence);
      path.syncToCurrent();
      viewport.updateSoon();
      viewport.focusGrid();
    } catch (error) {
      console.error('Failed to open typed stack folder path', error);
      if (loadSequence === core.folderLoadSequence && core.loadingPath === folderPath) {
        core.errorMessage = operationErrorMessage(error, `Folder unavailable: ${folderPath}`);
      }
    } finally {
      this.settle(loadSequence, folderPath);
    }
  }

  async refreshCurrentFolder(): Promise<void> {
    const core = this.core;
    core.folderWatchVisible = true;
    core.folderWatchEnabled = true;
    core.c.watch.resetDesiredWhenInactive();
    core.c.git.invalidateSummary();
    await this.loadFolder(core.currentPath);
  }

  /**
   * Re-read `path` and commit it in place (no navigation, focus, sort/search/scroll reset or editor
   * remount). `afterMutation` fences on the visibility epoch instead of the watch epoch because a
   * mutation's own completion is not tied to a watch registration.
   */
  async refreshExternalRows(path: string, loadSequence: number, epoch: number, afterMutation = false): Promise<void> {
    const core = this.core;
    const isCurrent = () => !core.disposed && core.folderWatchVisible &&
      epoch === (afterMutation ? core.popupVisibilityEpoch : core.c.watch.epoch) &&
      path === core.view.currentPath && loadSequence === core.folderLoadSequence;
    try {
      const listing = await this.api.listFolder(path);
      if (!await core.c.watch.popupIsVisible() || !isCurrent()) return;
      core.view = applyStackFolderListing(core.view, path, listing);
      core.c.icons.scheduleVisible(path, loadSequence);
    } catch (error) {
      if (isCurrent()) {
        core.c.watch.errorMessage = `${afterMutation ? 'Folder refresh failed' : 'Automatic folder refresh failed'}: ${operationErrorMessage(error, 'Folder unavailable')}. Use Refresh.`;
      }
    }
  }
}
