// Pure layout model of the resizable island panel (RED until src/features/island/panelLayout.ts exists). No DOM, no IPC.
//
// Contract (every name is exported from src/features/island/panelLayout.ts; sizes are LOGICAL px):
//   PANEL_MIN_WIDTH 380, PANEL_MAX_WIDTH 760, PANEL_MIN_HEIGHT 600, PANEL_MAX_HEIGHT 900, PANEL_DEFAULT_WIDTH 380,
//   PANEL_DEFAULT_HEIGHT 600, TIER_MEDIUM_MIN 518, TIER_WIDE_MIN 678 (CONTENT-box widths: window minus the 2px border),
//   KEY_STEP 20, KEY_STEP_LARGE 100.
//   clampPanelSize(width, height) -> { width, height }   rounds to whole px, clamps into range, non-finite -> the default.
//   dragSize(start, dx, dy)       -> { width, height }   width = start.width + 2*dx (the panel stays centred under the pill),
//                                                        height = start.height + dy, rounded and clamped. dx/dy are screenX/Y deltas.
//   gripKeySize(size, key, shiftKey) -> { width, height } | null   ArrowRight/Left = width +/- step, ArrowDown/Up = height
//                                                        +/- step (step 20, 100 with Shift), Home = 380x600, End = 760x900,
//                                                        clamped; any other key -> null (not handled, must propagate).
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
  KEY_STEP,
  KEY_STEP_LARGE,
  PANEL_DEFAULT_HEIGHT,
  PANEL_DEFAULT_WIDTH,
  PANEL_MAX_HEIGHT,
  PANEL_MAX_WIDTH,
  PANEL_MIN_HEIGHT,
  PANEL_MIN_WIDTH,
  TIER_MEDIUM_MIN,
  TIER_WIDE_MIN,
  clampPanelSize,
  dragSize,
  gripKeySize,
  panelLayout
} from '../dist-tests/features/island/panelLayout.js';

test('constants: 380..760 x 600..900, default 380x600, tiers at 518 and 678, steps 20 and 100', () => {
  assert.deepEqual([PANEL_MIN_WIDTH, PANEL_MAX_WIDTH, PANEL_MIN_HEIGHT, PANEL_MAX_HEIGHT], [380, 760, 600, 900]);
  assert.deepEqual([PANEL_DEFAULT_WIDTH, PANEL_DEFAULT_HEIGHT], [380, 600]);
  assert.deepEqual([TIER_MEDIUM_MIN, TIER_WIDE_MIN], [518, 678]);
  assert.deepEqual([KEY_STEP, KEY_STEP_LARGE], [20, 100]);
});

// ------------------------------------------------------------------------------------------------ clampPanelSize

test('clampPanelSize: in-range sizes pass through, out-of-range sizes clamp per axis, fractions round', () => {
  assert.deepEqual(clampPanelSize(500, 700), { width: 500, height: 700 });
  assert.deepEqual(clampPanelSize(380, 600), { width: 380, height: 600 });
  assert.deepEqual(clampPanelSize(760, 900), { width: 760, height: 900 });
  assert.deepEqual(clampPanelSize(379, 599), { width: 380, height: 600 });
  assert.deepEqual(clampPanelSize(761, 901), { width: 760, height: 900 });
  assert.deepEqual(clampPanelSize(-50, 0), { width: 380, height: 600 });
  assert.deepEqual(clampPanelSize(5000, 5000), { width: 760, height: 900 });
  assert.deepEqual(clampPanelSize(500, 5000), { width: 500, height: 900 });
  assert.deepEqual(clampPanelSize(400.4, 700.5), { width: 400, height: 701 });
});

test('clampPanelSize: NaN falls back to the default on that axis and never throws', () => {
  assert.deepEqual(clampPanelSize(Number.NaN, Number.NaN), { width: 380, height: 600 });
  assert.deepEqual(clampPanelSize(Number.NaN, 700), { width: 380, height: 700 });
  assert.deepEqual(clampPanelSize(500, Number.NaN), { width: 500, height: 600 });
});

// ------------------------------------------------------------------------------------------------ dragSize

test('dragSize: width grows by twice the horizontal delta (centred under the pill), height by the vertical delta', () => {
  const start = { width: 380, height: 600 };
  assert.deepEqual(dragSize(start, 0, 0), start);
  assert.deepEqual(dragSize(start, 10, 20), { width: 400, height: 620 });
  assert.deepEqual(dragSize({ width: 500, height: 700 }, -30, -50), { width: 440, height: 650 });
  assert.deepEqual(dragSize({ width: 500, height: 700 }, 25, 0), { width: 550, height: 700 });
});

test('dragSize: clamps at every edge and rounds fractional deltas', () => {
  const start = { width: 500, height: 700 };
  assert.deepEqual(dragSize(start, 10_000, 10_000), { width: 760, height: 900 });
  assert.deepEqual(dragSize(start, -10_000, -10_000), { width: 380, height: 600 });
  assert.deepEqual(dragSize(start, 10.25, 3.4), { width: 521, height: 703 });
  assert.deepEqual(dragSize(start, Number.NaN, Number.NaN), start, 'a bad delta changes nothing');
});

// ------------------------------------------------------------------------------------------------ gripKeySize

test('gripKeySize: arrows step by 20 (width by the window width, height by the window height)', () => {
  const at = { width: 500, height: 700 };
  assert.deepEqual(gripKeySize(at, 'ArrowRight', false), { width: 520, height: 700 });
  assert.deepEqual(gripKeySize(at, 'ArrowLeft', false), { width: 480, height: 700 });
  assert.deepEqual(gripKeySize(at, 'ArrowDown', false), { width: 500, height: 720 });
  assert.deepEqual(gripKeySize(at, 'ArrowUp', false), { width: 500, height: 680 });
});

test('gripKeySize: Shift steps by 100', () => {
  const at = { width: 500, height: 700 };
  assert.deepEqual(gripKeySize(at, 'ArrowRight', true), { width: 600, height: 700 });
  assert.deepEqual(gripKeySize(at, 'ArrowLeft', true), { width: 400, height: 700 });
  assert.deepEqual(gripKeySize(at, 'ArrowDown', true), { width: 500, height: 800 });
  assert.deepEqual(gripKeySize(at, 'ArrowUp', true), { width: 500, height: 600 });
});

test('gripKeySize: Home resets to 380x600, End jumps to 760x900, from anywhere', () => {
  assert.deepEqual(gripKeySize({ width: 500, height: 700 }, 'Home', false), { width: 380, height: 600 });
  assert.deepEqual(gripKeySize({ width: 500, height: 700 }, 'End', false), { width: 760, height: 900 });
  assert.deepEqual(gripKeySize({ width: 380, height: 600 }, 'Home', true), { width: 380, height: 600 });
});

test('gripKeySize: steps clamp at the limits and return the unchanged size (not null)', () => {
  assert.deepEqual(gripKeySize({ width: 380, height: 600 }, 'ArrowLeft', false), { width: 380, height: 600 });
  assert.deepEqual(gripKeySize({ width: 380, height: 600 }, 'ArrowUp', true), { width: 380, height: 600 });
  assert.deepEqual(gripKeySize({ width: 750, height: 890 }, 'ArrowRight', true), { width: 760, height: 890 });
  assert.deepEqual(gripKeySize({ width: 750, height: 890 }, 'ArrowDown', true), { width: 750, height: 900 });
});

test('gripKeySize: every other key is not handled (null), so [ ] digits, Tab, Escape and letters keep propagating', () => {
  for (const key of ['[', ']', '1', '2', '0', 'Tab', 'Escape', 'Enter', ' ', 'a', 'PageUp', 'PageDown', 'Shift']) {
    assert.equal(gripKeySize({ width: 500, height: 700 }, key, false), null, `key ${JSON.stringify(key)}`);
  }
});

// ------------------------------------------------------------------------------------------------ panelLayout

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

test('panelLayout at 758x898 (max window): wide, 6 tiles as 3x2, 7 days, two hour-strip rows', () => {
  // L = round(718 * 0.44) = 316; R = 758 - 40 - 316 - 29 = 373; graph 240 + round(300 * 0.3) = 330.
  assert.deepEqual(panelLayout(758, 898), {
    tier: 'wide', tiles: 6, tileColumns: 3, dayRows: 7, graphWidth: 373, graphHeight: 330,
    heroWidth: 316, hourStripRows: 2, axisEvery: 6, tickEvery: 3
  });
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

test('panelLayout: the wide formulas at the narrowest wide width (678x598) and at 700x700', () => {
  // 678: L = round(638 * 0.44) = round(280.72) = 281, R = 678 - 40 - 281 - 29 = 328, graph 240 at ex 0, one strip row.
  const narrow = panelLayout(678, 598);
  assert.equal(narrow.heroWidth, 281);
  assert.equal(narrow.graphWidth, 328);
  assert.equal(narrow.graphHeight, 240);
  assert.equal(narrow.hourStripRows, 1);
  assert.equal(narrow.dayRows, 5);
  // 700x700: ex 102, L = round(660 * 0.44) = round(290.4) = 290, R = 341, graph 240 + round(30.6) = 271.
  const mid = panelLayout(700, 700);
  assert.deepEqual([mid.heroWidth, mid.graphWidth, mid.graphHeight, mid.hourStripRows], [290, 341, 271, 1]);
  assert.equal(mid.heroWidth + 40 + mid.graphWidth + 29, 700, 'the columns plus the fixed gutters add up to the content width');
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
  assert.equal(panelLayout(758, 646).dayRows, 6, 'the same rule in the wide tier');
  assert.equal(panelLayout(758, 694).dayRows, 7);
});

test('panelLayout: the wide hour strip gets a second row at 200 extra px (boundary 797/798) and is absent below wide', () => {
  assert.equal(panelLayout(700, 797).hourStripRows, 1);
  assert.equal(panelLayout(700, 798).hourStripRows, 2);
  assert.equal(panelLayout(517, 898).hourStripRows, 0);
  assert.equal(panelLayout(677, 898).hourStripRows, 0);
});

test('panelLayout: the wide graph is 240 + round(0.3 * extra height) tall', () => {
  assert.equal(panelLayout(758, 598).graphHeight, 240);
  assert.equal(panelLayout(758, 698).graphHeight, 270);
  assert.equal(panelLayout(758, 898).graphHeight, 330);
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
  for (let width = 378; width <= 758; width += 7) {
    for (let height = 598; height <= 898; height += 13) {
      const layout = panelLayout(width, height);
      for (const [key, value] of Object.entries(layout)) {
        if (typeof value === 'number') assert.ok(Number.isFinite(value) && value >= 0, `${key} at ${width}x${height}`);
      }
      assert.ok(layout.graphWidth >= 300, `graph width at ${width}x${height}`);
      assert.ok(layout.dayRows >= 5 && layout.dayRows <= 7);
    }
  }
});
