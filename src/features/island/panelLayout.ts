/**
 * Pure layout model of the resizable island panel. Sizes are logical px. The window sizes (380..1600 x 600..1200) mirror
 * the island row of the Rust panel-geometry bounds table (src-tauri/src/panel_geometry/bounds.rs); moving and resizing
 * live in the shared movable-panel controller (src/ui/movablePanel). The tier widths are CONTENT-box widths (window minus
 * the 2px border) and must match the `@container island` thresholds in the island CSS (source-guarded).
 */
export const PANEL_MIN_WIDTH = 380;
export const PANEL_MAX_WIDTH = 1600;
export const PANEL_MIN_HEIGHT = 600;
export const PANEL_MAX_HEIGHT = 1200;
export const PANEL_DEFAULT_WIDTH = 380;
export const PANEL_DEFAULT_HEIGHT = 600;
/** Content width where the medium tier (6 tiles in a row) starts. */
export const TIER_MEDIUM_MIN = 518;
/** Content width where the wide two-column tier starts. */
export const TIER_WIDE_MIN = 678;
/** Content width where the extra-wide three-column tier starts. */
export const TIER_XWIDE_MIN = 1038;

/** Content height of the default window; extra height beyond it grows the graph, day list and hour strip. */
const BASE_CONTENT_HEIGHT = PANEL_DEFAULT_HEIGHT - 2;
/** Side padding of the tab panel from the wide tier on (2 x 20 px). */
const WIDE_PADDING = 40;
/** One column divider: 14 px gap + 1 px rule + 14 px padding. */
const DIVIDER = 29;
/** Smallest radar card worth showing in a column; below it the radar moves into the Graph metric tabs. */
export const RADAR_MIN_HEIGHT = 170;

export interface PanelSize {
  width: number;
  height: number;
}

export type PanelTier = 'compact' | 'medium' | 'wide' | 'xwide';

export interface PanelLayout {
  tier: PanelTier;
  tiles: 4 | 6;
  tileColumns: 1 | 2 | 3 | 4 | 6;
  dayRows: number;
  graphWidth: number;
  graphHeight: number;
  /** Width of the hero / day column (wide and xwide), else null. */
  heroWidth: number | null;
  hourStripRows: 0 | 1 | 2 | 3 | 4;
  axisEvery: 6 | 4 | 3;
  tickEvery: 3 | 2 | 1;
}

export function panelTier(contentWidth: number): PanelTier {
  if (!(contentWidth >= TIER_MEDIUM_MIN)) return 'compact';
  if (contentWidth < TIER_WIDE_MIN) return 'medium';
  return contentWidth < TIER_XWIDE_MIN ? 'wide' : 'xwide';
}

const clampWidth = (value: number) => (Number.isFinite(value) ? Math.max(PANEL_MIN_WIDTH - 2, Math.round(value)) : PANEL_MIN_WIDTH - 2);
const extraHeight = (value: number) => Math.max(0, (Number.isFinite(value) ? Math.round(value) : BASE_CONTENT_HEIGHT) - BASE_CONTENT_HEIGHT);

/** Width of the xwide tiles column (the third column). */
export function xwideTilesWidth(contentWidth: number): number {
  return Math.round((clampWidth(contentWidth) - WIDE_PADDING) * 0.2);
}

/** Every size-dependent number of the Media / Weather layout for a content box. */
export function panelLayout(contentWidth: number, contentHeight: number): PanelLayout {
  const width = clampWidth(contentWidth);
  const ex = extraHeight(contentHeight);
  const tier = panelTier(width);
  const columns = tier === 'wide' || tier === 'xwide';
  // Two or three columns leave the day list a whole column, so it reaches seven days twice as soon.
  const dayRows = Math.min(7, 5 + Math.floor((columns ? ex : ex * 0.5) / 24));
  let graphWidth: number;
  let graphHeight: number;
  let heroWidth: number | null = null;
  if (tier === 'wide') {
    heroWidth = Math.round((width - WIDE_PADDING) * 0.44);
    graphWidth = width - WIDE_PADDING - heroWidth - DIVIDER;
    graphHeight = 240 + Math.round(0.3 * ex);
  } else if (tier === 'xwide') {
    heroWidth = Math.round((width - WIDE_PADDING) * 0.27);
    graphWidth = width - WIDE_PADDING - heroWidth - xwideTilesWidth(width) - 2 * DIVIDER;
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
    tileColumns: tier === 'compact' ? 4 : tier === 'medium' ? 6 : tier === 'wide' ? 3 : 1,
    dayRows,
    graphWidth,
    graphHeight,
    heroWidth,
    hourStripRows: columns ? (Math.min(4, 1 + Math.floor(ex / 200)) as 1 | 2 | 3 | 4) : 0,
    axisEvery,
    tickEvery
  };
}

/** Fixed height of the graph column without the graph and the hour strip (panel chrome, metric carousel, readout, summary). */
const GRAPH_COLUMN_CHROME = 225;
/** One hour-strip row (time, glyph, temperature, chance) plus its row gap. */
const HOUR_ROW = 83;

/**
 * Where the radar goes: a card at the top of the graph column (wide and xwide) when the column has room for one after the
 * graph and the hour strip, else a "Radar" tab in the Graph metric tablist that swaps the graph for it.
 * `stripRows` is the number of hour-strip rows actually drawn (it can be fewer than the layout's when the forecast is short).
 */
export function radarPlacement(contentWidth: number, contentHeight: number, stripRows?: number): 'card' | 'tab' {
  const layout = panelLayout(contentWidth, contentHeight);
  if (layout.tier !== 'wide' && layout.tier !== 'xwide') return 'tab';
  const height = Number.isFinite(contentHeight) ? Math.max(BASE_CONTENT_HEIGHT, Math.round(contentHeight)) : BASE_CONTENT_HEIGHT;
  const rows = Math.min(layout.hourStripRows, stripRows ?? layout.hourStripRows);
  const room = height - GRAPH_COLUMN_CHROME - layout.graphHeight - rows * HOUR_ROW;
  return room >= RADAR_MIN_HEIGHT ? 'card' : 'tab';
}
