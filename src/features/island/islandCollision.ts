// The island pill is absolutely centered over the top bar's flex-end row, so on a narrow or crowded bar the pin rail or
// the controls can reach the middle. Two rules keep it from covering them:
//  * the pin rail (which already scrolls) is capped to end before the pill, through `--top-bar-island-rail-limit` on the
//    rail itself (the bar's own style attribute belongs to TopBar.svelte), so many pins scroll instead of running under it;
//  * the controls and chips cannot shrink, so when one of them reaches the pill, or the capped rail would be too narrow
//    to use, the pill gives way as a whole (like the bar's other chips on a narrow bar) and the rail gets its room back.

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

/**
 * Calls `report(collides)` now and whenever the bar's layout changes, and keeps the pin rail capped while the pill
 * shows. `gap` keeps a little air around the pill. Returns the stop function (which also releases the cap).
 * Without ResizeObserver (tests, old engines) the pill never hides.
 */
export function followCenterCollision(pill: HTMLElement, report: (collides: boolean) => void, gap = 4): () => void {
  const bar = pill.parentElement;
  if (!bar || typeof ResizeObserver === 'undefined') return () => undefined;
  let frame = 0;
  let last: boolean | null = null;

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
    const railBox = rail()?.getBoundingClientRect();
    const railLimit = railBox ? own.left - gap - railBox.left : null;
    const blocked = obstacles(bar, pill).some((item) => {
      const box = item.getBoundingClientRect();
      return sized(box) && boxesOverlap(own, box, gap);
    });
    const collides = blocked || (railLimit !== null && railLimit < MIN_RAIL_PX);
    setRailLimit(collides ? null : railLimit);
    if (collides !== last) {
      last = collides;
      report(collides);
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
  observeAll();

  return () => {
    if (frame !== 0) cancelAnimationFrame(frame);
    resize.disconnect();
    mutations.disconnect();
    setRailLimit(null);
  };
}
