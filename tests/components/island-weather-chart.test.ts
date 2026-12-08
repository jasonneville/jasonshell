import { describe, expect, it } from 'vitest';
import { chartGeometry } from '../../src/components/island/weatherChart';

// Pure geometry of the 24 hour graph (RED until src/components/island/weatherChart.ts exists). Mirrors the mockup chart():
//   chartGeometry({ w, h, values, domain: [min, max], kind: 'line' | 'bars' | 'wind' | 'area' }) returns
//   { inset: 12, step, top, bottom, axisY, x(i), y(v), points, indexAt(svgX) }
//     step = (w - 2*inset) / (n - 1) with n = values.length; x(i) = inset + i*step; top = 20 (30 for 'wind': room for the arrows),
//     bottom = h - 24, axisY = h - 6; y(min) = bottom, y(max) = top, linear in between; points[i] = {x, y} or null for a null value;
//     indexAt(svgX) = the nearest hour index, clamped to 0..n-1 (pointer to hour).
const values = Array.from({ length: 24 }, (_, index) => index * 4);

describe('chartGeometry', () => {
  it('lays hours out evenly between the insets: first at x 12, last at w - 12', () => {
    const g = chartGeometry({ w: 346, h: 104, values, domain: [0, 100], kind: 'line' });
    expect(g.inset).toBe(12);
    expect(g.step).toBeCloseTo((346 - 24) / 23, 10);
    expect(g.x(0)).toBe(12);
    expect(g.x(23)).toBeCloseTo(334, 8);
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
