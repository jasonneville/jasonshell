import { afterEach, describe, expect, it } from 'vitest';
import {
  SPLIT_DEFAULT_GRAPH_SCALE, SPLIT_GRAPH_MIN, SPLIT_PAGE_STEP, SPLIT_RADAR_MIN, SPLIT_STEP,
  defaultSplitGraph, sessionSplitShare, setSessionSplitShare, splitBounds, splitGraphHeight, splitShare
} from '../../src/components/island/radarSplit';

// Pure math of the Weather tab's radar / graph splitter. The two share a "room" (radar slot + graph height); the graph is
// clamped to [SPLIT_GRAPH_MIN, room - SPLIT_RADAR_MIN]; a room too small for both floors is split pro rata (min === max).
afterEach(() => setSessionSplitShare(null));

describe('constants', () => {
  it('pins the documented floors, default scale and key steps', () => {
    expect([SPLIT_GRAPH_MIN, SPLIT_RADAR_MIN, SPLIT_DEFAULT_GRAPH_SCALE, SPLIT_STEP, SPLIT_PAGE_STEP]).toEqual([120, 170, 0.85, 16, 64]);
  });
});

describe('splitBounds', () => {
  it('keeps both floors in a roomy column', () => {
    expect(splitBounds(600)).toEqual({ min: 120, max: 430 });
  });
  it('is exact at the 290 px boundary (min === max)', () => {
    expect(splitBounds(290)).toEqual({ min: 120, max: 120 });
    expect(splitBounds(291)).toEqual({ min: 120, max: 121 });
  });
  it('splits a room below 290 px pro rata, never negative, min === max', () => {
    const b = splitBounds(200);
    expect(b.min).toBe(b.max);
    expect(b.min).toBe(Math.round((200 * 120) / 290));
    expect(b.min + (200 - b.max)).toBe(200);
  });
  it('treats 0, negative, NaN and Infinity rooms as empty', () => {
    for (const room of [0, -50, Number.NaN, Number.POSITIVE_INFINITY]) expect(splitBounds(room)).toEqual({ min: 0, max: 0 });
  });
  it('rounds a fractional room', () => {
    expect(splitBounds(500.4)).toEqual({ min: 120, max: 330 });
  });
});

describe('defaultSplitGraph', () => {
  it('is 0.85 of the layout graph height (330 -> 281, 240 -> 204)', () => {
    expect(defaultSplitGraph(330)).toBe(281);
    expect(defaultSplitGraph(240)).toBe(204);
  });
  it('never drops below the graph floor', () => {
    expect(defaultSplitGraph(100)).toBe(120);
    expect(defaultSplitGraph(0)).toBe(120);
  });
});

describe('splitGraphHeight', () => {
  it('uses the default before the room is measured, even without a share', () => {
    expect(splitGraphHeight(0, 330, null)).toBe(281);
    expect(splitGraphHeight(0, 330, 0.5)).toBe(281);
    expect(splitGraphHeight(Number.NaN, 330, 0.5)).toBe(281);
  });
  it('uses the default when no share is set', () => {
    expect(splitGraphHeight(600, 330, null)).toBe(281);
  });
  it('turns a share into px of the room and keeps proportion when the room grows', () => {
    expect(splitGraphHeight(600, 330, 0.5)).toBe(300);
    expect(splitGraphHeight(800, 330, 0.5)).toBe(400);
  });
  it('clamps to both floors', () => {
    expect(splitGraphHeight(600, 330, 0.01)).toBe(120);
    expect(splitGraphHeight(600, 330, 0.99)).toBe(430);
  });
  it('clamps the default into a small room too', () => {
    expect(splitGraphHeight(300, 330, null)).toBe(130);
  });
  it('ignores a non-finite share', () => {
    expect(splitGraphHeight(600, 330, Number.NaN)).toBe(281);
  });
});

describe('splitShare', () => {
  it('is graph / room, clamped to the bounds first', () => {
    expect(splitShare(600, 300)).toBe(0.5);
    expect(splitShare(600, 10)).toBe(120 / 600);
    expect(splitShare(600, 9999)).toBe(430 / 600);
  });
  it('is null while the room is unmeasured', () => {
    expect(splitShare(0, 200)).toBeNull();
    expect(splitShare(Number.NaN, 200)).toBeNull();
  });
  it('round-trips with splitGraphHeight', () => {
    const share = splitShare(640, 250)!;
    expect(splitGraphHeight(640, 330, share)).toBe(250);
  });
});

describe('session share store', () => {
  it('starts empty, stores a valid share, and clears with null', () => {
    expect(sessionSplitShare()).toBeNull();
    setSessionSplitShare(0.4);
    expect(sessionSplitShare()).toBe(0.4);
    setSessionSplitShare(null);
    expect(sessionSplitShare()).toBeNull();
  });
  it('rejects out of range and non-finite values', () => {
    for (const bad of [0, 1, -0.2, 1.5, Number.NaN, Number.POSITIVE_INFINITY]) {
      setSessionSplitShare(0.4);
      setSessionSplitShare(bad);
      expect(sessionSplitShare()).toBeNull();
    }
  });
});
