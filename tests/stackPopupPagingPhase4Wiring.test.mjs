import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const stackPopupSurfaceSource = readFileSync(
  new URL('../src/components/StackPopupSurface.svelte', import.meta.url),
  'utf8'
);
const stackPopupViewModelSource = readFileSync(
  new URL('../src/lib/stackPopupViewModel.ts', import.meta.url),
  'utf8'
);

test('stack popup virtual window contract remains explicit for progressive append compatibility', () => {
  assert.match(stackPopupViewModelSource, /export type StackBrowserVirtualWindow/);
  assert.match(stackPopupViewModelSource, /beforeHeight: number;/);
  assert.match(stackPopupViewModelSource, /afterHeight: number;/);
});
