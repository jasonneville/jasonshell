/**
 * Pure helpers of the island panel carousel (Media, Weather, News). No DOM state, no timers, no IPC: the surface owns
 * the clock and the elements, this module owns the rules so they can be tested alone.
 */

/** The carousel order. Tabs never wrap: the first and last tab are the ends. */
export const ISLAND_TABS = ['media', 'weather', 'news'] as const;
export type IslandTab = (typeof ISLAND_TABS)[number];

/** The tab `delta` steps from `current`, clamped to the ends (never wraps). An unknown `current` counts as the first tab. */
export function stepTab(tabs: readonly IslandTab[], current: string, delta: number): IslandTab {
  const last = tabs.length - 1;
  const from = Math.max(0, tabs.indexOf(current as IslandTab));
  const step = Number.isFinite(delta) ? Math.trunc(delta) : 0;
  return tabs[Math.min(last, Math.max(0, from + step))];
}

/** The tab a `1`..`9` key jumps to, or `null` when the key is not a digit or that tab does not exist. */
export function tabForDigit(tabs: readonly IslandTab[], key: string): IslandTab | null {
  if (typeof key !== 'string' || !/^[1-9]$/.test(key)) return null;
  return tabs[Number(key) - 1] ?? null;
}

const EDITABLE_SELECTOR = 'input,textarea,select,[contenteditable]:not([contenteditable="false"])';

/** True for a field the user types into (and anything inside a contenteditable host): carousel keys must not steal its keys. */
export function isEditableTarget(target: EventTarget | null): boolean {
  if (typeof Element === 'undefined' || !(target instanceof Element)) return false;
  if ((target as HTMLElement).isContentEditable === true) return true;
  return target.closest(EDITABLE_SELECTOR) !== null;
}

/** The tab the panel opens on: the remembered one, except Media when a session started playing since it was closed. */
export function openingTab(lastTab: IslandTab, mediaStartedSinceClose: boolean): IslandTab {
  if (mediaStartedSinceClose) return 'media';
  return (ISLAND_TABS as readonly string[]).includes(lastTab) ? lastTab : 'media';
}

/**
 * The tab an `island-panel:open` event asks for: `{ tab: 'media' | 'weather' | 'news' }` (the pill's current page). Anything
 * else (no payload, `{ tab: null }`, an unknown tab, a bare string) is `null`, so the panel keeps its own rule.
 */
export function requestedTab(event: unknown): IslandTab | null {
  const payload = event !== null && typeof event === 'object' ? (event as { payload?: unknown }).payload : undefined;
  if (payload === null || typeof payload !== 'object') return null;
  const tab = (payload as { tab?: unknown }).tab;
  return typeof tab === 'string' && (ISLAND_TABS as readonly string[]).includes(tab) ? (tab as IslandTab) : null;
}

/** Which way the pane travels: going forward it slides left, going back right, no change is `null`. */
export function slideDirection(tabs: readonly IslandTab[], from: string, to: string): 'left' | 'right' | null {
  const a = tabs.indexOf(from as IslandTab);
  const b = tabs.indexOf(to as IslandTab);
  if (a < 0 || b < 0 || a === b) return null;
  return b > a ? 'left' : 'right';
}

/**
 * Turns wheel events into steps: `1` next, `-1` previous, `0` ignored. The throttle runs from the last ACCEPTED step,
 * so one trackpad flick (many events) is one step. A zero or non-finite delta never starts the throttle.
 */
export function createWheelStepper(throttleMs = 250): (deltaY: number, nowMs: number) => -1 | 0 | 1 {
  let lastStepAt = Number.NEGATIVE_INFINITY;
  return (deltaY, nowMs) => {
    if (!Number.isFinite(deltaY) || deltaY === 0 || !Number.isFinite(nowMs)) return 0;
    if (nowMs - lastStepAt < throttleMs) return 0;
    lastStepAt = nowMs;
    return deltaY > 0 ? 1 : -1;
  };
}
