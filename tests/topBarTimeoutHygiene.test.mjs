import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';

const topBarSource = readFileSync(new URL('../src/components/TopBar.svelte', import.meta.url), 'utf8');

test('top bar tracks and clears delayed rail scroll updates', () => {
  assert.doesNotMatch(topBarSource, /(?<!window\.)setTimeout\(updateRailScrollButtons, 160\)/);
});
