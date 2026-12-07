/**
 * Pure layout math for the Stack Browser "Spread" view: a column-major flow of folder items.
 * Index i sits at row = i % rowsPerColumn, column = floor(i / rowsPerColumn). Everything here is
 * 0-based and free of DOM access so the view, keyboard, marquee and Auto resolution share one model.
 */

export type StackSpreadLayout = { count: number; rowsPerColumn: number; columnCount: number };
export type StackSpreadPosition = { row: number; column: number };
export type StackSpreadMoveKey = 'ArrowDown' | 'ArrowUp' | 'ArrowRight' | 'ArrowLeft' | 'Home' | 'End' | 'PageDown' | 'PageUp';
export type StackSpreadColumnWindow = { start: number; end: number; beforeWidth: number; afterWidth: number };
export type StackSpreadRect = { left: number; top: number; right: number; bottom: number };
export type StackSpreadMatchPart = { text: string; match: boolean };
export type StackSpreadNamePart = StackSpreadMatchPart & { ext: boolean };
export type StackSpreadNameSegments = { head: StackSpreadNamePart[]; tail: StackSpreadNamePart[] };

export const STACK_SPREAD_MOVE_KEYS: readonly StackSpreadMoveKey[] = ['ArrowDown', 'ArrowUp', 'ArrowRight', 'ArrowLeft', 'Home', 'End', 'PageDown', 'PageUp'];

function wholeAtLeastOne(value: number): number {
  return Number.isFinite(value) ? Math.max(1, Math.floor(value)) : 1;
}

export function stackSpreadLayout(count: number, rowsPerColumn: number): StackSpreadLayout {
  const safeCount = Math.max(0, Math.floor(Number.isFinite(count) ? count : 0));
  const rows = wholeAtLeastOne(rowsPerColumn);
  return { count: safeCount, rowsPerColumn: rows, columnCount: Math.ceil(safeCount / rows) };
}

export function stackSpreadRowsPerColumn(bodyHeight: number, cellHeight: number): number {
  if (!Number.isFinite(bodyHeight) || !Number.isFinite(cellHeight) || cellHeight <= 0) return 1;
  return wholeAtLeastOne(bodyHeight / cellHeight);
}

export function stackSpreadPosition(index: number, layout: StackSpreadLayout): StackSpreadPosition {
  return { row: index % layout.rowsPerColumn, column: Math.floor(index / layout.rowsPerColumn) };
}

/** Flow index of a (row, column) slot, or -1 for a hole or an out-of-range slot. */
export function stackSpreadIndex(row: number, column: number, layout: StackSpreadLayout): number {
  if (row < 0 || column < 0 || row >= layout.rowsPerColumn || column >= layout.columnCount) return -1;
  const index = column * layout.rowsPerColumn + row;
  return index < layout.count ? index : -1;
}

/** Keyboard movement in flow order: Up/Down step one item, Left/Right/Page jump one column-height. */
export function stackSpreadMove(lead: number, key: StackSpreadMoveKey, layout: StackSpreadLayout): number {
  const last = layout.count - 1;
  if (last < 0) return -1;
  if (lead < 0 || lead > last) {
    return key === 'ArrowDown' || key === 'ArrowRight' || key === 'Home' || key === 'PageDown' ? 0 : last;
  }
  const rows = layout.rowsPerColumn;
  const column = Math.floor(lead / rows);
  switch (key) {
    case 'ArrowDown': return Math.min(last, lead + 1);
    case 'ArrowUp': return Math.max(0, lead - 1);
    case 'ArrowRight': return column >= layout.columnCount - 1 ? lead : Math.min(last, lead + rows);
    case 'ArrowLeft': return column === 0 ? lead : lead - rows;
    case 'Home': return 0;
    case 'End': return last;
    case 'PageDown': return Math.min(last, lead + rows);
    case 'PageUp': return Math.max(0, lead - rows);
  }
}

/** Columns intersecting [scrollLeft, scrollLeft + viewportWidth) plus overscan, with spacer widths for the rest. */
export function stackSpreadVisibleColumns(widths: readonly number[], scrollLeft: number, viewportWidth: number, overscan: number): StackSpreadColumnWindow {
  const count = widths.length;
  if (!count) return { start: 0, end: 0, beforeWidth: 0, afterWidth: 0 };
  const total = widths.reduce((sum, width) => sum + width, 0);
  const viewport = Math.max(1, Number.isFinite(viewportWidth) ? viewportWidth : 0);
  const left = Math.min(Math.max(0, Number.isFinite(scrollLeft) ? scrollLeft : 0), Math.max(0, total - viewport));
  const right = left + viewport;
  let first = -1;
  let last = -1;
  let x = 0;
  for (let index = 0; index < count; index++) {
    const columnRight = x + widths[index];
    if (columnRight > left && x < right) {
      if (first < 0) first = index;
      last = index;
    } else if (x >= right) {
      break;
    }
    x = columnRight;
  }
  if (first < 0) first = last = count - 1;
  const pad = Math.max(0, Math.floor(overscan));
  const start = Math.max(0, first - pad);
  const end = Math.min(count, last + 1 + pad);
  let beforeWidth = 0;
  for (let index = 0; index < start; index++) beforeWidth += widths[index];
  let afterWidth = 0;
  for (let index = end; index < count; index++) afterWidth += widths[index];
  return { start, end, beforeWidth, afterWidth };
}

/** Auto picks Spread only when every column fits the measured width; an unmeasured viewport never fits. */
export function stackSpreadAutoFits(widths: readonly number[], viewportWidth: number): boolean {
  return widths.reduce((sum, width) => sum + width, 0) <= Math.max(0, viewportWidth);
}

/** Flow indexes whose cell boxes intersect a rectangle given in scroll-content coordinates. */
export function stackSpreadMarqueeIndexes(rect: StackSpreadRect, layout: StackSpreadLayout, widths: readonly number[], cellHeight: number): number[] {
  const hit: number[] = [];
  if (!layout.count || cellHeight <= 0 || rect.right <= rect.left || rect.bottom <= rect.top) return hit;
  const firstRow = Math.max(0, Math.floor(rect.top / cellHeight));
  const lastRow = Math.min(layout.rowsPerColumn - 1, Math.ceil(rect.bottom / cellHeight) - 1);
  if (lastRow < firstRow) return hit;
  let x = 0;
  for (let column = 0; column < layout.columnCount && column < widths.length; column++) {
    const columnRight = x + widths[column];
    if (x >= rect.right) break;
    if (columnRight > rect.left) {
      for (let row = firstRow; row <= lastRow; row++) {
        const index = stackSpreadIndex(row, column, layout);
        if (index >= 0) hit.push(index);
      }
    }
    x = columnRight;
  }
  return hit;
}

function matchRange(name: string, query: string): [number, number] | null {
  const needle = query.trim().toLocaleLowerCase();
  if (!needle) return null;
  const start = name.toLocaleLowerCase().indexOf(needle);
  return start < 0 ? null : [start, Math.min(name.length, start + needle.length)];
}

/** Split a name around the first case-insensitive occurrence of the trimmed query. */
export function stackSpreadMatchParts(name: string, query: string): StackSpreadMatchPart[] {
  const range = matchRange(name, query);
  if (!range) return [{ text: name, match: false }];
  const [start, end] = range;
  return [
    { text: name.slice(0, start), match: false },
    { text: name.slice(start, end), match: true },
    { text: name.slice(end), match: false }
  ].filter((part) => part.text.length > 0);
}

const MIDDLE_ELLIPSIS_MIN_LENGTH = 16;
const MIDDLE_ELLIPSIS_STEM_TAIL = 4;
const MAX_EXTENSION_LENGTH = 10;

/**
 * Name pieces for a middle-ellipsis cell: the head truncates with an ellipsis while the tail (the end of
 * the stem plus the extension) always stays visible. Pieces carry the query match and the file extension.
 */
export function stackSpreadNameSegments(name: string, query: string, isFolder: boolean): StackSpreadNameSegments {
  const dot = name.lastIndexOf('.');
  const extStart = !isFolder && dot > 0 && name.length - dot <= MAX_EXTENSION_LENGTH ? dot : name.length;
  const range = matchRange(name, query);
  let split = name.length;
  if (name.length > MIDDLE_ELLIPSIS_MIN_LENGTH) {
    split = Math.max(1, extStart - MIDDLE_ELLIPSIS_STEM_TAIL);
    // A match never straddles the split: keep it whole on one side.
    if (range && range[0] < split && range[1] > split) split = range[1] - range[0] <= MIDDLE_ELLIPSIS_STEM_TAIL * 3 ? range[0] : range[1];
  }
  const cuts = [...new Set([0, split, extStart, ...(range ?? []), name.length])].filter((cut) => cut >= 0 && cut <= name.length).sort((a, b) => a - b);
  const head: StackSpreadNamePart[] = [];
  const tail: StackSpreadNamePart[] = [];
  for (let index = 0; index < cuts.length - 1; index++) {
    const from = cuts[index];
    const to = cuts[index + 1];
    if (to <= from) continue;
    const part = { text: name.slice(from, to), match: !!range && from >= range[0] && to <= range[1], ext: from >= extStart };
    (from < split ? head : tail).push(part);
  }
  return { head, tail };
}
