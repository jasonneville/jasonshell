export interface VirtualWindow { start: number; end: number; total: number; }

/** Half-open [start, end) rows to render for a fixed-height list. */
export function virtualWindow(count: number, rowHeight: number, scrollTop: number, viewportHeight: number, overscan = 4): VirtualWindow {
  if (count <= 0 || rowHeight <= 0) return { start: 0, end: 0, total: 0 };
  const total = count * rowHeight;
  // Filtering can shorten the list while scrollTop still holds the old offset.
  const top = Math.min(Math.max(0, scrollTop), Math.max(0, total - viewportHeight));
  const start = Math.max(0, Math.floor(top / rowHeight) - overscan);
  const end = Math.min(count, Math.ceil((top + Math.max(rowHeight, viewportHeight)) / rowHeight) + overscan);
  return { start, end, total };
}

/** Smallest scroll change that fully reveals a row. */
export function scrollTopForRow(index: number, rowHeight: number, scrollTop: number, viewportHeight: number): number {
  const top = index * rowHeight;
  if (top < scrollTop) return top;
  if (top + rowHeight > scrollTop + viewportHeight) return Math.max(0, top + rowHeight - viewportHeight);
  return scrollTop;
}
