import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

// Radar frames store (global, no per-city state any more: the map itself is client-side MapLibre). `RadarController` keeps the newest
// answer of `weather_radar_frames` (no arguments) in memory: `frames` ({ time, id }), `loading`, `failed`. `ensure()` fetches unless the
// frames are younger than 10 minutes (RADAR_FRESH_MS); a failure is retried no sooner than 60 s later (RADAR_RETRY_MS); `release()` (the panel
// closed) drops an answer still in flight (generation) and marks frames in hand stale, so the next open asks again. IPC is mocked; time is faked.
const invoke = vi.fn();
vi.mock('../../src/ipc/invoke', () => ({ invoke: (...args: unknown[]) => invoke(...args) }));

import { RADAR_FRESH_MS, RADAR_RETRY_MS, RadarController } from '../../src/components/island/radarController.svelte';

const wire = (count = 6, base = 1_733_650_800) => Array.from({ length: count }, (_, i) => ({ time: base + i * 600, id: `a1b2c3d4e5f6${String(i).padStart(4, '0')}` }));
const pending = () => { let resolve: (value: unknown) => void = () => {}; const promise = new Promise((r) => { resolve = r; }); return { promise, resolve }; };
const flush = async () => { for (let i = 0; i < 6; i += 1) await Promise.resolve(); };

beforeEach(() => {
  vi.useFakeTimers();
  vi.setSystemTime(new Date('2026-12-07T12:00:00Z'));
  invoke.mockReset();
  invoke.mockImplementation(async () => wire());
  vi.spyOn(console, 'error').mockImplementation(() => {});
});
afterEach(() => { vi.useRealTimers(); vi.restoreAllMocks(); });

describe('radar frames store', () => {
  it('constants: ten minutes of reuse, a minute before retrying', () => {
    expect(RADAR_FRESH_MS).toBe(10 * 60_000);
    expect(RADAR_RETRY_MS).toBe(60_000);
  });

  it('starts idle, loads weather_radar_frames without arguments, then holds the frames', async () => {
    const radar = new RadarController();
    expect(radar).toMatchObject({ frames: [], loading: false, failed: false });
    radar.ensure();
    expect(radar.loading).toBe(true);
    await flush();
    expect(invoke).toHaveBeenCalledTimes(1);
    expect(invoke.mock.calls[0]![0]).toBe('weather_radar_frames');
    expect(invoke.mock.calls[0]![1] ?? {}).toEqual({});
    expect(radar).toMatchObject({ loading: false, failed: false });
    expect(radar.frames).toEqual(wire());
  });

  it('reuses fresh frames for ten minutes and asks again after that', async () => {
    const radar = new RadarController();
    radar.ensure();
    await flush();
    radar.ensure();
    vi.advanceTimersByTime(RADAR_FRESH_MS - 1000);
    radar.ensure();
    expect(invoke).toHaveBeenCalledTimes(1);
    vi.advanceTimersByTime(2000);
    radar.ensure();
    expect(invoke).toHaveBeenCalledTimes(2);
    expect(radar.loading).toBe(true);
    await flush();
    expect(radar.loading).toBe(false);
  });

  it('calling ensure() while a request is running sends no second request', async () => {
    const radar = new RadarController();
    const hold = pending();
    invoke.mockImplementationOnce(() => hold.promise);
    radar.ensure();
    radar.ensure();
    radar.ensure();
    expect(invoke).toHaveBeenCalledTimes(1);
    hold.resolve(wire(2));
    await flush();
    expect(radar.frames).toHaveLength(2);
  });

  it('a failure shows failed with no frames, is not retried before 60 s and is retried after', async () => {
    const radar = new RadarController();
    invoke.mockRejectedValueOnce({ code: 'unavailable' });
    radar.ensure();
    await flush();
    expect(radar).toMatchObject({ failed: true, loading: false, frames: [] });
    vi.advanceTimersByTime(RADAR_RETRY_MS - 1000);
    radar.ensure();
    expect(invoke).toHaveBeenCalledTimes(1);
    vi.advanceTimersByTime(2000);
    radar.ensure();
    expect(invoke).toHaveBeenCalledTimes(2);
    await flush();
    expect(radar).toMatchObject({ failed: false, loading: false });
    expect(radar.frames).toHaveLength(6);
  });

  it.each([
    ['not an array', { frames: [] }],
    ['an entry without an id', [{ time: 1_733_650_800 }]],
    ['a non-numeric time', [{ time: 'now', id: 'abcdef' }]],
    ['a non-hex id', [{ time: 1_733_650_800, id: '../../etc' }]],
    ['an id longer than 32 hex digits', [{ time: 1_733_650_800, id: 'a'.repeat(33) }]],
    ['null', null]
  ])('a malformed answer (%s) reads as a failure and never throws', async (_name, answer) => {
    const radar = new RadarController();
    invoke.mockResolvedValueOnce(answer);
    radar.ensure();
    await flush();
    expect(radar).toMatchObject({ failed: true, loading: false, frames: [] });
  });

  it('an empty list is a valid answer: no frames, not failed (the card reads "No radar data right now")', async () => {
    const radar = new RadarController();
    invoke.mockResolvedValueOnce([]);
    radar.ensure();
    await flush();
    expect(radar).toMatchObject({ frames: [], failed: false, loading: false });
  });

  it('release() drops an answer still in flight', async () => {
    const radar = new RadarController();
    const hold = pending();
    invoke.mockImplementationOnce(() => hold.promise);
    radar.ensure();
    radar.release();
    hold.resolve(wire());
    await flush();
    expect(radar.frames).toEqual([]);
    expect(radar.loading).toBe(false);
  });

  it('release() keeps frames in hand but stale, so the next open asks again', async () => {
    const radar = new RadarController();
    radar.ensure();
    await flush();
    radar.release();
    expect(radar.frames).toHaveLength(6);
    radar.ensure();
    expect(invoke).toHaveBeenCalledTimes(2);
    expect(radar.frames, 'frames stay on screen while the refresh loads').toHaveLength(6);
    expect(radar.loading).toBe(true);
    await flush();
    expect(radar.loading).toBe(false);
  });

  it('a stale answer of an older generation never overwrites the newer one (close, reopen, late answer)', async () => {
    const radar = new RadarController();
    const old = pending();
    invoke.mockImplementationOnce(() => old.promise);
    radar.ensure();
    radar.release();
    invoke.mockImplementationOnce(async () => wire(3, 1_733_660_000));
    radar.ensure();
    await flush();
    expect(radar.frames).toEqual(wire(3, 1_733_660_000));
    old.resolve(wire(6, 1_000_000_000));
    await flush();
    expect(radar.frames).toEqual(wire(3, 1_733_660_000));
    expect(radar).toMatchObject({ loading: false, failed: false });
  });

  it('a failed stale request does not flag the newer one as failed', async () => {
    const radar = new RadarController();
    const old = pending();
    invoke.mockImplementationOnce(() => old.promise);
    radar.ensure();
    radar.release();
    radar.ensure();
    await flush();
    old.resolve(Promise.reject({ code: 'unavailable' }));
    await flush();
    expect(radar).toMatchObject({ failed: false, loading: false });
    expect(radar.frames).toHaveLength(6);
  });
});
