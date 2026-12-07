import { clearIconFailure, onIconFailed } from '../../lib/iconFailures.svelte';
import { createLatest, type LatestToken } from '../../lib/latest';
import { StackIconCache } from '../../lib/stackIconCache';
import { applyStackEntryIconUpdates, stackIconHydrationStatus, type StackEntryIconUpdate } from '../../lib/stackPopupState';
import { IconHydrationQueue, normalizeIconCacheKey, stackIconUpdatesFromBatch } from './iconHydrationQueue';
import type { StackBrowserApi } from './stackBrowserApi';
import type { StackPopupCore } from './popupCore.svelte';

/**
 * Row icon hydration for the folder on screen. Each folder gets a fresh session (a new
 * generation of the `job` latest-guard); batches resolved for an older session or folder are
 * dropped, never merged, and never occupy the new session's concurrency slots.
 */
export class StackIconHydration {
  readonly cache = new StackIconCache();
  /** "Loading icons 12/48" status line text. */
  statusMessage = $state('');

  private readonly queue = new IconHydrationQueue((key) => this.cache.has(key));
  private readonly job = createLatest();
  private token: LatestToken = this.job.begin();
  private cacheHits = 0;
  private cacheMisses = 0;
  private fallbackCount = 0;
  private startedAt = 0;
  private diagnosticsEmitted = false;
  private diagnosticsPath: string | null = null;
  private firstPaintDurationMs = 0;
  private metadataCompleteDurationMs = 0;

  /** URLs already re-resolved once this session: a blob that fails again is not retried in a loop. */
  private readonly retriedFailures = new Set<string>();
  private readonly stopFailureWatch: () => void;

  constructor(private readonly core: StackPopupCore, private readonly api: StackBrowserApi) {
    this.stopFailureWatch = onIconFailed((url) => this.reresolveFailedIcon(url));
  }

  /**
   * An icon image failed to load: the native blob was evicted. Forget the cached URL for the rows that
   * use it and resolve them again (the store re-extracts a source whose blob is gone). Once per URL.
   */
  private reresolveFailedIcon(url: string): void {
    if (this.core.disposed || this.retriedFailures.has(url)) return;
    const paths = this.core.view.entries.filter((entry) => entry.iconUrl === url).map((entry) => entry.path);
    if (!paths.length) return;
    this.retriedFailures.add(url);
    const folderPath = this.core.view.currentPath;
    for (const path of paths) this.cache.delete(normalizeIconCacheKey(path));
    this.core.view = applyStackEntryIconUpdates(this.core.view, folderPath, paths.map((path) => ({ path, iconUrl: '' })));
    this.scheduleVisible(folderPath, this.core.folderLoadSequence);
  }

  dispose(): void {
    this.stopFailureWatch();
    this.job.retire();
    this.queue.visiblePriority = [];
    this.queue.pending = [];
    this.cache.clear();
  }

  /** A folder is being loaded: retire the previous session and zero its counters. */
  startSession(folderPath: string): void {
    if (this.core.disposed) return;
    this.token = this.job.begin();
    this.retriedFailures.clear();
    this.queue.reset();
    this.statusMessage = '';
    this.cacheHits = 0;
    this.cacheMisses = 0;
    this.fallbackCount = 0;
    this.startedAt = performance.now();
    this.diagnosticsEmitted = false;
    this.diagnosticsPath = folderPath;
    this.firstPaintDurationMs = 0;
    this.metadataCompleteDurationMs = 0;
  }

  recordListingTimings(folderPath: string, firstPaintMs: number, metadataCompleteMs: number): void {
    this.diagnosticsPath = folderPath;
    this.firstPaintDurationMs = firstPaintMs;
    this.metadataCompleteDurationMs = metadataCompleteMs;
  }

  private isCurrent(folderPath: string, loadSequence: number, token: LatestToken): boolean {
    return !this.core.disposed && loadSequence === this.core.folderLoadSequence &&
      folderPath === this.core.view.currentPath && this.job.isCurrent(token);
  }

  /** Apply cached icons to the rows now and queue the rest, window rows first. */
  scheduleVisible(folderPath: string, loadSequence: number): void {
    const core = this.core;
    if (core.disposed || loadSequence !== core.folderLoadSequence || folderPath !== core.view.currentPath) return;
    const queue = this.queue;
    const cachedUpdates: StackEntryIconUpdate[] = [];
    const pending = new Set([...queue.visiblePriority, ...queue.pending]);
    let targetCount = 0;
    for (const entry of core.view.entries) {
      if (entry.iconUrl) continue;
      const cacheKey = normalizeIconCacheKey(entry.path);
      if (!cacheKey) continue;
      targetCount += 1;
      if (this.cache.has(cacheKey)) {
        const cachedIcon = this.cache.get(cacheKey) ?? null;
        if (cachedIcon) cachedUpdates.push({ path: entry.path, iconUrl: cachedIcon });
        continue;
      }
      pending.add(entry.path);
    }
    if (cachedUpdates.length) core.view = applyStackEntryIconUpdates(core.view, folderPath, cachedUpdates);

    queue.setBacklog([...pending]);
    this.promoteVisible(folderPath, loadSequence);
    queue.targetCount = targetCount;
    this.refreshStatus();
    this.drain(folderPath, loadSequence, this.token);
  }

  /** Rows now in the virtual window jump the queue. Reads the live window, never a render-lagged copy. */
  promoteVisible(folderPath: string, loadSequence: number): void {
    const core = this.core;
    if (core.disposed || loadSequence !== core.folderLoadSequence || folderPath !== core.view.currentPath) return;
    const onScreen = new Set(core.view.entries.map((entry) => entry.path));
    const rendered = core.c.spread.active ? core.c.spread.renderedEntries() : core.c.viewport.virtualWindow.rows.map((row) => row.item);
    const visiblePaths = rendered
      .filter((entry) => onScreen.has(entry.path) && !entry.iconUrl && !this.cache.has(normalizeIconCacheKey(entry.path)))
      .map((entry) => entry.path);
    this.queue.promote(visiblePaths);
    this.drain(folderPath, loadSequence, this.token);
  }

  private drain(folderPath: string, loadSequence: number, token: LatestToken): void {
    const queue = this.queue;
    while (this.isCurrent(folderPath, loadSequence, token) && queue.hasCapacity && queue.hasWork) {
      const batchPaths = queue.nextBatch();
      queue.beginBatch(batchPaths);
      void this.resolveBatch(folderPath, loadSequence, token, batchPaths);
    }
  }

  private async resolveBatch(folderPath: string, loadSequence: number, token: LatestToken, paths: string[]): Promise<void> {
    if (this.core.disposed) return;
    try {
      const batch = await this.api.resolveIcons(paths);
      if (!this.isCurrent(folderPath, loadSequence, token)) return;
      this.cacheHits += batch.cacheHits;
      this.cacheMisses += batch.cacheMisses;
      this.fallbackCount += batch.items.filter((item) => !item.iconUrl).length;
      const updates = stackIconUpdatesFromBatch(batch.items);
      for (const item of batch.items) {
        const cacheKey = normalizeIconCacheKey(item.path);
        if (!cacheKey) continue;
        this.cache.set(cacheKey, item.iconUrl ?? null);
      }
      // A freshly resolved URL is loadable again, even if an earlier instance of it failed.
      for (const update of updates) if (update.iconUrl) clearIconFailure(update.iconUrl);
      if (updates.length) this.core.view = applyStackEntryIconUpdates(this.core.view, folderPath, updates);
    } catch (error) {
      console.error('Failed to resolve stack row icons', error);
    } finally {
      if (!this.core.disposed && this.job.isCurrent(token)) {
        this.queue.endBatch(paths);
        this.refreshStatus();
        this.emitCompletionDiagnostics(folderPath, loadSequence, token);
        this.drain(folderPath, loadSequence, token);
      }
    }
  }

  private refreshStatus(): void {
    this.statusMessage = stackIconHydrationStatus(this.queue.resolvedCount, this.queue.targetCount);
  }

  private emitCompletionDiagnostics(folderPath: string, loadSequence: number, token: LatestToken): void {
    const queue = this.queue;
    if (
      this.diagnosticsEmitted || !this.isCurrent(folderPath, loadSequence, token) || queue.hasWork ||
      queue.inFlight > 0 || !queue.targetCount || this.diagnosticsPath !== folderPath
    ) return;
    const completeMs = Math.max(0, performance.now() - this.startedAt);
    this.diagnosticsEmitted = true;
    const rowCount = this.core.view.entries.length;
    this.api.emitListingDiagnostics({
      phase: 'icon-queue-complete',
      path: folderPath,
      pageOffset: rowCount,
      requestedLimit: 0,
      pageDurationMs: 0,
      folderOpenDurationMs: this.metadataCompleteDurationMs,
      firstPaintDurationMs: this.firstPaintDurationMs,
      metadataListingCompleteDurationMs: this.metadataCompleteDurationMs,
      iconQueueCompleteDurationMs: completeMs,
      pageItemCount: rowCount,
      iconResolutionCount: queue.resolvedCount,
      iconResolutionDurationMs: completeMs,
      iconCacheHits: this.cacheHits,
      iconCacheMisses: this.cacheMisses,
      iconFallbackCount: this.fallbackCount,
      payloadItemCount: rowCount,
      totalItems: rowCount,
      hasMore: false
    });
  }
}
