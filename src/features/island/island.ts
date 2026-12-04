// Pure helpers for the top-bar island pill and its panel: resting state, the CPU/memory alert, the pill's accessible
// name and the ring text. No DOM, no feed access: TopBarIslandPill.svelte and IslandPanelSurface.svelte own those.
import type { MediaSession } from '../../ipc/bindings.js';

/** CPU or memory at or above this whole percent turns the pill and the panel ring into an alert. */
export const ISLAND_ALERT_THRESHOLD = 85;

export type IslandPillState = 'idle' | 'playing' | 'paused';
export type IslandAlert = 'cpu' | 'memory' | 'both';

const isMetric = (value: number | null | undefined): value is number => typeof value === 'number' && !Number.isNaN(value);
const alerting = (value: number | null | undefined): boolean => isMetric(value) && value >= ISLAND_ALERT_THRESHOLD;

/** No session is idle; only `playing` animates; every other status reads as paused. */
export function islandPillState(session: MediaSession | null): IslandPillState {
  if (!session) return 'idle';
  return session.status === 'playing' ? 'playing' : 'paused';
}

/** Which metric is at or above the threshold; unavailable and NaN values never alert. */
export function islandAlert(cpuPercent: number | null, memoryPercent: number | null): IslandAlert | null {
  const cpu = alerting(cpuPercent);
  const memory = alerting(memoryPercent);
  if (cpu && memory) return 'both';
  if (cpu) return 'cpu';
  if (memory) return 'memory';
  return null;
}

const wholePercent = (value: number): number => Math.min(100, Math.max(0, Math.round(value)));

/** "Song by Artist", else the title, else the app name. */
function trackName(session: MediaSession): string {
  const title = session.title.trim();
  const artist = session.artist.trim();
  if (!title) return session.appName.trim();
  return artist ? `${title} by ${artist}` : title;
}

/**
 * "Now playing: Song by Artist. CPU 23%, memory 41%" or "Nothing playing. CPU 23%, memory 41%". An unavailable metric
 * drops out of the sentence, so the name never reads NaN, undefined or null.
 */
export function islandAriaLabel(session: MediaSession | null, cpuPercent: number | null, memoryPercent: number | null): string {
  const track = session ? trackName(session) : '';
  const lead = session ? (track ? `Now playing: ${track}.` : 'Now playing.') : 'Nothing playing.';
  const metrics = [
    isMetric(cpuPercent) ? `CPU ${wholePercent(cpuPercent)}%` : '',
    isMetric(memoryPercent) ? `memory ${wholePercent(memoryPercent)}%` : ''
  ].filter(Boolean);
  return metrics.length > 0 ? `${lead} ${metrics.join(', ')}` : lead;
}

/** Whole percent ("23%", clamped to 0..100) or the unavailable dash. */
export function ringPercentText(value: number | null): string {
  return isMetric(value) ? `${wholePercent(value)}%` : '—';
}

/** The ring's filled fraction, 0..1 (0 while unavailable). */
export function ringFraction(value: number | null): number {
  return isMetric(value) ? wholePercent(value) / 100 : 0;
}

export interface IslandMetrics {
  cpuPercent: number | null;
  memoryPercent: number | null;
}

const metricOf = (value: unknown): number | null =>
  typeof value === 'number' && Number.isFinite(value) && value >= 0 && value <= 100 ? value : null;

/**
 * CPU and memory from a `system-status` payload, each read on its own: a missing, mistyped or out-of-range metric is
 * unavailable (null) without hiding the other one. Null for a payload that is not an object.
 */
export function parseIslandMetrics(value: unknown): IslandMetrics | null {
  if (typeof value !== 'object' || value === null || Array.isArray(value)) return null;
  const record = value as Record<string, unknown>;
  return { cpuPercent: metricOf(record.cpuPercent), memoryPercent: metricOf(record.memoryPercent) };
}
