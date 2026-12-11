// Pure geometry of the Weather tab's 24 hour graph (mirrors the V3 mockup's chart()): a 28 px left gutter for the y tick
// text, hours evenly spaced from 7 px right of the gutter (room for half a bar) to 12 px inside the right edge, a baseline
// 24 px above the bottom for the hour labels, and a linear y scale over the metric's domain. Also the label helpers: three
// y ticks, hour label anchoring and collision-free value label placement. No DOM.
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
  /** Right inset of the last hour. */
  inset: number;
  /** Width of the left y-tick gutter; every mark starts right of it. */
  gutter: number;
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
const GUTTER = 28;
/** The first hour sits this far right of the gutter, so half of the widest bar (14 px) still clears it. */
const LEAD = 7;
const finite = (value: unknown): value is number => typeof value === 'number' && Number.isFinite(value);

export function chartGeometry({ w, h, values, domain, kind }: ChartInput): ChartGeometry {
  const first = GUTTER + LEAD;
  const width = finite(w) && w > first + INSET ? w : first + INSET + 1;
  const height = finite(h) && h > 60 ? h : 60;
  const n = values.length;
  const step = n > 1 ? (width - INSET - first) / (n - 1) : 0;
  const top = kind === 'wind' ? 30 : 20;
  const bottom = height - 24;
  const axisY = height - 6;
  const low = finite(domain[0]) ? domain[0] : 0;
  const high = finite(domain[1]) ? domain[1] : low + 1;
  const span = high - low || 1;
  const x = (i: number) => first + i * step;
  const y = (v: number) => {
    if (v === low) return bottom;
    if (v === high) return top;
    return bottom - ((v - low) / span) * (bottom - top);
  };
  const points = values.map((value, index) => (finite(value) ? { x: x(index), y: y(value) } : null));
  const indexAt = (svgX: number) => {
    if (n <= 1 || step === 0 || !finite(svgX)) return 0;
    return Math.max(0, Math.min(n - 1, Math.round((svgX - first) / step)));
  };
  return { inset: INSET, gutter: GUTTER, step, top, bottom, axisY, x, y, points, indexAt };
}

const f1 = (value: number) => (Math.round(value * 10) / 10).toString();

/**
 * Three y ticks for a domain: its ends and a middle between them (a whole number when the span allows one). Always three
 * finite ascending numbers, even for an empty, reversed or non-finite domain.
 */
export function yTicks(domain: readonly [number, number]): number[] {
  let low = finite(domain[0]) ? domain[0] : finite(domain[1]) ? domain[1] - 1 : 0;
  let high = finite(domain[1]) ? domain[1] : low + 1;
  if (high < low) [low, high] = [high, low];
  if (high === low) return [low, low, low];
  const exact = (low + high) / 2;
  const whole = Math.round(exact);
  return [low, whole > low && whole < high ? whole : exact, high];
}

export type TextAnchor = 'start' | 'middle' | 'end';

/** Anchor for a text centred on x: middle when its box fits in [left, right], else start (left spill) or end (right spill). */
export function hourAnchor(x: number, textWidth: number, left: number, right: number): TextAnchor {
  const half = textWidth / 2;
  if (x - half < left) return 'start';
  if (x + half > right) return 'end';
  return 'middle';
}

export interface Rect { left: number; right: number; top: number; bottom: number }

export interface LabelRequest {
  key: number;
  /** The anchor's x (the hour). */
  x: number;
  /** The desired baseline, above the mark. */
  y: number;
  text: string;
  /** A second baseline tried when the first is blocked (for example below a line's dot). */
  alt?: number;
  /** The bar under the label: a blocked label may move inside it when the bar is tall enough. With left / right, the
   * bar's own rect in `avoid` does not block a label inside it. Without them the label never goes inside. */
  bar?: { top: number; bottom: number; left?: number; right?: number };
}

export interface PlaceOptions {
  left: number;
  right: number;
  top: number;
  bottom: number;
  /** Least horizontal gap between two labels on the same line (default 4). */
  minGap?: number;
  /** Estimated advance per character (default 7). */
  charWidth?: number;
  /** Font size; the box runs 0.8 em above the baseline and 0.2 em below (default 12). */
  fontSize?: number;
  /** Marks and fixed text no label may touch. */
  avoid?: readonly Rect[];
}

export interface PlacedLabel {
  key: number;
  /** The text's x for its anchor. */
  x: number;
  /** Baseline. */
  y: number;
  anchor: TextAnchor;
  /** Inside its bar (drawn in a contrasting fill). */
  inside: boolean;
  box: Rect;
}

const EPS = 1e-9;
const intersects = (a: Rect, b: Rect) => a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom;
const within = (inner: Rect, outer: Rect) =>
  inner.left >= outer.left - 0.5 && inner.right <= outer.right + 0.5 && inner.top >= outer.top - 0.5 && inner.bottom <= outer.bottom + 0.5;

/** The estimated box of a text: `charWidth` per character, 0.8 em above the baseline and 0.2 em below. */
export function textBox(x: number, y: number, text: string, anchor: TextAnchor, charWidth = 7, fontSize = 12): Rect {
  const width = (typeof text === 'string' ? text.length : 0) * charWidth;
  const left = anchor === 'middle' ? x - width / 2 : anchor === 'end' ? x - width : x;
  return { left, right: left + width, top: y - fontSize * 0.8, bottom: y + fontSize * 0.2 };
}

export interface ThresholdOptions {
  left: number;
  right: number;
  top: number;
  charWidth?: number;
  fontSize?: number;
  /** How far each retry moves left (default 4, at least 1). */
  step?: number;
  blocked: readonly Rect[];
}

/**
 * Spot for a threshold rule's label at baseline y: end anchored at `right`, else moved left by `step` until its box clears
 * every blocked rect, stays inside [left, right] and below `top`. Null when there is no such spot (the rule goes unlabelled).
 */
export function placeThreshold(text: string, y: number, opts: ThresholdOptions): { x: number; y: number; anchor: 'end'; box: Rect } | null {
  const charWidth = finite(opts.charWidth) && opts.charWidth > 0 ? opts.charWidth : 7;
  const fontSize = finite(opts.fontSize) && opts.fontSize > 0 ? opts.fontSize : 12;
  const step = finite(opts.step) ? Math.max(1, opts.step) : 4;
  if (typeof text !== 'string' || text.length === 0 || ![y, opts.left, opts.right, opts.top].every(finite)) return null;
  const width = text.length * charWidth;
  for (let right = opts.right; right - width >= opts.left - EPS; right -= step) {
    const box = textBox(right, y, text, 'end', charWidth, fontSize);
    if (box.top >= opts.top - EPS && opts.blocked.every((rect) => !intersects(rect, box))) return { x: right, y, anchor: 'end', box };
  }
  return null;
}

/** The top of the tallest bar (smallest y) whose span meets [x - half, x + half]; null when none does. */
export function barSkyline(bars: readonly Rect[], x: number, half: number): number | null {
  let top: number | null = null;
  for (const bar of bars) {
    if (bar.left < x + half && bar.right > x - half && (top === null || bar.top < top)) top = bar.top;
  }
  return top;
}

/**
 * Places value labels without collisions, in input order (earlier labels win). Each label is centred on its x and clamped
 * into [left, right] (anchored start / end when clamped, so the real text cannot spill), tried at its baseline, then at
 * `alt`, then inside its bar when the bar is at least fontSize + 4 tall and the text is at most 4 px wider than the bar (bar.left / right
 * required); a label that fits none of them, or is wider than
 * the area, is dropped. A placed box lies inside the area, touches no `avoid` rect and keeps `minGap` from every other
 * placed box it shares a line with.
 */
export function placeLabels(items: readonly LabelRequest[], opts: PlaceOptions): PlacedLabel[] {
  const gap = finite(opts.minGap) ? Math.max(0, opts.minGap) : 4;
  const charWidth = finite(opts.charWidth) && opts.charWidth > 0 ? opts.charWidth : 7;
  const fontSize = finite(opts.fontSize) && opts.fontSize > 0 ? opts.fontSize : 12;
  const ascent = fontSize * 0.8;
  const descent = fontSize * 0.2;
  const avoid = opts.avoid ?? [];
  const placed: PlacedLabel[] = [];
  if (![opts.left, opts.right, opts.top, opts.bottom].every(finite)) return placed;

  const tooClose = (a: Rect, b: Rect) => a.top < b.bottom && b.top < a.bottom && Math.max(a.left - b.right, b.left - a.right) < gap - EPS;

  for (const item of items) {
    const text = typeof item.text === 'string' ? item.text : '';
    const width = text.length * charWidth;
    if (!finite(item.x) || !finite(item.y) || width <= 0 || width > opts.right - opts.left + EPS) continue;
    let left = item.x - width / 2;
    let anchor: TextAnchor = 'middle';
    if (left < opts.left) {
      left = opts.left;
      anchor = 'start';
    } else if (left + width > opts.right) {
      left = opts.right - width;
      anchor = 'end';
    }
    const textX = anchor === 'start' ? left : anchor === 'end' ? left + width : left + width / 2;
    const boxAt = (baseline: number): Rect => ({ left, right: left + width, top: baseline - ascent, bottom: baseline + descent });
    const clear = (box: Rect, own: Rect | null) =>
      box.top >= opts.top - EPS &&
      box.bottom <= opts.bottom + EPS &&
      avoid.every((rect) => (own !== null && within(rect, own)) || !intersects(rect, box)) &&
      placed.every((other) => !tooClose(other.box, box));
    const put = (baseline: number, inside: boolean, box: Rect) => {
      placed.push({ key: item.key, x: textX, y: baseline, anchor, inside, box });
    };

    let done = false;
    for (const baseline of [item.y, item.alt]) {
      if (!finite(baseline)) continue;
      const box = boxAt(baseline);
      if (clear(box, null)) {
        put(baseline, false, box);
        done = true;
        break;
      }
    }
    const bar = item.bar;
    if (done || !bar || !finite(bar.top) || !finite(bar.bottom) || bar.bottom - bar.top < fontSize + 4) continue;
    // Inside only when the text (about) fits the bar's width: a bar without a known width never takes a label.
    if (!finite(bar.left) || !finite(bar.right) || width > bar.right - bar.left + 4 + EPS) continue;
    const own = { left: bar.left, right: bar.right, top: bar.top, bottom: bar.bottom };
    // Inside the bar: from just under its top, else just under whatever blocks that spot, while the box fits the bar.
    const first = bar.top + 2;
    const tops = [first, ...[...avoid, ...placed.map((other) => other.box)].map((rect) => rect.bottom + 1)]
      .filter((top) => top >= first && top + fontSize <= bar.bottom + EPS)
      .sort((a, b) => a - b);
    for (const top of tops) {
      const baseline = top + ascent;
      const box = boxAt(baseline);
      if (clear(box, own)) {
        put(baseline, true, box);
        break;
      }
    }
  }
  return placed;
}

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
