/**
 * Pure layout model of the resizable island panel. Sizes are logical px. The window sizes (380..760 x 600..900) mirror
 * the Rust `PANEL_*_LOGICAL` constants in src-tauri/src/island_panel/placement.rs; the tier widths are CONTENT-box widths
 * (window minus the 2px border) and must match the `@container island` thresholds in the island CSS (source-guarded).
 */
export const PANEL_MIN_WIDTH = 380;
export const PANEL_MAX_WIDTH = 760;
export const PANEL_MIN_HEIGHT = 600;
export const PANEL_MAX_HEIGHT = 900;
export const PANEL_DEFAULT_WIDTH = 380;
export const PANEL_DEFAULT_HEIGHT = 600;
/** Content width where the medium tier (6 tiles in a row) starts. */
export const TIER_MEDIUM_MIN = 518;
/** Content width where the wide two-column tier starts. */
export const TIER_WIDE_MIN = 678;
export const KEY_STEP = 20;
export const KEY_STEP_LARGE = 100;

/** Content height of the default window; extra height beyond it grows the graph, day list and hour strip. */
const BASE_CONTENT_HEIGHT = PANEL_DEFAULT_HEIGHT - 2;

export interface PanelSize {
  width: number;
  height: number;
}

export type PanelTier = 'compact' | 'medium' | 'wide';

export interface PanelLayout {
  tier: PanelTier;
  tiles: 4 | 6;
  tileColumns: 4 | 6 | 3;
  dayRows: number;
  graphWidth: number;
  graphHeight: number;
  heroWidth: number | null;
  hourStripRows: 0 | 1 | 2;
  axisEvery: 6 | 4 | 3;
  tickEvery: 3 | 2 | 1;
}

const clampAxis = (value: number, min: number, max: number, fallback: number) =>
  Number.isFinite(value) ? Math.min(max, Math.max(min, Math.round(value))) : fallback;

/** Rounds, clamps into range per axis; a non-finite axis falls back to the default. */
export function clampPanelSize(width: number, height: number): PanelSize {
  return {
    width: clampAxis(width, PANEL_MIN_WIDTH, PANEL_MAX_WIDTH, PANEL_DEFAULT_WIDTH),
    height: clampAxis(height, PANEL_MIN_HEIGHT, PANEL_MAX_HEIGHT, PANEL_DEFAULT_HEIGHT)
  };
}

/** The size during a grip drag: the panel stays centred under the pill, so width moves by twice the pointer delta. */
export function dragSize(start: PanelSize, dx: number, dy: number): PanelSize {
  const safeDx = Number.isFinite(dx) ? dx : 0;
  const safeDy = Number.isFinite(dy) ? dy : 0;
  return clampPanelSize(start.width + 2 * safeDx, start.height + safeDy);
}

/** The size after a grip key, or null when the key is not a resize key (it must keep propagating). */
export function gripKeySize(size: PanelSize, key: string, shiftKey: boolean): PanelSize | null {
  const step = shiftKey ? KEY_STEP_LARGE : KEY_STEP;
  switch (key) {
    case 'ArrowRight': return clampPanelSize(size.width + step, size.height);
    case 'ArrowLeft': return clampPanelSize(size.width - step, size.height);
    case 'ArrowDown': return clampPanelSize(size.width, size.height + step);
    case 'ArrowUp': return clampPanelSize(size.width, size.height - step);
    case 'Home': return { width: PANEL_DEFAULT_WIDTH, height: PANEL_DEFAULT_HEIGHT };
    case 'End': return { width: PANEL_MAX_WIDTH, height: PANEL_MAX_HEIGHT };
    default: return null;
  }
}

export function panelTier(contentWidth: number): PanelTier {
  if (!(contentWidth >= TIER_MEDIUM_MIN)) return 'compact';
  return contentWidth < TIER_WIDE_MIN ? 'medium' : 'wide';
}

/** Every size-dependent number of the Media / Weather layout for a content box. */
export function panelLayout(contentWidth: number, contentHeight: number): PanelLayout {
  const width = Number.isFinite(contentWidth) ? Math.max(PANEL_MIN_WIDTH - 2, Math.round(contentWidth)) : PANEL_MIN_WIDTH - 2;
  const height = Number.isFinite(contentHeight) ? Math.round(contentHeight) : BASE_CONTENT_HEIGHT;
  const ex = Math.max(0, height - BASE_CONTENT_HEIGHT);
  const tier = panelTier(width);
  const dayRows = Math.min(7, 5 + Math.floor((ex * 0.5) / 24));
  let graphWidth: number;
  let graphHeight: number;
  let heroWidth: number | null = null;
  if (tier === 'wide') {
    heroWidth = Math.round((width - 40) * 0.44);
    graphWidth = width - 40 - heroWidth - 29;
    graphHeight = 240 + Math.round(0.3 * ex);
  } else {
    graphWidth = width - 32;
    graphHeight = 104 + Math.round(0.4 * ex);
  }
  const axisEvery = graphWidth < 400 ? 6 : graphWidth < 560 ? 4 : 3;
  const tickEvery = graphWidth < 400 ? 3 : graphWidth < 560 ? 2 : 1;
  return {
    tier,
    tiles: tier === 'compact' ? 4 : 6,
    tileColumns: tier === 'compact' ? 4 : tier === 'medium' ? 6 : 3,
    dayRows,
    graphWidth,
    graphHeight,
    heroWidth,
    hourStripRows: tier === 'wide' ? (ex >= 200 ? 2 : 1) : 0,
    axisEvery,
    tickEvery
  };
}
