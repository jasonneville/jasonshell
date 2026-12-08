// Pure geometry of the Weather tab's 24 hour graph (mirrors the V3 mockup's chart()): hours evenly spaced between 12 px
// insets, a baseline 24 px above the bottom for the axis labels, and a linear y scale over the metric's domain. No DOM.
import type { MetricKind } from '../../features/island/weatherMetrics';

export interface ChartPoint { x: number; y: number }

export interface ChartInput {
  w: number;
  h: number;
  values: readonly (number | null)[];
  domain: readonly [number, number];
  kind: MetricKind;
}

export interface ChartGeometry {
  inset: number;
  step: number;
  top: number;
  bottom: number;
  axisY: number;
  x: (i: number) => number;
  y: (v: number) => number;
  /** One point per value; null where the value is missing (a gap, never a zero). */
  points: (ChartPoint | null)[];
  /** The nearest hour index for an x in viewBox units, clamped to the ends. */
  indexAt: (svgX: number) => number;
}

const INSET = 12;
const finite = (value: unknown): value is number => typeof value === 'number' && Number.isFinite(value);

export function chartGeometry({ w, h, values, domain, kind }: ChartInput): ChartGeometry {
  const width = finite(w) && w > 2 * INSET ? w : 2 * INSET + 1;
  const height = finite(h) && h > 60 ? h : 60;
  const n = values.length;
  const step = n > 1 ? (width - 2 * INSET) / (n - 1) : 0;
  const top = kind === 'wind' ? 30 : 20;
  const bottom = height - 24;
  const axisY = height - 6;
  const low = finite(domain[0]) ? domain[0] : 0;
  const high = finite(domain[1]) ? domain[1] : low + 1;
  const span = high - low || 1;
  const x = (i: number) => INSET + i * step;
  const y = (v: number) => {
    if (v === low) return bottom;
    if (v === high) return top;
    return bottom - ((v - low) / span) * (bottom - top);
  };
  const points = values.map((value, index) => (finite(value) ? { x: x(index), y: y(value) } : null));
  const indexAt = (svgX: number) => {
    if (n <= 1 || step === 0 || !finite(svgX)) return 0;
    return Math.max(0, Math.min(n - 1, Math.round((svgX - INSET) / step)));
  };
  return { inset: INSET, step, top, bottom, axisY, x, y, points, indexAt };
}

const f1 = (value: number) => (Math.round(value * 10) / 10).toString();

/** Runs of consecutive points (a null splits the line). */
export function segments(points: readonly (ChartPoint | null)[]): ChartPoint[][] {
  const runs: ChartPoint[][] = [];
  let run: ChartPoint[] = [];
  for (const point of points) {
    if (point) run.push(point);
    else if (run.length) {
      runs.push(run);
      run = [];
    }
  }
  if (run.length) runs.push(run);
  return runs;
}

/** A smooth path through the points (monotone cubic: no overshoot above a peak or below a trough). */
export function smoothPath(run: readonly ChartPoint[]): string {
  if (run.length === 0) return '';
  if (run.length === 1) return `M${f1(run[0].x)} ${f1(run[0].y)}`;
  const n = run.length;
  const slopes: number[] = [];
  for (let i = 0; i < n - 1; i += 1) {
    const dx = run[i + 1].x - run[i].x;
    slopes.push(dx === 0 ? 0 : (run[i + 1].y - run[i].y) / dx);
  }
  const tangents = run.map((_, i) => {
    if (i === 0) return slopes[0];
    if (i === n - 1) return slopes[n - 2];
    const a = slopes[i - 1];
    const b = slopes[i];
    return a * b <= 0 ? 0 : (2 * a * b) / (a + b);
  });
  let d = `M${f1(run[0].x)} ${f1(run[0].y)}`;
  for (let i = 0; i < n - 1; i += 1) {
    const p = run[i];
    const q = run[i + 1];
    const third = (q.x - p.x) / 3;
    d += ` C${f1(p.x + third)} ${f1(p.y + tangents[i] * third)} ${f1(q.x - third)} ${f1(q.y - tangents[i + 1] * third)} ${f1(q.x)} ${f1(q.y)}`;
  }
  return d;
}

/** The smooth line closed down to the baseline, for the filled area under it. */
export function areaPath(run: readonly ChartPoint[], bottom: number): string {
  if (run.length < 2) return '';
  return `${smoothPath(run)} L${f1(run[run.length - 1].x)} ${f1(bottom)} L${f1(run[0].x)} ${f1(bottom)} Z`;
}

/** The band between an upper run (gusts) and a lower run (wind) of the same hours. */
export function bandPath(upper: readonly ChartPoint[], lower: readonly ChartPoint[]): string {
  if (upper.length < 2 || lower.length !== upper.length) return '';
  const back = [...lower].reverse().map((point) => `L${f1(point.x)} ${f1(point.y)}`).join(' ');
  return `${smoothPath(upper)} ${back} Z`;
}
