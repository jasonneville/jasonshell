// The island pill is absolutely centered over the top bar's flex-end row, so on a narrow or crowded bar the pin rail or
// the controls can reach the middle. Two rules keep it from covering them:
//  * the pin rail (which already scrolls) is capped to end before the pill, through `--top-bar-island-rail-limit` on the
//    rail itself (the bar's own style attribute belongs to TopBar.svelte), so many pins scroll instead of running under it;
//  * the controls and chips cannot shrink, so when one of them reaches the pill, or the capped rail would be too narrow
//    to use, the pill first steps down a width tier (full -> compact -> minimal) and only then gives way as a whole
//    (like the bar's other chips on a narrow bar), and the rail gets its room back.

export interface Box {
  left: number;
  right: number;
  top: number;
  bottom: number;
}

/** Strict overlap with a half-pixel tolerance, so touching edges and subpixel rounding do not count. */
export function boxesOverlap(a: Box, b: Box, gap = 0): boolean {
  return a.left - gap < b.right - 0.5 && a.right + gap > b.left + 0.5 && a.top < b.bottom - 0.5 && a.bottom > b.top + 0.5;
}

const sized = (box: DOMRect): boolean => box.width > 0 && box.height > 0;

const RAIL = 'rail-wrap';
export const RAIL_LIMIT_PROPERTY = '--top-bar-island-rail-limit';
/** Below this the capped pin rail is not worth keeping (two scroll arrows and part of one pin). */
const MIN_RAIL_PX = 96;

/** The bar's in-flow items other than the pin rail: the controls, chips and clock the pill must not cover. */
function obstacles(bar: HTMLElement, pill: HTMLElement): HTMLElement[] {
  return Array.from(bar.children).filter((element): element is HTMLElement => {
    if (!(element instanceof HTMLElement) || element === pill || element.contains(pill) || element.classList.contains(RAIL)) return false;
    const position = getComputedStyle(element).position;
    return position !== 'absolute' && position !== 'fixed';
  });
}

export const ISLAND_TIERS = ['full', 'compact', 'minimal'] as const;
export type IslandTier = (typeof ISLAND_TIERS)[number];

export interface IslandLayout {
  tier: IslandTier;
  /** Even the minimal tier would cover a control (or squeeze the rail): the pill gives way as a whole. */
  crowded: boolean;
}

/**
 * Picks the fullest tier whose width fits the free centre space. `widths` holds the last measured capsule width of
 * each tier (`undefined` = never seen); `fits(width)` says whether a centred box that wide would be clear. A tier
 * fuller than the current one with no measurement is assumed at `maxWidth`; a smaller unmeasured tier is taken on
 * trust (one step down), and the next measurement decides. Pure.
 */
export function chooseIslandLayout(
  current: IslandTier,
  widths: Partial<Record<IslandTier, number>>,
  fits: (width: number) => boolean,
  maxWidth: number
): IslandLayout {
  const currentIndex = ISLAND_TIERS.indexOf(current);
  for (let index = 0; index < ISLAND_TIERS.length; index += 1) {
    const tier = ISLAND_TIERS[index];
    const width = widths[tier];
    if (width === undefined) {
      if (index > currentIndex) return { tier, crowded: false };
      if (fits(maxWidth)) return { tier, crowded: false };
      continue;
    }
    if (fits(width)) return { tier, crowded: false };
  }
  return { tier: 'minimal', crowded: true };
}

const MAX_WIDTH_REM = 12;

/**
 * Calls `report(layout)` now and whenever the bar's layout changes, and keeps the pin rail capped while the pill
 * shows. The pill steps full -> compact -> minimal as the free centre space shrinks, and is `crowded` (hidden whole)
 * only when even minimal would cover a control or squeeze the rail. `gap` keeps a little air around the pill.
 * Returns the stop function (which also releases the cap). Without ResizeObserver (tests, old engines) the pill
 * stays full and never hides.
 *
 * `contentKey` names what the pill shows (page, glance text, alert); when it changes, the widths cached for the other
 * tiers are stale (a long title becoming "Nothing playing") and are dropped, so they are measured afresh.
 */
export function followCenterTiers(
  pill: HTMLElement,
  report: (layout: IslandLayout) => void,
  { gap = 4, contentKey = () => '' }: { gap?: number; contentKey?: () => string } = {}
): () => void {
  const bar = pill.parentElement;
  if (!bar || typeof ResizeObserver === 'undefined') return () => undefined;
  let frame = 0;
  let last: IslandLayout | null = null;
  let tier: IslandTier = 'full';
  let widths: Partial<Record<IslandTier, number>> = {};
  let measuredKey: string | null = null;

  const rail = () => bar.querySelector<HTMLElement>(`:scope > .${RAIL}`);
  let capped: HTMLElement | null = null;
  const setRailLimit = (limit: number | null) => {
    const target = limit === null ? capped : rail();
    if (limit === null) target?.style.removeProperty(RAIL_LIMIT_PROPERTY);
    else target?.style.setProperty(RAIL_LIMIT_PROPERTY, `${Math.floor(limit)}px`);
    capped = limit === null ? null : target;
  };

  const measure = () => {
    frame = 0;
    const own = pill.getBoundingClientRect();
    if (!sized(own)) {
      // Not laid out (the narrow-bar rule hides it): the pins get their full width back, and the next show reports afresh.
      setRailLimit(null);
      last = null;
      return;
    }
    const key = contentKey();
    if (key !== measuredKey) {
      measuredKey = key;
      widths = {};
    }
    widths[tier] = own.width;
    const center = (own.left + own.right) / 2;
    const railLeft = rail()?.getBoundingClientRect().left ?? null;
    const boxes = obstacles(bar, pill).map((item) => item.getBoundingClientRect()).filter(sized);
    const boxOf = (width: number): Box => ({ left: center - width / 2, right: center + width / 2, top: own.top, bottom: own.bottom });
    const railLimitFor = (width: number) => (railLeft === null ? null : boxOf(width).left - gap - railLeft);
    const fits = (width: number) => {
      const box = boxOf(width);
      if (boxes.some((item) => boxesOverlap(box, item, gap))) return false;
      const limit = railLimitFor(width);
      return limit === null || limit >= MIN_RAIL_PX;
    };
    const rem = parseFloat(getComputedStyle(document.documentElement).fontSize) || 16;
    const layout = chooseIslandLayout(tier, widths, fits, MAX_WIDTH_REM * rem);
    tier = layout.tier;
    setRailLimit(layout.crowded ? null : railLimitFor(widths[tier] ?? own.width));
    if (!last || last.tier !== layout.tier || last.crowded !== layout.crowded) {
      last = layout;
      report(layout);
    }
  };
  const schedule = () => {
    if (frame === 0) frame = requestAnimationFrame(measure);
  };

  const resize = new ResizeObserver(schedule);
  const observeAll = () => {
    resize.disconnect();
    resize.observe(bar);
    resize.observe(pill);
    for (const item of obstacles(bar, pill)) resize.observe(item);
    const wrap = rail();
    if (wrap) resize.observe(wrap);
    schedule();
  };
  // Controls, chips and pins come and go: re-collect what to watch.
  const mutations = new MutationObserver(observeAll);
  mutations.observe(bar, { childList: true, subtree: true });
  // Text changes inside the pill (same size or not) can change what the other tiers would measure.
  const content = new MutationObserver(schedule);
  content.observe(pill, { childList: true, characterData: true, subtree: true });
  observeAll();

  return () => {
    if (frame !== 0) cancelAnimationFrame(frame);
    resize.disconnect();
    mutations.disconnect();
    content.disconnect();
    setRailLimit(null);
  };
}
