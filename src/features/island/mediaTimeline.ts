/**
 * Pure helpers for the island panel's Media tab timeline (A2 "Scrub Preview"): clock text, the extrapolated playhead,
 * the wave's played / preview / back tint, the seek and volume key steps and the paused "settle" of the wave.
 * No DOM, no feed access.
 */

/** Seek keys: arrows step 5 s, Page Up / Page Down 30 s; End lands just before the end (not on it, which would skip). */
export const SEEK_STEP_MS = 5_000;
export const SEEK_PAGE_MS = 30_000;
const SEEK_END_FRACTION = 0.999;
/** Volume keys and the wheel: 5 points per step, Page Up / Page Down 10. */
export const VOLUME_STEP = 5;
export const VOLUME_PAGE = 10;
/** How long a committed seek wins over the feed while the backend confirms it (an app may report the jump late). */
export const OPTIMISTIC_HOLD_MS = 1_500;
/**
 * How long a set volume or mute wins over the feed after the last change (a drag holds it throughout). The backend
 * re-reads and republishes the mixer right after its own change, so the confirmation lands well within this; if it never
 * does, the row returns to the reported level before the tooltip has faded.
 */
export const VOLUME_HOLD_MS = 800;
/** A key or wheel step shows the slider's tooltip this long. */
export const TIP_FLASH_MS = 900;
/** Cadence of the elapsed-time tick while playing. */
export const POSITION_TICK_MS = 250;
/** Cadence of the paused settle and its per-tick blend toward the low tide line. */
export const SETTLE_TICK_MS = 62;
const SETTLE_KEEP = 0.86;
const SETTLE_TIDE = 0.1;
const SETTLE_EPSILON = 0.002;

const clamp = (value: number, low: number, high: number) => Math.min(high, Math.max(low, value));

/** Milliseconds as `m:ss`, or `h:mm:ss` from one hour; seconds are floored, negatives and non-finite read 0:00. */
export function formatClock(ms: number): string {
  const total = Number.isFinite(ms) ? Math.max(0, Math.floor(ms / 1000)) : 0;
  const hours = Math.floor(total / 3600);
  const minutes = Math.floor((total % 3600) / 60);
  const seconds = String(total % 60).padStart(2, '0');
  return hours ? `${hours}:${String(minutes).padStart(2, '0')}:${seconds}` : `${minutes}:${seconds}`;
}

export interface TimelineSample {
  status: string;
  positionMs: number | null;
  durationMs: number | null;
  positionUpdatedAtMs: number | null;
}

/**
 * The playhead at `now` (epoch ms): the sampled position plus the sample's age while playing (never negative, capped
 * at the duration); frozen otherwise. Null without a duration (a live stream or an app without a timeline).
 */
export function playheadAt(sample: TimelineSample, now: number): number | null {
  const { durationMs } = sample;
  if (durationMs === null || !(durationMs > 0)) return null;
  const base = sample.positionMs ?? 0;
  const age = sample.status === 'playing' && sample.positionUpdatedAtMs !== null ? Math.max(0, now - sample.positionUpdatedAtMs) : 0;
  return clamp(base + age, 0, durationMs);
}

export type WaveTint = 'played' | 'preview' | 'back' | '';

/**
 * Tint of bar `index` of `count` (bar centre x = (index + 0.5) / count) for a playhead and an optional hover / drag
 * target, both as fractions of the track: bars left of the playhead are played; a target ahead paints playhead..target
 * as preview, a target behind paints target..playhead as back. The wave is loudness history, so this is decorative.
 */
export function waveTint(index: number, count: number, playhead: number, target: number | null): WaveTint {
  const x = (index + 0.5) / count;
  if (target !== null) {
    if (target > playhead && x >= playhead && x < target) return 'preview';
    if (target < playhead && x >= target && x < playhead) return 'back';
  }
  return x < playhead ? 'played' : '';
}

/** Seek target for a slider key, clamped to the track; null for keys the slider does not handle. */
export function seekKeyTarget(key: string, positionMs: number, durationMs: number): number | null {
  let target: number;
  switch (key) {
    case 'ArrowRight':
    case 'ArrowUp':
      target = positionMs + SEEK_STEP_MS;
      break;
    case 'ArrowLeft':
    case 'ArrowDown':
      target = positionMs - SEEK_STEP_MS;
      break;
    case 'PageUp':
      target = positionMs + SEEK_PAGE_MS;
      break;
    case 'PageDown':
      target = positionMs - SEEK_PAGE_MS;
      break;
    case 'Home':
      target = 0;
      break;
    case 'End':
      target = durationMs * SEEK_END_FRACTION;
      break;
    default:
      return null;
  }
  return Math.round(clamp(target, 0, durationMs));
}

/** Volume (integer 0..100) for a slider key; null for keys the slider does not handle. */
export function volumeKeyTarget(key: string, percent: number): number | null {
  const steps: Record<string, number> = {
    ArrowRight: VOLUME_STEP, ArrowUp: VOLUME_STEP, ArrowLeft: -VOLUME_STEP, ArrowDown: -VOLUME_STEP, PageUp: VOLUME_PAGE, PageDown: -VOLUME_PAGE
  };
  if (key === 'Home') return 0;
  if (key === 'End') return 100;
  if (!(key in steps)) return null;
  return clampPercent(percent + steps[key]);
}

/** An integer percent in 0..100 (non-finite reads 0). */
export function clampPercent(value: number): number {
  return Number.isFinite(value) ? Math.round(clamp(value, 0, 100)) : 0;
}

export type VolumeGlyph = 'off' | 'zero' | 'low' | 'high';

/** Speaker glyph for an effective level (0 when muted): off at 0, then one, two or three waves by thirds. */
export function volumeGlyph(percent: number): VolumeGlyph {
  if (!(percent > 0)) return 'off';
  if (percent < 34) return 'zero';
  if (percent < 67) return 'low';
  return 'high';
}

/**
 * One paused "settle" step: every bar blends 14% toward a low tide line, so the shape sinks instead of freezing.
 * Returns the SAME array once every bar has reached the line (nothing left to animate).
 */
export function settleLevels(history: readonly number[]): readonly number[] {
  if (history.every((level) => Math.abs(level - SETTLE_TIDE) < SETTLE_EPSILON)) return history;
  return history.map((level) => (Number.isFinite(level) ? level : 0) * SETTLE_KEEP + SETTLE_TIDE * (1 - SETTLE_KEEP));
}
