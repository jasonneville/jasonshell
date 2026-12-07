import { describe, expect, it } from 'vitest';
import {
  stackSpreadAutoFits,
  stackSpreadIndex,
  stackSpreadLayout,
  stackSpreadMarqueeIndexes,
  stackSpreadMatchParts,
  stackSpreadMove,
  stackSpreadPosition,
  stackSpreadRowsPerColumn,
  stackSpreadVisibleColumns
} from '../../src/lib/stackSpreadLayout';

// Pure Spread layout seam (new file src/lib/stackSpreadLayout.ts). Column-major flow: index i sits at
// row = i % rowsPerColumn, column = floor(i / rowsPerColumn). All indexes/rows/columns are 0-based.
// 10 items, 4 rows per column:
//   col0: 0 1 2 3   col1: 4 5 6 7   col2: 8 9
const layout = stackSpreadLayout(10, 4);

describe('stackSpreadLayout / rowsPerColumn', () => {
  it('derives column count and clamps rows per column to an integer >= 1', () => {
    expect(layout).toEqual({ count: 10, rowsPerColumn: 4, columnCount: 3 });
    expect(stackSpreadLayout(8, 4)).toEqual({ count: 8, rowsPerColumn: 4, columnCount: 2 });
    expect(stackSpreadLayout(0, 4)).toEqual({ count: 0, rowsPerColumn: 4, columnCount: 0 });
    expect(stackSpreadLayout(5, 0).rowsPerColumn).toBe(1);
    expect(stackSpreadLayout(5, -3).rowsPerColumn).toBe(1);
    expect(stackSpreadLayout(5, 2.9).rowsPerColumn).toBe(2);
    expect(stackSpreadLayout(5, Number.NaN).rowsPerColumn).toBe(1);
  });

  it('rows per column = floor(bodyHeight / cellHeight), minimum 1', () => {
    expect(stackSpreadRowsPerColumn(120, 30)).toBe(4);
    expect(stackSpreadRowsPerColumn(149, 30)).toBe(4);
    expect(stackSpreadRowsPerColumn(150, 30)).toBe(5);
    expect(stackSpreadRowsPerColumn(10, 30)).toBe(1);
    expect(stackSpreadRowsPerColumn(0, 30)).toBe(1);
    expect(stackSpreadRowsPerColumn(Number.NaN, 30)).toBe(1);
  });

  it('maps index <-> (row, column) column-major and rejects holes', () => {
    expect(stackSpreadPosition(0, layout)).toEqual({ row: 0, column: 0 });
    expect(stackSpreadPosition(5, layout)).toEqual({ row: 1, column: 1 });
    expect(stackSpreadPosition(9, layout)).toEqual({ row: 1, column: 2 });
    expect(stackSpreadIndex(1, 1, layout)).toBe(5);
    expect(stackSpreadIndex(1, 2, layout)).toBe(9);
    expect(stackSpreadIndex(2, 2, layout)).toBe(-1); // hole below the last item
    expect(stackSpreadIndex(4, 0, layout)).toBe(-1);
    expect(stackSpreadIndex(0, 3, layout)).toBe(-1);
    expect(stackSpreadIndex(-1, 0, layout)).toBe(-1);
  });
});

describe('stackSpreadMove (keyboard, column-major, clamped)', () => {
  it('ArrowDown/ArrowUp walk flow order and cross columns', () => {
    expect(stackSpreadMove(1, 'ArrowDown', layout)).toBe(2);
    expect(stackSpreadMove(3, 'ArrowDown', layout)).toBe(4);
    expect(stackSpreadMove(4, 'ArrowUp', layout)).toBe(3);
    expect(stackSpreadMove(0, 'ArrowUp', layout)).toBe(0);
    expect(stackSpreadMove(9, 'ArrowDown', layout)).toBe(9);
  });

  it('ArrowRight/ArrowLeft keep the row index and jump a column; clamp at ends and to the last item', () => {
    expect(stackSpreadMove(1, 'ArrowRight', layout)).toBe(5);
    expect(stackSpreadMove(5, 'ArrowRight', layout)).toBe(9);
    expect(stackSpreadMove(9, 'ArrowLeft', layout)).toBe(5);
    expect(stackSpreadMove(5, 'ArrowLeft', layout)).toBe(1);
    expect(stackSpreadMove(2, 'ArrowLeft', layout)).toBe(2); // first column: stay
    // row 2 of col1 exists (6) but col2 has no row 2: clamp to the last item
    expect(stackSpreadMove(6, 'ArrowRight', layout)).toBe(9);
    expect(stackSpreadMove(9, 'ArrowRight', layout)).toBe(9); // last column: stay
  });

  it('Home/End go to first/last; PageDown/PageUp move one column-height and clamp', () => {
    expect(stackSpreadMove(6, 'Home', layout)).toBe(0);
    expect(stackSpreadMove(2, 'End', layout)).toBe(9);
    expect(stackSpreadMove(1, 'PageDown', layout)).toBe(5);
    expect(stackSpreadMove(7, 'PageDown', layout)).toBe(9);
    expect(stackSpreadMove(6, 'PageUp', layout)).toBe(2);
    expect(stackSpreadMove(2, 'PageUp', layout)).toBe(0);
  });

  it('with no lead (-1) forward keys land on the first item and backward keys on the last', () => {
    for (const key of ['ArrowDown', 'ArrowRight', 'Home', 'PageDown'] as const) expect(stackSpreadMove(-1, key, layout)).toBe(0);
    for (const key of ['ArrowUp', 'ArrowLeft', 'End', 'PageUp'] as const) expect(stackSpreadMove(-1, key, layout)).toBe(9);
  });

  it('empty layout always yields -1 and single-row layouts treat Right/Left as +/-1', () => {
    expect(stackSpreadMove(-1, 'ArrowDown', stackSpreadLayout(0, 4))).toBe(-1);
    expect(stackSpreadMove(0, 'End', stackSpreadLayout(0, 4))).toBe(-1);
    const single = stackSpreadLayout(5, 1);
    expect(stackSpreadMove(1, 'ArrowRight', single)).toBe(2);
    expect(stackSpreadMove(1, 'ArrowLeft', single)).toBe(0);
    expect(stackSpreadMove(1, 'ArrowDown', single)).toBe(2);
  });
});

describe('stackSpreadVisibleColumns (column virtualization)', () => {
  const widths = Array.from({ length: 1000 }, () => 100);
  it('returns only columns intersecting the viewport plus overscan, with spacer widths for the rest', () => {
    const window = stackSpreadVisibleColumns(widths, 5000, 300, 2);
    expect(window.start).toBe(48); // columns 50..52 visible, 2 overscan before
    expect(window.end).toBe(55); // exclusive; 2 overscan after 52
    expect(window.beforeWidth).toBe(4800);
    expect(window.afterWidth).toBe((1000 - 55) * 100);
    expect(window.end - window.start).toBeLessThan(20);
  });
  it('clamps at both ends and handles empty / zero-width input', () => {
    expect(stackSpreadVisibleColumns(widths, 0, 250, 0)).toMatchObject({ start: 0, end: 3, beforeWidth: 0 });
    const tail = stackSpreadVisibleColumns(widths, 1e9, 250, 1);
    expect(tail.end).toBe(1000);
    expect(tail.afterWidth).toBe(0);
    expect(stackSpreadVisibleColumns([], 0, 300, 2)).toEqual({ start: 0, end: 0, beforeWidth: 0, afterWidth: 0 });
  });
});

describe('stackSpreadAutoFits', () => {
  it('fits only when the summed column widths do not exceed the viewport width', () => {
    expect(stackSpreadAutoFits([100, 100, 100], 300)).toBe(true);
    expect(stackSpreadAutoFits([100, 100, 100], 299)).toBe(false);
    expect(stackSpreadAutoFits([], 0)).toBe(true);
    expect(stackSpreadAutoFits([100], 0)).toBe(false); // unmeasured viewport never fits (Auto -> Details)
  });
});

describe('stackSpreadMarqueeIndexes (2D hit test in content coordinates)', () => {
  const widths = [100, 100, 100];
  const cell = 30;
  it('selects the cells whose boxes intersect the rectangle, across columns', () => {
    // rect spans x 90..210, y 20..70 -> cols 0,1,2; rows 0..2 (y 20..70 touches rows 0 [0,30), 1, 2 [60,90))
    const hit = stackSpreadMarqueeIndexes({ left: 90, top: 20, right: 210, bottom: 70 }, layout, widths, cell);
    expect(hit).toEqual([0, 1, 2, 4, 5, 6, 8, 9]);
  });
  it('is not row math: a thin rectangle inside one column selects only that column', () => {
    expect(stackSpreadMarqueeIndexes({ left: 110, top: 0, right: 150, bottom: 119 }, layout, widths, cell)).toEqual([4, 5, 6, 7]);
  });
  it('returns nothing for a rectangle in empty space and ignores holes below a short last column', () => {
    expect(stackSpreadMarqueeIndexes({ left: 500, top: 0, right: 600, bottom: 50 }, layout, widths, cell)).toEqual([]);
    expect(stackSpreadMarqueeIndexes({ left: 210, top: 60, right: 290, bottom: 119 }, layout, widths, cell)).toEqual([]);
  });
});

describe('stackSpreadMatchParts (live filter highlight)', () => {
  it('splits the first case-insensitive occurrence of the trimmed query', () => {
    expect(stackSpreadMatchParts('Report-0012.txt', 'port')).toEqual([
      { text: 'Re', match: false }, { text: 'port', match: true }, { text: '-0012.txt', match: false }
    ]);
    expect(stackSpreadMatchParts('notes.md', ' NOTES ')).toEqual([{ text: 'notes', match: true }, { text: '.md', match: false }]);
  });
  it('returns a single unmatched part for empty, whitespace or non-matching queries (path-only matches)', () => {
    expect(stackSpreadMatchParts('a.txt', '')).toEqual([{ text: 'a.txt', match: false }]);
    expect(stackSpreadMatchParts('a.txt', '   ')).toEqual([{ text: 'a.txt', match: false }]);
    expect(stackSpreadMatchParts('a.txt', 'zzz')).toEqual([{ text: 'a.txt', match: false }]);
  });
});
