import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import {
  FAILURE_TTL_MS, MAX_FAILURES, clearIconFailure, iconHasFailed, iconSrc, markIconFailed, onIconFailed, resetIconFailures
} from '../../src/lib/iconFailures.svelte';

const url = (n: number) => `http://icon.localhost/${n.toString(16).padStart(32, '0')}`;

beforeEach(() => { vi.useFakeTimers(); resetIconFailures(); });
afterEach(() => { resetIconFailures(); vi.useRealTimers(); });

describe('failed icon marks', () => {
  it('hide an icon until the shared timer expires them (reactively, no read needed)', () => {
    markIconFailed(url(1));
    expect(iconSrc(url(1))).toBeUndefined();
    vi.advanceTimersByTime(FAILURE_TTL_MS - 1);
    expect(iconHasFailed(url(1))).toBe(true);
    vi.advanceTimersByTime(5);
    expect(iconHasFailed(url(1))).toBe(false);
    expect(iconSrc(url(1))).toBe(url(1));
  });

  it('use one timer for any number of marks and expire them oldest first', () => {
    markIconFailed(url(1));
    vi.advanceTimersByTime(10_000);
    markIconFailed(url(2));
    markIconFailed(url(3));
    expect(vi.getTimerCount()).toBe(1);
    vi.advanceTimersByTime(FAILURE_TTL_MS - 10_000 + 2);
    expect(iconHasFailed(url(1))).toBe(false);
    expect(iconHasFailed(url(2))).toBe(true);
    vi.advanceTimersByTime(10_000);
    expect(iconHasFailed(url(2))).toBe(false);
    expect(vi.getTimerCount()).toBe(0);
  });

  it('evict the oldest mark when full instead of forgetting every mark, and re-marking never overflows', () => {
    for (let index = 0; index < MAX_FAILURES; index += 1) markIconFailed(url(index));
    markIconFailed(url(5)); // existing key: refreshes, does not evict anything
    expect(iconHasFailed(url(0))).toBe(true);
    markIconFailed(url(MAX_FAILURES)); // a new key evicts exactly the oldest
    expect(iconHasFailed(url(0))).toBe(false);
    expect(iconHasFailed(url(1))).toBe(true);
    expect(iconHasFailed(url(5))).toBe(true);
    expect(iconHasFailed(url(MAX_FAILURES))).toBe(true);
  });

  it('notify listeners once per newly failed URL and can be cleared when a fresh resolution succeeds', () => {
    const seen: string[] = [];
    const stop = onIconFailed((failed) => seen.push(failed));
    markIconFailed(url(1));
    markIconFailed(url(1));
    expect(seen).toEqual([url(1)]);
    clearIconFailure(url(1));
    expect(iconSrc(url(1))).toBe(url(1));
    stop();
    markIconFailed(url(2));
    expect(seen).toEqual([url(1)]);
  });
});
