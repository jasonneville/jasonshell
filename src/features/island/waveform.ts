/** Pure helpers for the island pill's live waveform (no DOM, no feed access). */

/** Number of bars in the pill waveform. */
export const WAVEFORM_BARS = 9;

/** Number of bars in the island panel's ambient wave behind the seek bar (same one-scalar history, a longer window). */
export const PANEL_WAVEFORM_BARS = 48;

/** Smallest drawn bar scale, so silence still reads as a row of short bars rather than an empty gap. */
export const MIN_BAR_SCALE = 0.16;

/**
 * Linear peaks below this are treated as silence (about -60 dBFS): drawn flat and left out of the range tracking. The
 * native meter quantises peaks to 0.01, so in practice anything under ~0.005 already arrives as 0 and the effective
 * floor is about -46 dBFS.
 */
const SILENCE_FLOOR = 0.001;
/**
 * Per-frame (~30 Hz) release of the loud envelope: 0.4 dB/frame, about 12 dB/s. Fast enough that a quiet track after
 * a loud one regains full height within two seconds; slow enough that the gap between beats (~0.5 s) still reads low.
 */
const TOP_RELEASE_DB = 0.4;
/**
 * Per-frame rise of the quiet envelope: 0.4 dB/frame, about 12 dB/s. A lone dip (a breath, a fade-in) widens the window
 * for a second or two at most, then loud music flows again instead of pinning at the top.
 */
const BOTTOM_RISE_DB = 0.4;
/** Smoothing of the running centre (EMA weight per frame, ~10-frame memory); anchors the minimum window. */
const CENTRE_WEIGHT = 0.1;
/**
 * Narrowest displayed window. Mastered music only moves a few dB frame to frame, so the window must be tight for its
 * beats to show; it still stops a steady tone or room noise from being stretched across the full height.
 */
const MIN_SPAN_DB = 4.5;
/**
 * Widest displayed window: the quiet envelope is pulled up to within this of the loud one, so a single very quiet frame
 * can never squash the loud range into the top of the bars (about the dynamic range of expressive music).
 */
const MAX_SPAN_DB = 18;

const clamp01 = (value: number): number => Math.min(1, Math.max(0, value));

/** Reads the `audio-peak` wire payload: a finite `peak` clamped to 0..1, or `null` when malformed. */
export function parseAudioPeak(value: unknown): number | null {
  if (typeof value !== 'object' || value === null || Array.isArray(value)) {
    return null;
  }
  const peak = (value as { peak?: unknown }).peak;
  if (typeof peak !== 'number' || !Number.isFinite(peak)) {
    return null;
  }
  return clamp01(peak);
}

/**
 * Appends `level` as the newest (rightmost) bar. The result always has `size` entries: the oldest are dropped and a
 * short history is zero padded on the left. Never mutates `history`; a non-finite level pushes 0, others are clamped.
 */
export function pushLevel(history: readonly number[], level: number, size = WAVEFORM_BARS): number[] {
  const next = Number.isFinite(level) ? clamp01(level) : 0;
  const kept = history.slice(Math.max(0, history.length - (size - 1)));
  const padded = [...new Array<number>(Math.max(0, size - 1 - kept.length)).fill(0), ...kept];
  return [...padded, next];
}

export interface LevelShaper {
  /** Maps one linear peak (0..1) to a bar height (0..1) relative to the recent range, and advances the envelopes. */
  shape(peak: number): number;
  /** Forgets the tracked range (a new hold of the feed starts fresh). */
  reset(): void;
}

/**
 * Auto-ranging peak -> bar height. A fixed dB window pins every bar for loud, compressed music (peaks sit at -6..0
 * dBFS), so heights are drawn relative to the recent range instead:
 *  * in decibels, a loud envelope (instant attack, steady release) and a quiet envelope (instant fall, steady rise),
 *    never more than MAX_SPAN_DB apart, so one dip or a quiet-then-loud track change cannot flatten the bars for long;
 *  * the window is never narrower than MIN_SPAN_DB around a running centre, so a steady level lands mid-height;
 *  * silence (and non-finite input) is 0 and does not disturb the range, so gaps between tracks keep the scale.
 * Deterministic and frame-count based (no clock): one `shape` call per feed frame.
 */
export function createLevelShaper(): LevelShaper {
  let top = Number.NaN;
  let bottom = Number.NaN;
  let centre = Number.NaN;

  return {
    shape(peak) {
      if (!Number.isFinite(peak) || peak < SILENCE_FLOOR) return 0;
      const decibels = 20 * Math.log10(Math.min(peak, 1));
      if (Number.isNaN(centre)) {
        top = decibels;
        bottom = decibels;
        centre = decibels;
      } else {
        top = Math.max(decibels, top - TOP_RELEASE_DB);
        bottom = Math.min(decibels, bottom + BOTTOM_RISE_DB);
        centre += (decibels - centre) * CENTRE_WEIGHT;
      }
      bottom = Math.max(bottom, top - MAX_SPAN_DB);
      const high = Math.max(top, centre + MIN_SPAN_DB / 2);
      const low = Math.min(bottom, centre - MIN_SPAN_DB / 2);
      return clamp01((decibels - low) / (high - low));
    },
    reset() {
      top = Number.NaN;
      bottom = Number.NaN;
      centre = Number.NaN;
    }
  };
}
