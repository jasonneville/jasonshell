// Pure layout model of the resizable island panel (RED until src/features/island/panelLayout.ts exists). No DOM, no IPC.
//
// Contract (every name is exported from src/features/island/panelLayout.ts; sizes are LOGICAL px):
//   TIER_MEDIUM_MIN 518, TIER_WIDE_MIN 678 (CONTENT-box widths: window minus the 2px border).
//   panelLayout(contentWidth, contentHeight) -> { tier: 'compact'|'medium'|'wide', tiles: 4|6, tileColumns: 4|6|3, dayRows,
//                                                 graphWidth, graphHeight, heroWidth: number|null (wide only), hourStripRows: 0|1|2,
//                                                 axisEvery: 6|4|3, tickEvery: 3|2|1 }
//     ex = max(0, contentHeight - 598).  tier: width < 518 compact, < 678 medium, else wide.
//     dayRows = min(7, 5 + floor(ex * 0.5 / 24)).
//     compact / medium: graphWidth = contentWidth - 32, graphHeight = 104 + round(0.4 * ex), tiles 4 (compact) / 6 (medium), one row.
//     wide: L = round((contentWidth - 40) * 0.44) = heroWidth, graphWidth = contentWidth - 40 - L - 29, graphHeight = 240 + round(0.3 * ex),
//           tiles 6 as 3 columns (3x2), hourStripRows = ex >= 200 ? 2 : 1.  compact / medium have no hour strip (0).
//     axisEvery / tickEvery by graphWidth: < 400 -> 6 / 3, < 560 -> 4 / 2, else 3 / 1.
import assert from 'node:assert/strict';
import test from 'node:test';
import {
  PANEL_MAX_HEIGHT,
  PANEL_MAX_WIDTH,
  PANEL_MIN_HEIGHT,
  PANEL_MIN_WIDTH,
  TIER_MEDIUM_MIN,
  TIER_WIDE_MIN,
  TIER_XWIDE_MIN,
  panelLayout,
  panelTier
} from '../dist-tests/features/island/panelLayout.js';

// Sizing (clamps, drag, keyboard) moved to the shared movable-panel controller: tests/panelGeometry.test.mjs and
// tests/components/movable-panel-controller.test.ts. This file keeps the pure layout tiers.
test('constants: tiers at 518, 678 and 1038 content px; the window is fully resizable 380x600 .. 1600x1200', () => {
  assert.deepEqual([TIER_MEDIUM_MIN, TIER_WIDE_MIN, TIER_XWIDE_MIN], [518, 678, 1038]);
  assert.deepEqual([PANEL_MIN_WIDTH, PANEL_MIN_HEIGHT, PANEL_MAX_WIDTH, PANEL_MAX_HEIGHT], [380, 600, 1600, 1200]);
});

test('panelTier: xwide starts at 1038 content px (1037 is still wide); tiers are monotonic up to the 1598 max content width', () => {
  assert.equal(panelTier(1037), 'wide');
  assert.equal(panelTier(1038), 'xwide');
  assert.equal(panelTier(1598), 'xwide');
  assert.equal(panelTier(677), 'medium');
  assert.equal(panelTier(678), 'wide');
  const rank = { compact: 0, medium: 1, wide: 2, xwide: 3 };
  let last = 0;
  for (let w = 378; w <= 1598; w++) {
    const r = rank[panelTier(w)];
    assert.ok(r >= last, `tier never regresses at ${w}`);
    last = r;
  }
  assert.equal(panelLayout(1037, 700).tier, 'wide');
  assert.equal(panelLayout(1038, 700).tier, 'xwide');
});

test('panelLayout at the default window (378x598 content): compact, 4 tiles in a row, 5 days, short graph, no hour strip', () => {
  assert.deepEqual(panelLayout(378, 598), {
    tier: 'compact', tiles: 4, tileColumns: 4, dayRows: 5, graphWidth: 346, graphHeight: 104,
    heroWidth: null, hourStripRows: 0, axisEvery: 6, tickEvery: 3
  });
});

test('panelLayout at 558x698: medium, 6 tiles in one row, 7 days, taller graph, labels every 4 h', () => {
  assert.deepEqual(panelLayout(558, 698), {
    tier: 'medium', tiles: 6, tileColumns: 6, dayRows: 7, graphWidth: 526, graphHeight: 144,
    heroWidth: null, hourStripRows: 0, axisEvery: 4, tickEvery: 2
  });
});

test('panelLayout at 758x898: wide, 6 tiles as 3 columns, 7 days, a taller hour strip and graph than at the base height (exact px are the designer owns)', () => {
  const big = panelLayout(758, 898);
  const base = panelLayout(758, 598);
  assert.equal(big.tier, 'wide');
  assert.deepEqual([big.tiles, big.tileColumns, big.dayRows], [6, 3, 7]);
  assert.ok(big.heroWidth > 0 && big.graphWidth > 0);
  assert.ok(big.graphHeight > base.graphHeight, 'extra height grows the graph');
  assert.ok(big.hourStripRows > base.hourStripRows, 'extra height adds hour-strip rows');
});

test('panelLayout: the tier boundaries are 517/518 and 677/678 content px', () => {
  assert.equal(panelLayout(517, 598).tier, 'compact');
  assert.equal(panelLayout(518, 598).tier, 'medium');
  assert.equal(panelLayout(677, 598).tier, 'medium');
  assert.equal(panelLayout(678, 598).tier, 'wide');
  assert.equal(panelLayout(517, 598).tiles, 4);
  assert.equal(panelLayout(518, 598).tiles, 6);
  assert.equal(panelLayout(677, 598).tileColumns, 6);
  assert.equal(panelLayout(678, 598).tileColumns, 3);
  assert.equal(panelLayout(517, 598).heroWidth, null);
  assert.equal(panelLayout(677, 598).heroWidth, null);
  assert.notEqual(panelLayout(678, 598).heroWidth, null);
});

test('panelLayout: wide tier columns plus the fixed gutters never exceed the content width and the hero column is a share of it', () => {
  for (const w of [678, 700, 758, 900, 1037]) {
    const l = panelLayout(w, 700);
    assert.equal(l.tier, 'wide');
    assert.ok(l.heroWidth > 0 && l.graphWidth > 0, `positive columns at ${w}`);
    assert.ok(l.heroWidth + l.graphWidth < w, `columns fit inside ${w}`);
  }
});

test('panelLayout: compact / medium graph is the content width minus 32 and 104 + round(0.4 * extra height) tall', () => {
  assert.equal(panelLayout(518, 598).graphWidth, 486);
  assert.equal(panelLayout(517, 598).graphWidth, 485);
  assert.equal(panelLayout(400, 598).graphHeight, 104);
  assert.equal(panelLayout(400, 698).graphHeight, 144);
  assert.equal(panelLayout(400, 898).graphHeight, 224);
  assert.equal(panelLayout(400, 603).graphHeight, 106, 'ex 5 -> round(2.0)');
  assert.equal(panelLayout(400, 601).graphHeight, 105, 'ex 3 -> round(1.2)');
});

test('panelLayout: day rows grow by one per 48 extra px and cap at 7 (boundaries 645/646 and 693/694)', () => {
  assert.equal(panelLayout(378, 598).dayRows, 5);
  assert.equal(panelLayout(378, 645).dayRows, 5, 'ex 47');
  assert.equal(panelLayout(378, 646).dayRows, 6, 'ex 48');
  assert.equal(panelLayout(378, 693).dayRows, 6, 'ex 95');
  assert.equal(panelLayout(378, 694).dayRows, 7, 'ex 96');
  assert.equal(panelLayout(378, 898).dayRows, 7);
  assert.ok(panelLayout(758, 646).dayRows >= 6, 'wide reaches 7 days no later than the compact rule');
  assert.equal(panelLayout(758, 694).dayRows, 7);
  assert.equal(panelLayout(1398, 998).dayRows, 7);
});

test('panelLayout: wide and xwide hour strip grows with height (1 row at the base, up to 4 rows, never shrinking) and is absent below wide', () => {
  for (const w of [700, 758, 1100, 1598]) {
    let last = 0;
    const seen = new Set();
    for (let h = 598; h <= 1198; h += 10) {
      const rows = panelLayout(w, h).hourStripRows;
      assert.ok(rows >= last, `hourStripRows never shrinks at ${w}x${h}`);
      assert.ok(rows >= 1 && rows <= 4, `hourStripRows 1..4 at ${w}x${h}`);
      last = rows;
      seen.add(rows);
    }
    assert.equal(panelLayout(w, 598).hourStripRows, 1, `one row at the base height (${w})`);
    assert.ok(last >= 3, `at the max height there are at least 3 rows (${w}), got ${last}`);
    assert.ok(seen.size >= 3, `several steps between base and max (${w})`);
  }
  assert.equal(panelLayout(517, 898).hourStripRows, 0);
  assert.equal(panelLayout(677, 898).hourStripRows, 0);
});

test('panelLayout: the wide and xwide graph grows monotonically with height and is taller at the max height than at the base', () => {
  for (const w of [678, 758, 1038, 1598]) {
    let last = 0;
    for (let h = 598; h <= 1198; h += 7) {
      const g = panelLayout(w, h).graphHeight;
      assert.ok(g >= last, `graphHeight never shrinks at ${w}x${h}`);
      last = g;
    }
    assert.ok(panelLayout(w, 1198).graphHeight >= panelLayout(w, 598).graphHeight + 100, `graph grows by >= 100px over the height range (${w})`);
  }
});

test('panelLayout: xwide is a three-column tier (hero + days | graph + strip | tiles) with the tiles stacked in one column', () => {
  const l = panelLayout(1398, 998);
  assert.equal(l.tier, 'xwide');
  assert.equal(l.tiles, 6);
  assert.ok(l.tileColumns <= 3 && l.tileColumns >= 1, 'tiles are a narrow grid in their own column');
  assert.notEqual(l.heroWidth, null);
  assert.equal(l.dayRows, 7);
  assert.ok(l.graphWidth >= 300 && l.graphWidth < 1398);
  assert.ok(l.hourStripRows >= 2);
  for (const k of ['graphWidth', 'graphHeight', 'heroWidth']) assert.ok(Number.isFinite(l[k]) && l[k] > 0, k);
  assert.ok(panelLayout(1598, 1198).graphHeight >= l.graphHeight);
});

test('panelLayout: axis label and tick density follow the GRAPH width (399/400 and 559/560)', () => {
  // compact / medium: graphWidth = contentWidth - 32.
  const at = (contentWidth) => panelLayout(contentWidth, 598);
  assert.deepEqual([at(431).axisEvery, at(431).tickEvery], [6, 3], 'graph 399');
  assert.deepEqual([at(432).axisEvery, at(432).tickEvery], [4, 2], 'graph 400');
  assert.deepEqual([at(591).axisEvery, at(591).tickEvery], [4, 2], 'graph 559');
  assert.deepEqual([at(592).axisEvery, at(592).tickEvery], [3, 1], 'graph 560');
});

test('panelLayout: heights below the minimum behave as the minimum, and the output is always finite', () => {
  assert.deepEqual(panelLayout(378, 500), panelLayout(378, 598));
  assert.deepEqual(panelLayout(378, 0), panelLayout(378, 598));
  for (let width = 378; width <= 1598; width += 7) {
    for (let height = 598; height <= 1198; height += 13) {
      const layout = panelLayout(width, height);
      for (const [key, value] of Object.entries(layout)) {
        if (typeof value === 'number') assert.ok(Number.isFinite(value) && value >= 0, `${key} at ${width}x${height}`);
      }
      assert.ok(layout.graphWidth >= 300, `graph width at ${width}x${height}`);
      assert.ok(layout.dayRows >= 5 && layout.dayRows <= 7);
    }
  }
});
