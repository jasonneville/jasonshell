import type { StackItemIconResolution } from '../../lib/stackPopup';
import type { StackEntryIconUpdate } from '../../lib/stackPopupState';

export const STACK_ICON_RESOLVE_BATCH_SIZE = 24;
export const STACK_ICON_RESOLVE_MAX_CONCURRENCY = 2;

export function normalizeIconCacheKey(path: string): string {
  const trimmed = path.trim();
  if (!trimmed) return '';
  return trimmed.replace(/\//g, '\\').toLocaleLowerCase();
}

export function stackIconUpdatesFromBatch(items: StackItemIconResolution[]): StackEntryIconUpdate[] {
  return items
    .filter((item) => Boolean(item.path && item.iconUrl))
    .map((item) => ({ path: item.path, iconUrl: item.iconUrl }));
}

/**
 * Pure bookkeeping for one folder's icon hydration: a priority lane (rows in the virtual window)
 * and a backlog lane, drained in fixed-size batches under a concurrency cap. It performs no I/O;
 * the controller owns staleness (a new folder creates a fresh queue state through `reset`).
 */
export class IconHydrationQueue {
  visiblePriority: string[] = [];
  pending: string[] = [];
  inFlight = 0;
  inFlightPathCount = 0;
  /** Normalized keys of paths inside a request that has not settled: never asked for twice. */
  private readonly inFlightKeys = new Set<string>();
  targetCount = 0;

  constructor(private readonly isCached: (key: string) => boolean) {}

  reset(): void {
    this.visiblePriority = [];
    this.pending = [];
    this.inFlight = 0;
    this.inFlightPathCount = 0;
    this.inFlightKeys.clear();
    this.targetCount = 0;
  }

  get hasWork(): boolean {
    return this.visiblePriority.length > 0 || this.pending.length > 0;
  }

  get hasCapacity(): boolean {
    return this.inFlight < STACK_ICON_RESOLVE_MAX_CONCURRENCY;
  }

  get unresolvedCount(): number {
    return this.pending.length + this.visiblePriority.length + this.inFlightPathCount;
  }

  get resolvedCount(): number {
    return Math.max(0, this.targetCount - this.unresolvedCount);
  }

  /** De-duplicate by normalized key and drop paths whose icon is already cached or being resolved. */
  merge(existing: string[], incoming: string[]): string[] {
    const seen = new Set<string>();
    const merged: string[] = [];
    for (const path of [...existing, ...incoming]) {
      const key = normalizeIconCacheKey(path);
      if (!key || this.isCached(key) || this.inFlightKeys.has(key) || seen.has(key)) continue;
      seen.add(key);
      merged.push(path);
    }
    return merged;
  }

  /** Replace the backlog with `paths` (visible-priority paths stay ahead of it). */
  setBacklog(paths: string[]): void {
    this.pending = this.merge([], paths);
  }

  /** Promote window paths to the priority lane and demote them out of the backlog. */
  promote(visiblePaths: string[]): void {
    this.visiblePriority = this.merge(this.visiblePriority, visiblePaths);
    this.pending = this.pending.filter((path) => !this.visiblePriority.includes(path));
  }

  nextBatch(): string[] {
    const priorityBatch = this.visiblePriority.slice(0, STACK_ICON_RESOLVE_BATCH_SIZE);
    this.visiblePriority = this.visiblePriority.slice(priorityBatch.length);
    const remaining = STACK_ICON_RESOLVE_BATCH_SIZE - priorityBatch.length;
    if (remaining <= 0) return priorityBatch;
    const backlogBatch = this.pending.filter((path) => !priorityBatch.includes(path)).slice(0, remaining);
    this.pending = this.pending.filter((path) => !priorityBatch.includes(path) && !backlogBatch.includes(path));
    return [...priorityBatch, ...backlogBatch];
  }

  beginBatch(paths: string[]): void {
    this.inFlight += 1;
    this.inFlightPathCount += paths.length;
    for (const path of paths) {
      const key = normalizeIconCacheKey(path);
      if (key) this.inFlightKeys.add(key);
    }
  }

  endBatch(paths: string[]): void {
    this.inFlight = Math.max(0, this.inFlight - 1);
    this.inFlightPathCount = Math.max(0, this.inFlightPathCount - paths.length);
    for (const path of paths) {
      const key = normalizeIconCacheKey(path);
      if (key) this.inFlightKeys.delete(key);
    }
  }
}
