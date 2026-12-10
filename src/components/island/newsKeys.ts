// Keyboard helpers of the island News tab (DOM only, no IPC): Up/Down between row buttons and roving focus in a radiogroup
// or tablist, plus the letter shortcuts. Pure of state: callers own what activation means.
import { isEditableTarget } from '../../features/island/carousel';

/**
 * Up/Down on a row's hit button (`[data-hit]`) moves focus to the previous or next row button inside `container` and scrolls
 * it into view (plan 3.10). Returns true when it handled the key.
 */
export function moveRowFocus(event: KeyboardEvent, container: HTMLElement | null | undefined): boolean {
  if (!container || (event.key !== 'ArrowDown' && event.key !== 'ArrowUp')) return false;
  if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return false;
  const target = event.target as HTMLElement | null;
  if (!target?.matches?.('[data-hit]')) return false;
  const hits = [...container.querySelectorAll<HTMLElement>('[data-hit]')].filter((hit) => !hit.closest('[inert]'));
  const at = hits.indexOf(target);
  if (at < 0) return false;
  const next = hits[event.key === 'ArrowDown' ? Math.min(at + 1, hits.length - 1) : Math.max(at - 1, 0)];
  event.preventDefault();
  if (next && next !== target) {
    next.focus({ preventScroll: true });
    next.scrollIntoView?.({ block: 'nearest' });
  }
  return true;
}

export type NewsShortcut = 'next' | 'prev' | 'menu' | 'refresh' | 'pill-prev' | 'pill-next';

const SHORTCUTS: Readonly<Record<string, NewsShortcut>> = {
  j: 'next',
  k: 'prev',
  m: 'menu',
  r: 'refresh',
  '[': 'pill-prev',
  ']': 'pill-next'
};

/**
 * The News letter shortcut a keydown stands for (plan P3-D1), or null. Ignored with ctrl/alt/meta, when the event is
 * already handled, composing, or aimed at an editable field. Open menus and the reader are the caller's concern.
 */
export function newsShortcut(event: KeyboardEvent): NewsShortcut | null {
  if (event.defaultPrevented || event.isComposing || event.ctrlKey || event.altKey || event.metaKey) return null;
  const action = SHORTCUTS[event.key];
  if (!action || isEditableTarget(event.target)) return null;
  return action;
}

/** The visible row buttons of the News feed or Full coverage (never ones under a hidden or inert ancestor). */
export function visibleHits(root: HTMLElement | null | undefined): HTMLElement[] {
  if (!root) return [];
  return [...root.querySelectorAll<HTMLElement>('.news-main [data-hit]')].filter((hit) => !hit.closest('[hidden], [inert]'));
}

/** The row hit button that holds `from` (the button itself, or a control inside its row), or null. */
export function hitOf(from: Element | null): HTMLElement | null {
  if (!from) return null;
  if (from.matches('[data-hit]')) return from as HTMLElement;
  return from.closest('[data-story-id]')?.querySelector<HTMLElement>('[data-hit]') ?? null;
}

/** The hit button one step from the focused row (the first row when focus is outside any row); clamped at both ends. */
export function stepHit(root: HTMLElement | null | undefined, from: Element | null, dir: 1 | -1): HTMLElement | null {
  const hits = visibleHits(root);
  if (hits.length === 0) return null;
  const current = hitOf(from);
  const at = current ? hits.indexOf(current) : -1;
  if (at < 0) return hits[0];
  return hits[Math.min(hits.length - 1, Math.max(0, at + dir))];
}

/**
 * Left/Right (and Up/Down when `vertical`), Home and End over `items`: the index to move to, or null when the key is not a
 * roving key. Wraps at both ends.
 */
export function rovingIndex(key: string, at: number, count: number, vertical = false): number | null {
  if (count <= 0) return null;
  const forward = key === 'ArrowRight' || (vertical && key === 'ArrowDown');
  const back = key === 'ArrowLeft' || (vertical && key === 'ArrowUp');
  if (forward) return (Math.max(at, -1) + 1) % count;
  if (back) return (at - 1 + count) % count;
  if (key === 'Home') return 0;
  if (key === 'End') return count - 1;
  return null;
}
