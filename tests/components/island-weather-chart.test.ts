import { describe, expect, it } from 'vitest';
import { chartGeometry, hourAnchor, placeLabels, placeThreshold, textBox, yTicks, type LabelRequest, type PlaceOptions } from '../../src/components/island/weatherChart';

// Pure geometry of the 24 hour graph (RED until src/components/island/weatherChart.ts exists). Mirrors the mockup chart():
//   chartGeometry({ w, h, values, domain: [min, max], kind: 'line' | 'bars' | 'wind' | 'area' }) returns
//   { inset: 12, step, top, bottom, axisY, x(i), y(v), points, indexAt(svgX) }
//     step = (w - 2*inset) / (n - 1) with n = values.length; x(i) = inset + i*step; top = 20 (30 for 'wind': room for the arrows),
//     bottom = h - 24, axisY = h - 6; y(min) = bottom, y(max) = top, linear in between; points[i] = {x, y} or null for a null value;
//     indexAt(svgX) = the nearest hour index, clamped to 0..n-1 (pointer to hour).
const values = Array.from({ length: 24 }, (_, index) => index * 4);

describe('chartGeometry', () => {
  it('lays hours out evenly right of the y-tick gutter (28) and 12 px inside the right edge', () => {
    // CHANGED (fix #8): the first hour used to sit at x 12; a left gutter now reserves room for the y tick text.
    const g = chartGeometry({ w: 346, h: 104, values, domain: [0, 100], kind: 'line' });
    expect(g.inset).toBe(12);
    expect(g.gutter).toBe(28);
    expect(g.x(0) - 7).toBeGreaterThanOrEqual(g.gutter);
    expect(g.x(23)).toBeLessThanOrEqual(346 - 12 + 1e-9);
    expect(g.step).toBeCloseTo((g.x(23) - g.x(0)) / 23, 10);
    expect(g.x(12) - g.x(11)).toBeCloseTo(g.step, 10);
  });

  it('puts the baseline 24 px above the bottom and the axis labels 6 px above it, top at 20 (30 for wind)', () => {
    const line = chartGeometry({ w: 346, h: 104, values, domain: [0, 100], kind: 'line' });
    expect([line.top, line.bottom, line.axisY]).toEqual([20, 80, 98]);
    const wind = chartGeometry({ w: 346, h: 104, values, domain: [0, 100], kind: 'wind' });
    expect(wind.top).toBe(30);
    const tall = chartGeometry({ w: 373, h: 330, values, domain: [0, 100], kind: 'bars' });
    expect([tall.top, tall.bottom, tall.axisY]).toEqual([20, 306, 324]);
  });

  it('maps the domain linearly: min on the baseline, max on the top, the middle in between, larger values higher', () => {
    const g = chartGeometry({ w: 346, h: 104, values, domain: [0, 100], kind: 'line' });
    expect(g.y(0)).toBe(g.bottom);
    expect(g.y(100)).toBe(g.top);
    expect(g.y(50)).toBeCloseTo((g.top + g.bottom) / 2, 8);
    expect(g.y(80)).toBeLessThan(g.y(20));
  });

  it('works for a domain that does not start at zero', () => {
    const g = chartGeometry({ w: 346, h: 104, values, domain: [9, 22], kind: 'line' });
    expect(g.y(9)).toBe(g.bottom);
    expect(g.y(22)).toBe(g.top);
    expect(g.y(15.5)).toBeCloseTo((g.top + g.bottom) / 2, 8);
  });

  it('yields one point per value and a null point for a null value (a gap, not a zero)', () => {
    const gap = values.map((value, index) => (index === 5 ? null : value));
    const g = chartGeometry({ w: 346, h: 104, values: gap, domain: [0, 100], kind: 'line' });
    expect(g.points).toHaveLength(24);
    expect(g.points[5]).toBeNull();
    expect(g.points[4]).toEqual({ x: g.x(4), y: g.y(16) });
    expect(g.points.filter((point) => point === null)).toHaveLength(1);
  });

  it('maps a pointer x to the nearest hour, clamped to the ends', () => {
    const g = chartGeometry({ w: 346, h: 104, values, domain: [0, 100], kind: 'line' });
    for (const index of [0, 1, 7, 12, 22, 23]) expect(g.indexAt(g.x(index))).toBe(index);
    expect(g.indexAt(g.x(7) + g.step * 0.4)).toBe(7);
    expect(g.indexAt(g.x(7) + g.step * 0.6)).toBe(8);
    expect(g.indexAt(-500)).toBe(0);
    expect(g.indexAt(100_000)).toBe(23);
  });

  it('stays finite for the smallest and largest graphs and for flat data', () => {
    for (const [w, h] of [[346, 104], [526, 224], [328, 240], [373, 330], [486, 144]] as const) {
      const g = chartGeometry({ w, h, values, domain: [0, 100], kind: 'area' });
      for (let i = 0; i < 24; i += 1) expect(Number.isFinite(g.x(i)) && Number.isFinite(g.y(values[i]))).toBe(true);
      expect(g.bottom).toBeGreaterThan(g.top);
    }
    const flat = chartGeometry({ w: 346, h: 104, values: values.map(() => 15), domain: [14, 16], kind: 'line' });
    expect(flat.points.every((point) => point !== null && Number.isFinite(point.y))).toBe(true);
  });
});

describe('chartGeometry gutter (fix #8)', () => {
  it('keeps every mark right of the gutter and inside the right inset at every graph size, for every kind', () => {
    for (const kind of ['line', 'bars', 'wind', 'area'] as const) {
      for (const [w, h] of [[346, 104], [526, 224], [328, 240], [373, 330], [486, 144], [900, 300]] as const) {
        const g = chartGeometry({ w, h, values, domain: [0, 100], kind });
        expect(g.gutter).toBe(28);
        expect(g.x(0) - 7, `${kind} ${w}`).toBeGreaterThanOrEqual(g.gutter);
        expect(g.x(23), `${kind} ${w}`).toBeLessThanOrEqual(w - 12 + 1e-9);
        expect(g.step).toBeGreaterThan(0);
        for (let i = 0; i < 23; i += 1) expect(g.indexAt(g.x(i))).toBe(i);
      }
    }
  });

  it('survives one value, no values and a tiny width without NaN', () => {
    for (const vals of [[5], [] as number[]]) {
      for (const w of [1, 20, 40, 60]) {
        const g = chartGeometry({ w, h: 104, values: vals, domain: [0, 10], kind: 'bars' });
        expect(Number.isFinite(g.gutter) && Number.isFinite(g.step) && Number.isFinite(g.x(0))).toBe(true);
        expect(g.step).toBeGreaterThanOrEqual(0);
        expect(g.indexAt(g.x(0))).toBe(0);
        expect(g.points).toHaveLength(vals.length);
      }
    }
  });
});

describe('yTicks', () => {
  it('returns exactly three ascending values spanning the domain with the middle strictly between', () => {
    for (const domain of [[0, 100], [9, 22], [-5, 30], [0, 11], [0, 24], [-0.5, 0.5], [50, 51]] as const) {
      const t = yTicks(domain);
      expect(t, String(domain)).toHaveLength(3);
      expect(t[0]).toBe(domain[0]);
      expect(t[2]).toBe(domain[1]);
      expect(t[1]).toBeGreaterThan(t[0]);
      expect(t[1]).toBeLessThan(t[2]);
    }
  });

  it('stays finite and ascending for equal, reversed and non-finite domains', () => {
    for (const domain of [[5, 5], [0, 0], [10, 2], [Number.NaN, 4], [3, Number.POSITIVE_INFINITY], [Number.NaN, Number.NaN]] as const) {
      const t = yTicks(domain);
      expect(t, String(domain)).toHaveLength(3);
      expect(t.every(Number.isFinite), String(domain)).toBe(true);
      expect(t[0]).toBeLessThanOrEqual(t[1]);
      expect(t[1]).toBeLessThanOrEqual(t[2]);
    }
  });
});

describe('hourAnchor', () => {
  it('centres when the box fits, starts when it would spill left, ends when it would spill right', () => {
    expect(hourAnchor(100, 30, 0, 200)).toBe('middle');
    expect(hourAnchor(15, 30, 0, 200)).toBe('middle'); // box 0..30 fits exactly
    expect(hourAnchor(10, 30, 0, 200)).toBe('start');
    expect(hourAnchor(0, 30, 0, 200)).toBe('start');
    expect(hourAnchor(190, 30, 0, 200)).toBe('end');
    expect(hourAnchor(200, 30, 0, 200)).toBe('end');
    expect(hourAnchor(185, 30, 0, 200)).toBe('middle'); // box 170..200 fits exactly
  });

  it('respects a non-zero left bound (the gutter)', () => {
    expect(hourAnchor(35, 30, 28, 346)).toBe('start');
    expect(hourAnchor(60, 30, 28, 346)).toBe('middle');
  });
});

const OPTS: PlaceOptions = { left: 28, right: 346, top: 8, bottom: 80 };
const intersects = (a: { left: number; right: number; top: number; bottom: number }, b: { left: number; right: number; top: number; bottom: number }) =>
  a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom;
const req = (key: number, x: number, y: number, text: string, bar?: { top: number; bottom: number; left?: number; right?: number }): LabelRequest => ({ key, x, y, text, bar });
/** A bar column `width` wide centred on x (the label's own bar rect, so it can hold the text inside). */
const col = (x: number, top: number, bottom: number, width = 40) => ({ top, bottom, left: x - width / 2, right: x + width / 2 });

describe('placeLabels', () => {
  const assertSane = (placed: ReturnType<typeof placeLabels>, opts: PlaceOptions) => {
    const gap = opts.minGap ?? 4;
    for (const p of placed) {
      expect(p.box.left, `label ${p.key} left`).toBeGreaterThanOrEqual(opts.left - 1e-9);
      expect(p.box.right, `label ${p.key} right`).toBeLessThanOrEqual(opts.right + 1e-9);
      expect(p.box.top, `label ${p.key} top`).toBeGreaterThanOrEqual(opts.top - 1e-9);
      expect(p.box.bottom, `label ${p.key} bottom`).toBeLessThanOrEqual(opts.bottom + 1e-9);
      for (const a of opts.avoid ?? []) expect(intersects(p.box, a), `label ${p.key} vs avoid`).toBe(false);
      expect(Number.isFinite(p.x) && Number.isFinite(p.y)).toBe(true);
    }
    for (let i = 0; i < placed.length; i += 1) {
      for (let j = i + 1; j < placed.length; j += 1) {
        const a = placed[i].box; const b = placed[j].box;
        const verticalOverlap = a.top < b.bottom && b.top < a.bottom;
        const horizontalGap = Math.max(a.left - b.right, b.left - a.right);
        expect(!verticalOverlap || horizontalGap >= gap - 1e-9, `labels ${placed[i].key}/${placed[j].key} too close`).toBe(true);
      }
    }
  };

  it('places an unobstructed label above its anchor, centred, with a box of about text width', () => {
    const [p] = placeLabels([req(0, 100, 50, '70%')], OPTS);
    expect(p.key).toBe(0);
    expect(p.anchor).toBe('middle');
    expect(p.inside).toBe(false);
    expect(p.y).toBeLessThanOrEqual(50);
    expect(p.box.right - p.box.left).toBeCloseTo(3 * 7, 5);
    expect((p.box.left + p.box.right) / 2).toBeCloseTo(100, 5);
    assertSane([p], OPTS);
  });

  it('returns an empty list for no requests and keeps input order', () => {
    expect(placeLabels([], OPTS)).toEqual([]);
    const out = placeLabels([req(5, 60, 50, '1'), req(2, 150, 50, '2'), req(9, 250, 50, '3')], OPTS);
    expect(out.map((p) => p.key)).toEqual([5, 2, 9]);
  });

  it('clamps a label at the left edge inside [left, right] and anchors it so the text stays inside', () => {
    const [p] = placeLabels([req(0, 28, 50, '100%')], OPTS);
    expect(p.box.left).toBeGreaterThanOrEqual(OPTS.left);
    assertSane([p], OPTS);
  });

  it('clamps a label at the right edge (the last hour) instead of spilling', () => {
    const [p] = placeLabels([req(23, 346, 50, '100%')], OPTS);
    expect(p.box.right).toBeLessThanOrEqual(OPTS.right);
    assertSane([p], OPTS);
  });

  it('never leaves a label above opts.top: pushes it inside a tall bar, else drops it', () => {
    // anchor so high that the above-position pokes through the top
    const tall = placeLabels([req(0, 100, 12, '100%', col(100, 12, 70))], OPTS);
    expect(tall).toHaveLength(1);
    expect(tall[0].inside).toBe(true);
    expect(tall[0].box.top).toBeGreaterThanOrEqual(12 - 1e-9);
    expect(tall[0].box.bottom).toBeLessThanOrEqual(70 + 1e-9);
    assertSane(tall, OPTS);
    const stub = placeLabels([req(0, 100, 12, '100%', col(100, 12, 20))], OPTS);
    expect(stub, 'bar shorter than fontSize + 4 cannot hold a label').toEqual([]);
    const noBar = placeLabels([req(0, 100, 12, '100%')], OPTS);
    expect(noBar).toEqual([]);
  });

  it('honours avoid rectangles: moves inside the bar or drops, never overlapping', () => {
    const avoid = [{ left: 80, right: 120, top: 0, bottom: 40 }];
    const inBar = placeLabels([req(0, 100, 36, '90%', col(100, 36, 80))], { ...OPTS, avoid });
    expect(inBar).toHaveLength(1);
    expect(inBar[0].inside).toBe(true);
    assertSane(inBar, { ...OPTS, avoid });
    const dropped = placeLabels([req(0, 100, 36, '90%')], { ...OPTS, avoid });
    expect(dropped).toEqual([]);
    const clear = placeLabels([req(0, 200, 36, '90%')], { ...OPTS, avoid });
    expect(clear[0].inside).toBe(false);
  });

  it('keeps labels apart by minGap (default 4): a crowded row drops or inside-places, never overlaps', () => {
    const crowded = Array.from({ length: 12 }, (_, i) => req(i, 40 + i * 12, 60, '100%', col(40 + i * 12, 60, 78, 12)));
    const placed = placeLabels(crowded, OPTS);
    assertSane(placed, OPTS);
    expect(placed.length).toBeLessThan(crowded.length);
    const wide = { ...OPTS, minGap: 20 };
    assertSane(placeLabels(crowded, wide), wide);
  });

  it('all-100% adjacent precipitation peaks never collide', () => {
    const peaks = Array.from({ length: 24 }, (_, i) => req(i, 40 + i * 12.5, 22, '100%', col(40 + i * 12.5, 22, 80, 12)));
    const placed = placeLabels(peaks, OPTS);
    assertSane(placed, OPTS);
  });

  it('a peak at the last index with a wide label stays inside', () => {
    const placed = placeLabels([req(22, 330, 30, '100%'), req(23, 346, 30, '100%')], OPTS);
    assertSane(placed, OPTS);
  });

  it('honours custom charWidth and fontSize in the box', () => {
    const [p] = placeLabels([req(0, 150, 60, '12')], { ...OPTS, charWidth: 10, fontSize: 20 });
    expect(p.box.right - p.box.left).toBeCloseTo(20, 5);
    expect(p.box.bottom - p.box.top).toBeGreaterThan(15);
  });

  it('tiny / degenerate area never yields a box outside it or NaN', () => {
    const tiny: PlaceOptions = { left: 10, right: 20, top: 5, bottom: 30 };
    const placed = placeLabels([req(0, 15, 25, '100%'), req(1, 12, 25, '5')], tiny);
    for (const p of placed) expect(Number.isFinite(p.x) && Number.isFinite(p.y)).toBe(true);
    for (const p of placed) {
      // a label wider than the area cannot be clamped inside: it must be dropped
      expect(p.box.right - p.box.left).toBeLessThanOrEqual(tiny.right - tiny.left + 1e-9);
      assertSane([p], tiny);
    }
  });
});

describe('inside-bar fallback needs the text to fit the bar (fix #8 review)', () => {
  const blockedAbove = [{ left: 0, right: 400, top: 0, bottom: 60 }];
  const o: PlaceOptions = { ...OPTS, avoid: blockedAbove };

  it('a wide text over a narrow bar is dropped, not placed inside (changed expectation: earlier tests allowed any width)', () => {
    // "100%" is 4 * 7 = 28 px; a 14 px bar cannot hold it (28 > 14 + 4)
    expect(placeLabels([req(0, 100, 62, '100%', col(100, 62, 80, 14))], o)).toEqual([]);
  });

  it('goes inside when the estimated width <= bar width + 4', () => {
    const [p] = placeLabels([req(0, 100, 62, '100%', col(100, 62, 80, 24))], o);
    expect(p?.inside).toBe(true);
    // the text may overhang the bar by at most the 4 px slack (2 per side)
    expect(p.box.left).toBeGreaterThanOrEqual(88 - 2 - 1e-9);
    expect(p.box.right).toBeLessThanOrEqual(112 + 2 + 1e-9);
    const [short] = placeLabels([req(0, 100, 62, '9', col(100, 62, 80, 14))], o);
    expect(short?.inside).toBe(true);
  });

  it('a bar without left / right never yields an inside label', () => {
    expect(placeLabels([req(0, 100, 62, '9', { top: 62, bottom: 80 })], o)).toEqual([]);
  });
});

describe('textBox', () => {
  it('positions the box by anchor: start at x, middle centred, end ending at x; width = chars * charWidth', () => {
    const start = textBox(100, 50, '70%', 'start');
    expect(start.left).toBe(100);
    expect(start.right - start.left).toBeCloseTo(21, 8);
    const middle = textBox(100, 50, '70%', 'middle');
    expect((middle.left + middle.right) / 2).toBeCloseTo(100, 8);
    expect(middle.right - middle.left).toBeCloseTo(21, 8);
    const end = textBox(100, 50, '70%', 'end');
    expect(end.right).toBe(100);
    expect(end.right - end.left).toBeCloseTo(21, 8);
  });

  it('the box straddles the baseline: top above y, bottom below it, and honours charWidth / fontSize', () => {
    const b = textBox(0, 50, 'ab', 'start', 10, 20);
    expect(b.right - b.left).toBeCloseTo(20, 8);
    expect(b.top).toBeLessThan(50);
    expect(b.bottom).toBeGreaterThan(50);
    expect(b.bottom - b.top).toBeGreaterThanOrEqual(20 * 0.8);
  });

  it('an empty text has zero width and no NaN', () => {
    const b = textBox(10, 10, '', 'middle');
    expect(b.right - b.left).toBe(0);
    expect([b.left, b.right, b.top, b.bottom].every(Number.isFinite)).toBe(true);
  });
});

describe('placeThreshold', () => {
  const area = { left: 28, right: 346, top: 8 };
  const rect = (left: number, right: number, top: number, bottom: number) => ({ left, right, top, bottom });

  it('a free spot keeps the label end-anchored at the right edge', () => {
    const p = placeThreshold('Moderate', 50, { ...area, blocked: [] });
    expect(p).not.toBeNull();
    expect(p!.anchor).toBe('end');
    expect(p!.x).toBe(area.right);
    expect(p!.box.right).toBeCloseTo(area.right, 8);
  });

  it('a blocked right end relocates the label left, clear of every blocked rect and inside [left, right]', () => {
    const blocked = [rect(280, 350, 0, 100), rect(200, 240, 0, 100)];
    const p = placeThreshold('Moderate', 50, { ...area, blocked });
    expect(p).not.toBeNull();
    expect(p!.x).toBeLessThan(area.right);
    expect(p!.box.left).toBeGreaterThanOrEqual(area.left - 1e-9);
    expect(p!.box.right).toBeLessThanOrEqual(area.right + 1e-9);
    for (const b of blocked) expect(intersects(p!.box, b)).toBe(false);
  });

  it('returns null when nowhere is free (or the text is wider than the area)', () => {
    expect(placeThreshold('Moderate', 50, { ...area, blocked: [rect(0, 400, 0, 100)] })).toBeNull();
    expect(placeThreshold('Unhealthy (sens.) and much longer', 50, { left: 28, right: 100, top: 8, blocked: [] })).toBeNull();
  });

  it('never goes above the allowed top', () => {
    const p = placeThreshold('High', 10, { ...area, blocked: [] });
    if (p) expect(p.box.top).toBeGreaterThanOrEqual(area.top - 1e-9);
  });

  it('honours a custom step when searching left', () => {
    const blocked = [rect(300, 350, 0, 100)];
    const p = placeThreshold('High', 50, { ...area, step: 5, blocked });
    expect(p).not.toBeNull();
    expect(intersects(p!.box, blocked[0])).toBe(false);
  });
});
