// FE-03: PROPOSED SEAM. Pure helper `highlightRuns(text, spans)` in src/lib/searchHighlight.ts replaces the per-character
// `highlightParts` in SearchPanelSurface.svelte. `spans` is the engine's flat [start, length, start, length, ...] array of
// code-point offsets (the old code used Array.from(text) indexes). Returns contiguous runs, concatenating to `text`.
// RED until src/lib/searchHighlight.ts exists (compiled to dist-tests/lib/searchHighlight.js by `npm run test:node`).
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { highlightRuns } from '../dist-tests/lib/searchHighlight.js';

const join = (runs) => runs.map((run) => run.text).join('');

test('FE-03 no spans yields one plain run, empty text yields no runs', () => {
  assert.deepEqual(highlightRuns('Spotify', undefined), [{ text: 'Spotify', highlighted: false }]);
  assert.deepEqual(highlightRuns('Spotify', []), [{ text: 'Spotify', highlighted: false }]);
  assert.deepEqual(highlightRuns('', [0, 2]), []);
});

test('FE-03 builds contiguous runs, not one run per character', () => {
  const runs = highlightRuns('Spotify', [0, 2, 4, 1]);
  assert.deepEqual(runs, [
    { text: 'Sp', highlighted: true },
    { text: 'ot', highlighted: false },
    { text: 'i', highlighted: true },
    { text: 'fy', highlighted: false }
  ]);
});

test('FE-03 adjacent and overlapping spans merge into one run', () => {
  assert.deepEqual(highlightRuns('abcdef', [0, 2, 2, 2]), [{ text: 'abcd', highlighted: true }, { text: 'ef', highlighted: false }]);
  assert.deepEqual(highlightRuns('abcdef', [1, 3, 2, 3]), [{ text: 'a', highlighted: false }, { text: 'bcde', highlighted: true }, { text: 'f', highlighted: false }]);
});

test('FE-03 unsorted spans give the same runs as sorted ones', () => {
  assert.deepEqual(highlightRuns('abcdef', [4, 1, 0, 1]), highlightRuns('abcdef', [0, 1, 4, 1]));
});

test('FE-03 whole-string, leading and trailing spans', () => {
  assert.deepEqual(highlightRuns('abc', [0, 3]), [{ text: 'abc', highlighted: true }]);
  assert.deepEqual(highlightRuns('abc', [2, 1]), [{ text: 'ab', highlighted: false }, { text: 'c', highlighted: true }]);
});

test('FE-03 out-of-range, negative, zero-length and odd-length data degrade safely and never lose text', () => {
  assert.deepEqual(highlightRuns('abc', [5, 2]), [{ text: 'abc', highlighted: false }]);
  assert.deepEqual(highlightRuns('abc', [1, 99]), [{ text: 'a', highlighted: false }, { text: 'bc', highlighted: true }]);
  assert.deepEqual(highlightRuns('abc', [1, 0]), [{ text: 'abc', highlighted: false }]);
  assert.equal(join(highlightRuns('abc', [-2, 3, 1])), 'abc');
  assert.equal(join(highlightRuns('abc', [1])), 'abc');
  assert.ok(highlightRuns('abc', [-2, 3]).every((run) => run.text.length > 0), 'no empty runs');
});

test('FE-03 offsets count code points like the previous Array.from implementation (no split surrogate pairs)', () => {
  const text = 'a\u{1F600}bc';
  assert.deepEqual(highlightRuns(text, [1, 1]), [
    { text: 'a', highlighted: false },
    { text: '\u{1F600}', highlighted: true },
    { text: 'bc', highlighted: false }
  ]);
  assert.equal(join(highlightRuns(text, [0, 2])), text);
});

test('FE-03 parity with the legacy per-character selection for random span sets', () => {
  const text = 'Visual Studio Code - settings.json';
  const chars = Array.from(text);
  for (const spans of [[0, 1, 7, 6], [3, 4, 20, 5], [0, 34], [10, 2, 11, 2, 30, 4]]) {
    const selected = new Set();
    for (let i = 0; i < spans.length; i += 2) for (let o = 0; o < spans[i + 1]; o += 1) selected.add(spans[i] + o);
    const expected = chars.map((character, index) => ({ character, highlighted: selected.has(index) }));
    const flattened = highlightRuns(text, spans).flatMap((run) => Array.from(run.text).map((character) => ({ character, highlighted: run.highlighted })));
    assert.deepEqual(flattened, expected);
  }
});
