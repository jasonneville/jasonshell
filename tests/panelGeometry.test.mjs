// Pure movable-panel geometry (src/lib/panelGeometry.ts): the TypeScript mirror of src-tauri/src/panel_geometry/math.rs and
// the gesture math of mockup concept #1 (docs/mockups/resizable-panel-move-symmetric-mockups.html, engine L409-724).
// Shared vectors: tests/fixtures/panel-geometry-vectors.json (also read by src-tauri/tests/panel_geometry_math.rs).
//
// Seam pinned here (every function pure, logical px, `geo` = the PanelGeometry payload Rust sends: workLeft, workRight,
// maxWidth, maxHeight, anchorCenterX, anchorLabel, bounds{minWidth,minHeight,maxWidth,maxHeight,defaultWidth,defaultHeight}):
//   EDGE_MARGIN 8, MOVE_THRESHOLD 4, KEY_STEP 20, KEY_COMMIT_DELAY_MS 400, FLASH_MS 1100, READOUT_FADE_MS 1100, KEY_READOUT_MS 900
//   clampCenter(centerX, width, geo)                        -> number
//   moveTo(rawCenterX, width, geo)                          -> { centerX, hitX: 'left' | 'right' | null }
//   resizeSymmetric(dir, dx, dy, start{width,height,centerX}, geo) -> { width, height, centerX, hitW, hitH }  (hit*: 'min'|'max'|'edge'|null)
//   isDocked(centerX, width, geo)                           -> boolean   (|centerX - clampCenter(geo.anchorCenterX, width)| < 1)
//   relText(centerX, geo)                                   -> 'on A' | '+D from A' | '−D from A'
//   relSpoken(centerX, geo)                                 -> 'docked under A' | 'D right of A' | 'D left of A'
//   chipState({ centerX, width, height }, geo, adjusted)    -> { label, icon }   icon false only for 'Default'
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import * as api from '../dist-tests/lib/panelGeometry.js';

const vectors = JSON.parse(readFileSync(new URL('./fixtures/panel-geometry-vectors.json', import.meta.url), 'utf8'));
const { geo, moveCases, resizeCases, relCases } = vectors.gesture;
const MINUS = '−';

const near = (actual, expected, label) => assert.ok(Math.abs(actual - expected) < 1e-9, `${label}: got ${actual}, want ${expected}`);

test('constants are the mockup values', () => {
  assert.equal(api.EDGE_MARGIN, 8);
  assert.equal(api.MOVE_THRESHOLD, 4);
  assert.equal(api.KEY_STEP, 20);
  assert.equal(api.KEY_COMMIT_DELAY_MS, 400);
  assert.equal(api.FLASH_MS, 1100);
  assert.equal(api.READOUT_FADE_MS, 1100);
  assert.equal(api.KEY_READOUT_MS, 900);
  assert.equal(vectors.margin, api.EDGE_MARGIN, 'the shared vectors use the same margin as Rust');
});

test('clampCenter keeps the 8 px margin on both edges (shared vectors with Rust)', () => {
  for (const c of vectors.centerCases) {
    near(api.clampCenter(c.requested, c.width, { workLeft: c.workLeft, workRight: c.workRight }), c.expected, c.name);
  }
});

test('isDocked: strict 1 px tolerance around the clamped anchor (shared vectors with Rust)', () => {
  for (const c of vectors.dockCases) {
    const g = { workLeft: c.workLeft, workRight: c.workRight, anchorCenterX: c.anchorCenter };
    near(api.clampCenter(c.anchorCenter, c.width, g), c.expectedDock, `${c.name} dock`);
    assert.equal(api.isDocked(c.centerX, c.width, g), c.docked, c.name);
  }
});

test('moveTo clamps to the margins and flags edge hits only past the 0.5 px tolerance', () => {
  for (const c of moveCases) {
    const got = api.moveTo(c.rawCenter, c.width, geo);
    near(got.centerX, c.expected.centerX, `${c.name} centerX`);
    assert.equal(got.hitX ?? null, c.expected.hitX, `${c.name} hitX`);
  }
});

test('resizeSymmetric: both edges move, width/height clamp at min/max, a wall hit reports edge and beats max', () => {
  for (const c of resizeCases) {
    const got = api.resizeSymmetric(c.dir, c.dx, c.dy, c.start, geo);
    for (const key of ['width', 'height', 'centerX']) near(got[key], c.expected[key], `${c.name} ${key}`);
    assert.equal(got.hitW ?? null, c.expected.hitW, `${c.name} hitW`);
    assert.equal(got.hitH ?? null, c.expected.hitH, `${c.name} hitH`);
  }
});

test('resizeSymmetric never mutates its inputs and never moves the centre for a width change inside the walls', () => {
  const start = { width: 400, height: 300, centerX: 500 };
  const frozen = JSON.stringify([start, geo]);
  api.resizeSymmetric('r', 10, 10, start, geo);
  assert.equal(JSON.stringify([start, geo]), frozen);
  for (const dx of [-120, -1, 0, 1, 80]) assert.equal(api.resizeSymmetric('l', dx, 0, start, geo).centerX, 500);
});

test('relText: exact strings with U+2212 minus, rounding like Math.round', () => {
  for (const c of relCases) {
    assert.equal(api.relText(geo.anchorCenterX + c.delta, geo), c.text, c.name);
  }
  assert.equal(api.relText(geo.anchorCenterX - 5, geo).charCodeAt(0), 0x2212, 'minus is U+2212, not a hyphen');
  assert.ok(!api.relText(geo.anchorCenterX - 5, geo).includes('-'));
});

test('relSpoken: docked under / right of / left of', () => {
  for (const c of relCases) {
    assert.equal(api.relSpoken(geo.anchorCenterX + c.delta, geo), c.spoken, c.name);
  }
});

test('anchor label comes from the geometry, not a constant', () => {
  const other = { ...geo, anchorLabel: 'Processes' };
  assert.equal(api.relText(geo.anchorCenterX, other), 'on Processes');
  assert.equal(api.relSpoken(geo.anchorCenterX + 12, other), '12 right of Processes');
});

test('chipState order: Default, then Adjusted, then Moved, then Remembered', () => {
  const at = { centerX: 500, width: 400, height: 300 };
  assert.deepEqual(api.chipState(at, geo, false), { label: 'Default', icon: false });
  // Docked at the default size wins over .
  assert.equal(api.chipState(at, geo, true).label, 'Default');
  // Not default size: Adjusted beats Moved/Remembered.
  assert.deepEqual(api.chipState({ ...at, width: 480 }, geo, true), { label: 'Adjusted', icon: true });
  assert.deepEqual(api.chipState({ ...at, centerX: 347.4 }, geo, true), { label: 'Adjusted', icon: true });
  // Off the dock and not adjusted: "Moved · x N" with the rounded centre.
  assert.deepEqual(api.chipState({ ...at, centerX: 347.4 }, geo, false), { label: 'Moved · x 347', icon: true });
  assert.equal(api.chipState({ ...at, centerX: 347.6 }, geo, false).label, 'Moved · x 348');
  // Docked but resized: Remembered.
  assert.deepEqual(api.chipState({ ...at, width: 480 }, geo, false), { label: 'Remembered', icon: true });
  assert.deepEqual(api.chipState({ ...at, height: 320 }, geo, false), { label: 'Remembered', icon: true });
});

test('chipState uses the Rust default size, not hard-coded numbers', () => {
  const other = { ...geo, bounds: { ...geo.bounds, defaultWidth: 460, defaultHeight: 420 } };
  assert.equal(api.chipState({ centerX: 500, width: 460, height: 420 }, other, false).label, 'Default');
  assert.equal(api.chipState({ centerX: 500, width: 400, height: 300 }, other, false).label, 'Remembered');
});
