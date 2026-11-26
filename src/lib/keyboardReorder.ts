// Keyboard reorder for bar items (top-bar controls and pins, bottom-bar task groups): gesture, move and announcement.

export type KeyboardReorderStep = -1 | 1;

type ReorderKeyEvent = Pick<KeyboardEvent, 'key' | 'altKey' | 'shiftKey' | 'ctrlKey' | 'metaKey'>;

/**
 * The keyboard reorder gesture shared by the top and bottom bars: exactly Alt+Shift with ArrowLeft or
 * ArrowRight. Any other modifier set, or a vertical arrow, is not a reorder.
 */
export function keyboardReorderStep(event: ReorderKeyEvent): KeyboardReorderStep | null {
  if (!event.altKey || !event.shiftKey || event.ctrlKey || event.metaKey) return null;
  if (event.key === 'ArrowLeft') return -1;
  if (event.key === 'ArrowRight') return 1;
  return null;
}

/**
 * Moves `item` one slot by `step`. Returns null when the item is unknown or already at that end:
 * a clamped move never wraps, so callers neither save nor announce it.
 */
export function moveOrderedItem<T>(
  order: readonly T[],
  item: T,
  step: KeyboardReorderStep
): { order: T[]; index: number } | null {
  const sourceIndex = order.indexOf(item);
  const index = sourceIndex + step;
  if (sourceIndex < 0 || index < 0 || index >= order.length) return null;
  const next = [...order];
  next.splice(sourceIndex, 1);
  next.splice(index, 0, item);
  return { order: next, index };
}

/** Polite live-region text for a completed keyboard move (`index` is zero-based). */
export function reorderAnnouncement(name: string, index: number, total: number): string {
  return `${name} moved to position ${index + 1} of ${total}`;
}
