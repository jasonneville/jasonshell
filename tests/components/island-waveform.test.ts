import { describe, expect, it } from 'vitest';
import { createLevelShaper, PANEL_WAVEFORM_BARS, parseAudioPeak, pushLevel, WAVEFORM_BARS } from '../../src/features/island/waveform';

// Pure waveform helpers for the island pill (src/features/island/waveform.ts; no DOM, no feed access).
// Contract:
//  * WAVEFORM_BARS: integer 7..9 (bar count of the pill waveform).
//  * parseAudioPeak(value: unknown): number | null — wire `{ peak }` object -> finite number clamped to 0..1, else null.
//  * pushLevel(history, level, size = WAVEFORM_BARS): number[] — fixed `size`, newest on the right, oldest dropped,
//    zero padded, never mutates `history`; a non-finite level pushes 0, out-of-range levels are clamped to 0..1.
//  * createLevelShaper(): { shape(peak): number; reset(): void } — stateful, deterministic (frame-count based, no clock)
//    auto-ranging shaper: the display is relative to the recent range, so loud compressed music still flows.

describe('WAVEFORM_BARS', () => {
  it('is an integer between 7 and 9', () => {
    expect(Number.isInteger(WAVEFORM_BARS)).toBe(true);
    expect(WAVEFORM_BARS).toBeGreaterThanOrEqual(7);
    expect(WAVEFORM_BARS).toBeLessThanOrEqual(9);
  });
});

describe('PANEL_WAVEFORM_BARS (D1 island panel strip)', () => {
  it('is exactly 32 and independent of the pill WAVEFORM_BARS', () => {
    expect(PANEL_WAVEFORM_BARS).toBe(32);
    expect(WAVEFORM_BARS).toBeLessThanOrEqual(9);
  });

  it('pushLevel with the panel size keeps a 32 slot history, newest on the right, zero padded', () => {
    const first = pushLevel([], 0.5, PANEL_WAVEFORM_BARS);
    expect(first).toHaveLength(32);
    expect(first.at(-1)).toBe(0.5);
    expect(first.slice(0, -1).every((value) => value === 0)).toBe(true);
    let history: number[] = [];
    for (let i = 1; i <= 100; i += 1) history = pushLevel(history, (i % 10) / 10, PANEL_WAVEFORM_BARS);
    expect(history).toHaveLength(32);
    expect(history.at(-1)).toBe(0);
    expect(history.at(-2)).toBe(0.9);
  });
});

describe('parseAudioPeak', () => {
  it('reads the peak from a wire object', () => {
    expect(parseAudioPeak({ peak: 0 })).toBe(0);
    expect(parseAudioPeak({ peak: 0.37 })).toBe(0.37);
    expect(parseAudioPeak({ peak: 1 })).toBe(1);
  });

  it('clamps out-of-range numbers to 0..1', () => {
    expect(parseAudioPeak({ peak: -0.2 })).toBe(0);
    expect(parseAudioPeak({ peak: 3 })).toBe(1);
  });

  it.each([
    ['null', null],
    ['undefined', undefined],
    ['a number', 0.5],
    ['a string', '0.5'],
    ['an array', [0.5]],
    ['an empty object', {}],
    ['a missing peak', { level: 0.5 }],
    ['a string peak', { peak: '0.5' }],
    ['a null peak', { peak: null }],
    ['NaN', { peak: Number.NaN }],
    ['Infinity', { peak: Number.POSITIVE_INFINITY }],
    ['-Infinity', { peak: Number.NEGATIVE_INFINITY }]
  ])('rejects %s', (_name, value) => {
    expect(parseAudioPeak(value)).toBeNull();
  });
});

describe('pushLevel', () => {
  it('starts from zeros: one push on an empty history gives a full-length array with the newest on the right', () => {
    const next = pushLevel([], 0.5);
    expect(next).toHaveLength(WAVEFORM_BARS);
    expect(next.at(-1)).toBe(0.5);
    expect(next.slice(0, -1).every((value) => value === 0)).toBe(true);
  });

  it('drops the oldest and keeps the order, newest rightmost', () => {
    expect(pushLevel([1, 2, 3].map((n) => n / 10), 0.4, 3)).toEqual([0.2, 0.3, 0.4]);
    expect(pushLevel([0, 0, 0], 0.9, 3)).toEqual([0, 0, 0.9]);
  });

  it('pads a short history on the left with zeros', () => {
    expect(pushLevel([0.5], 0.6, 4)).toEqual([0, 0, 0.5, 0.6]);
  });

  it('trims an over-long history to the size', () => {
    expect(pushLevel([0.1, 0.2, 0.3, 0.4, 0.5], 0.6, 3)).toEqual([0.4, 0.5, 0.6]);
  });

  it('keeps a fixed length over many pushes', () => {
    let history: number[] = [];
    for (let i = 0; i < 50; i += 1) history = pushLevel(history, (i % 10) / 10);
    expect(history).toHaveLength(WAVEFORM_BARS);
  });

  it('does not mutate its input and returns a new array', () => {
    const input = Object.freeze([0.1, 0.2, 0.3]) as readonly number[];
    const next = pushLevel(input, 0.4, 3);
    expect(input).toEqual([0.1, 0.2, 0.3]);
    expect(next).not.toBe(input);
  });

  it('clamps out-of-range levels and turns non-finite ones into 0', () => {
    expect(pushLevel([0, 0], 5, 2)).toEqual([0, 1]);
    expect(pushLevel([0.5, 0.5], -1, 2)).toEqual([0.5, 0]);
    expect(pushLevel([0.5, 0.5], Number.NaN, 2)).toEqual([0.5, 0]);
  });
});

// Deterministic pseudo-random source (LCG) so the tests never depend on Math.random.
function lcg(seed: number) {
  let state = seed >>> 0;
  return () => {
    state = (Math.imul(state, 1664525) + 1013904223) >>> 0;
    return state / 0x100000000;
  };
}
const run = (shaper: { shape(peak: number): number }, peaks: number[]) => peaks.map((peak) => shaper.shape(peak));
const noise = (count: number, low: number, high: number, seed = 7) => {
  const next = lcg(seed);
  return Array.from({ length: count }, () => low + next() * (high - low));
};
const spread = (values: number[]) => Math.max(...values) - Math.min(...values);
const mean = (values: number[]) => values.reduce((a, b) => a + b, 0) / values.length;

describe('createLevelShaper (auto-ranging)', () => {
  it('maps silence and non-finite input to 0, and always stays finite in [0, 1]', () => {
    const shaper = createLevelShaper();
    expect(shaper.shape(0)).toBe(0);
    expect(shaper.shape(0.0005)).toBe(0);
    for (const value of [-1, Number.NaN, Number.POSITIVE_INFINITY, Number.NEGATIVE_INFINITY]) {
      expect(shaper.shape(value), String(value)).toBe(0);
    }
    for (const value of [0.001, 0.5, 1, 2, 50]) {
      const out = shaper.shape(value);
      expect(Number.isFinite(out), String(value)).toBe(true);
      expect(out).toBeGreaterThanOrEqual(0);
      expect(out).toBeLessThanOrEqual(1);
    }
  });

  it('keeps every output finite in [0, 1] over a long random run', () => {
    const outputs = run(createLevelShaper(), noise(1000, 0, 1.2, 99));
    for (const out of outputs) {
      expect(Number.isFinite(out)).toBe(true);
      expect(out).toBeGreaterThanOrEqual(0);
      expect(out).toBeLessThanOrEqual(1);
    }
  });

  it('loud compressed music (peaks 0.7..1.0) still shows flow and does not pin the top', () => {
    const outputs = run(createLevelShaper(), noise(300, 0.7, 1.0)).slice(60);
    expect(spread(outputs)).toBeGreaterThanOrEqual(0.5);
    expect(mean(outputs)).toBeLessThanOrEqual(0.75);
  });

  it('quiet music (peaks 0.03..0.06) is shown relative to its own range', () => {
    const outputs = run(createLevelShaper(), noise(300, 0.03, 0.06, 21)).slice(60);
    expect(spread(outputs)).toBeGreaterThanOrEqual(0.4);
  });

  it('a drop shows at once: 100 steady frames at 0.9 then 0.3 falls by at least 0.3', () => {
    const shaper = createLevelShaper();
    let last = 0;
    for (let i = 0; i < 100; i += 1) last = shaper.shape(0.9);
    expect(shaper.shape(0.3)).toBeLessThanOrEqual(last - 0.3);
  });

  it('a flat level never pins at full height (200 frames of 0.8 end in 0.2..0.8)', () => {
    const outputs = run(createLevelShaper(), new Array<number>(200).fill(0.8));
    const final = outputs.at(-1)!;
    expect(final).toBeGreaterThanOrEqual(0.2);
    expect(final).toBeLessThanOrEqual(0.8);
  });

  it('reset() restores the fresh behaviour for the same input', () => {
    const input = noise(150, 0.2, 1, 5);
    const fresh = run(createLevelShaper(), input);
    const reused = createLevelShaper();
    run(reused, noise(150, 0.01, 0.05, 3));
    reused.reset();
    expect(run(reused, input)).toEqual(fresh);
  });

  it('is deterministic: two shapers fed the same frames agree exactly', () => {
    const input = noise(200, 0, 1, 11);
    expect(run(createLevelShaper(), input)).toEqual(run(createLevelShaper(), input));
  });

  describe('envelope recovery (no long pinning after a dip or a level change)', () => {
    const seg = (count: number, low: number, high: number, seed: number) => noise(count, low, high, seed);

    it('dip then loud: one 0.02 frame among loud music does not pin the bars afterwards', () => {
      const input = [...seg(100, 0.7, 1.0, 1), 0.02, ...seg(60, 0.7, 1.0, 2)];
      const tail = run(createLevelShaper(), input).slice(-45);
      expect(spread(tail)).toBeGreaterThanOrEqual(0.3);
      expect(mean(tail)).toBeLessThanOrEqual(0.75);
    });

    it('quiet then loud: the range re-adapts upward within 90 frames', () => {
      const input = [...seg(150, 0.03, 0.06, 3), ...seg(90, 0.7, 1.0, 4)];
      const tail = run(createLevelShaper(), input).slice(-60);
      expect(spread(tail)).toBeGreaterThanOrEqual(0.3);
      expect(mean(tail)).toBeLessThanOrEqual(0.75);
    });

    it('loud then quiet: the range re-adapts downward and quiet music is not pinned at 0', () => {
      const input = [...seg(150, 0.7, 1.0, 5), ...seg(90, 0.03, 0.06, 6)];
      const tail = run(createLevelShaper(), input).slice(-60);
      expect(spread(tail)).toBeGreaterThanOrEqual(0.3);
    });
  });
});
