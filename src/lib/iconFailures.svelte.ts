import { SvelteMap } from 'svelte/reactivity';
import { isIconUrl } from '../ipc/iconUrl.js';

/**
 * Icon URLs that failed to load (the blob was evicted from the native store, or the URL is stale).
 * A failed URL renders the surface's fallback glyph. The mark expires (reactively, via one shared
 * timer) so a blob that comes back, same content hash re-extracted, is shown again; it never outlives
 * the process. Insertion order is age order: when full, the oldest mark is evicted, never all of them.
 */
export const FAILURE_TTL_MS = 30_000;
export const MAX_FAILURES = 512;

const failures = new SvelteMap<string, number>();
const listeners = new Set<(url: string) => void>();
let sweepTimer: ReturnType<typeof setTimeout> | null = null;

function sweep(now = Date.now()): void {
  sweepTimer = null;
  for (const [url, failedAt] of failures) {
    // Oldest first: stop at the first mark that is still live.
    if (now - failedAt < FAILURE_TTL_MS) break;
    failures.delete(url);
  }
  scheduleSweep(now);
}

function scheduleSweep(now = Date.now()): void {
  if (sweepTimer !== null || failures.size === 0) return;
  const oldest = failures.values().next().value as number;
  sweepTimer = setTimeout(() => sweep(), Math.max(0, oldest + FAILURE_TTL_MS - now) + 1);
}

export function markIconFailed(url: string, now = Date.now()): void {
  if (!url) return;
  const known = failures.has(url);
  // Re-marking refreshes the age; only a genuinely new key can overflow the bound.
  if (known) failures.delete(url);
  else if (failures.size >= MAX_FAILURES) {
    const oldest = failures.keys().next().value as string | undefined;
    if (oldest !== undefined) failures.delete(oldest);
  }
  failures.set(url, now);
  scheduleSweep(now);
  if (!known) for (const listener of [...listeners]) listener(url);
}

/** Reactive: true until the mark expires (the shared timer deletes it) or is cleared. */
export function iconHasFailed(url: string): boolean {
  return failures.has(url);
}

/** A fresh resolution proved the URL loadable again. */
export function clearIconFailure(url: string): void {
  failures.delete(url);
}

/** Notified once per newly failed URL (surfaces whose cache can re-resolve it subscribe here). */
export function onIconFailed(listener: (url: string) => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

/** `src` for an `<img>`: the URL when it is a valid icon URL that has not just failed, otherwise undefined. */
export function iconSrc(url: string | null | undefined): string | undefined {
  if (!url || !isIconUrl(url) || iconHasFailed(url)) return undefined;
  return url;
}

export function resetIconFailures(): void {
  failures.clear();
  if (sweepTimer !== null) {
    clearTimeout(sweepTimer);
    sweepTimer = null;
  }
}
