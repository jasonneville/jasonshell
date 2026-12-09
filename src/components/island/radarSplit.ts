import { RADAR_MIN_HEIGHT } from '../../features/island/panelLayout';

// The split between the radar card and the 24 hour graph in the Weather tab's graph column (wide and xwide with the radar
// card). The two share one "room": the radar slot plus the graph's drawn height. The user moves the splitter between them;
// the choice is kept as the graph's share of that room, so a window resize keeps the proportion. The share is persisted as
// `radarSplit` in the saved weather settings (IslandWeatherTab.svelte writes it when a change is final), so it survives a
// reopen and an app restart; the session store below only bridges the window until a save lands. A double-click returns to the default.

/** Smallest graph the splitter allows (the curve, the night bands and the hour axis stay legible). */
export const SPLIT_GRAPH_MIN = 120;
/** Smallest radar card the splitter allows: the same floor as the radar placement. */
export const SPLIT_RADAR_MIN = RADAR_MIN_HEIGHT;
/** Default graph: a little shorter than the layout's graph height, which gives the radar the difference. */
export const SPLIT_DEFAULT_GRAPH_SCALE = 0.85;
/** Arrow-key step and Page Up / Page Down step, in px. */
export const SPLIT_STEP = 16;
export const SPLIT_PAGE_STEP = 64;

export interface SplitBounds {
  min: number;
  max: number;
}

/** The graph heights the splitter allows in `room` px (both floors kept; a room too small for both splits it pro rata). */
export function splitBounds(room: number): SplitBounds {
  const total = Number.isFinite(room) ? Math.max(0, Math.round(room)) : 0;
  if (total >= SPLIT_GRAPH_MIN + SPLIT_RADAR_MIN) return { min: SPLIT_GRAPH_MIN, max: total - SPLIT_RADAR_MIN };
  const fixed = Math.round((total * SPLIT_GRAPH_MIN) / (SPLIT_GRAPH_MIN + SPLIT_RADAR_MIN));
  return { min: fixed, max: fixed };
}

/** The default graph height for a layout graph height (never below the graph floor). */
export function defaultSplitGraph(layoutGraphHeight: number): number {
  return Math.max(SPLIT_GRAPH_MIN, Math.round(layoutGraphHeight * SPLIT_DEFAULT_GRAPH_SCALE));
}

/**
 * The graph height to draw: the user's share of `room` when set, else the default, clamped to the bounds. Before the room
 * is measured (0) the default is used unclamped by the room.
 */
export function splitGraphHeight(room: number, layoutGraphHeight: number, share: number | null): number {
  const fallback = defaultSplitGraph(layoutGraphHeight);
  if (!(room > 0)) return fallback;
  const wanted = share !== null && Number.isFinite(share) ? share * room : fallback;
  const { min, max } = splitBounds(room);
  return Math.min(max, Math.max(min, Math.round(wanted)));
}

/** The share of `room` a graph height stands for (clamped to the bounds first). */
export function splitShare(room: number, graphHeight: number): number | null {
  if (!(room > 0)) return null;
  const { min, max } = splitBounds(room);
  return Math.min(max, Math.max(min, Math.round(graphHeight))) / room;
}

// One choice per panel window for its session: the tab remounts its column on a tier change or a reopen.
let sessionShare: number | null = null;

export function sessionSplitShare(): number | null {
  return sessionShare;
}

export function setSessionSplitShare(share: number | null): void {
  sessionShare = share !== null && Number.isFinite(share) && share > 0 && share < 1 ? share : null;
}
