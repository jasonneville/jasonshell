import assert from 'node:assert/strict';
import test from 'node:test';

import { findPaneInDirection } from '../dist-tests/features/terminal/terminalPaneTree.js';

const leaf = (id) => ({ kind: 'leaf', pane: { paneId: id, sessionId: id, title: id, focused: false } });
const split = (direction, first, second, id = `${direction}-${first.pane?.paneId ?? 'x'}`) => ({ kind: 'split', splitId: id, direction, first, second });

// A | [B over C]
const lShape = split('right', leaf('A'), split('down', leaf('B'), leaf('C'), 'inner'), 'outer');
// [A B] over [C D]  (2x2 grid built as rows)
const gridRows = split('down', split('right', leaf('A'), leaf('B'), 'r1'), split('right', leaf('C'), leaf('D'), 'r2'), 'rows');
// [A C] | [B D]  (2x2 grid built as columns)
const gridCols = split('right', split('down', leaf('A'), leaf('C'), 'c1'), split('down', leaf('B'), leaf('D'), 'c2'), 'cols');

test('stacked right column: up/down move between the stacked panes', () => {
  assert.equal(findPaneInDirection(lShape, 'C', 'up'), 'B');
  assert.equal(findPaneInDirection(lShape, 'B', 'down'), 'C');
});

test('stacked right column: left from either stacked pane reaches the left pane', () => {
  assert.equal(findPaneInDirection(lShape, 'B', 'left'), 'A');
  assert.equal(findPaneInDirection(lShape, 'C', 'left'), 'A');
});

test('right from the tall left pane ties on gap, overlap and distance and picks tree order (B)', () => {
  assert.equal(findPaneInDirection(lShape, 'A', 'right'), 'B');
});

test('no pane in that direction returns null (no wrap-around)', () => {
  assert.equal(findPaneInDirection(lShape, 'A', 'left'), null);
  assert.equal(findPaneInDirection(lShape, 'A', 'up'), null);
  assert.equal(findPaneInDirection(lShape, 'A', 'down'), null);
  assert.equal(findPaneInDirection(lShape, 'B', 'up'), null);
  assert.equal(findPaneInDirection(lShape, 'C', 'down'), null);
  assert.equal(findPaneInDirection(lShape, 'B', 'right'), null);
  assert.equal(findPaneInDirection(lShape, 'C', 'right'), null);
});


for (const [name, tree] of [['rows', gridRows], ['columns', gridCols]]) {
  test(`2x2 grid built as ${name}: every direction is geometric`, () => {
    assert.equal(findPaneInDirection(tree, 'A', 'right'), 'B');
    assert.equal(findPaneInDirection(tree, 'A', 'down'), 'C');
    assert.equal(findPaneInDirection(tree, 'B', 'left'), 'A');
    assert.equal(findPaneInDirection(tree, 'B', 'down'), 'D');
    assert.equal(findPaneInDirection(tree, 'C', 'up'), 'A');
    assert.equal(findPaneInDirection(tree, 'C', 'right'), 'D');
    assert.equal(findPaneInDirection(tree, 'D', 'left'), 'C');
    assert.equal(findPaneInDirection(tree, 'D', 'up'), 'B');
    assert.equal(findPaneInDirection(tree, 'A', 'left'), null);
    assert.equal(findPaneInDirection(tree, 'A', 'up'), null);
    assert.equal(findPaneInDirection(tree, 'D', 'right'), null);
    assert.equal(findPaneInDirection(tree, 'D', 'down'), null);
  });
}

test('deeper tree: only panes that overlap on the perpendicular axis qualify, nearest edge wins', () => {
  // left column: A over B ; right column: C (top) | D (bottom-left) E (bottom-right)
  const tree = split('right',
    split('down', leaf('A'), leaf('B'), 'left'),
    split('down', leaf('C'), split('right', leaf('D'), leaf('E'), 'bot'), 'rightcol'),
    'root');
  assert.equal(findPaneInDirection(tree, 'E', 'up'), 'C');
  assert.equal(findPaneInDirection(tree, 'D', 'up'), 'C');
  assert.equal(findPaneInDirection(tree, 'C', 'down'), 'D');
  assert.equal(findPaneInDirection(tree, 'D', 'left'), 'B');
  assert.equal(findPaneInDirection(tree, 'E', 'left'), 'D');
  assert.equal(findPaneInDirection(tree, 'B', 'right'), 'D');
  assert.equal(findPaneInDirection(tree, 'A', 'right'), 'C');
});

test('uneven depth: larger perpendicular overlap beats tree order on equal gaps', () => {
  // A on the left; right column is C over (D | E) is not needed: use left column split into 3 uneven rows.
  // left: P (top half) over Q (bottom half). right: R (top 3/4 is impossible in halves) -> use nesting:
  // right column: [R over [S over T]] gives R top half, S third-quarter, T bottom quarter.
  const tree = split('right',
    leaf('P'),
    split('down', leaf('R'), split('down', leaf('S'), leaf('T'), 'st'), 'rst'),
    'root');
  // P spans full height; R covers top half (overlap .5), S .25, T .25 -> R is the largest overlap.
  assert.equal(findPaneInDirection(tree, 'P', 'right'), 'R');
  assert.equal(findPaneInDirection(tree, 'T', 'left'), 'P');
  assert.equal(findPaneInDirection(tree, 'T', 'up'), 'S');
});

test('unknown pane id, single pane and null tree all return null', () => {
  assert.equal(findPaneInDirection(lShape, 'nope', 'left'), null);
  assert.equal(findPaneInDirection(leaf('only'), 'only', 'left'), null);
  assert.equal(findPaneInDirection(leaf('only'), 'only', 'up'), null);
  assert.equal(findPaneInDirection(null, 'A', 'right'), null);
});
