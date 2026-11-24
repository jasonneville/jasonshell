import assert from 'node:assert/strict';
import { test } from 'node:test';
import { reorderPinnedFolders } from '../dist-tests/lib/topBarPins.js';

const alpha = { id: 'a', name: 'Work', path: 'C:\\Alpha\\Work' };
const beta = { id: 'b', name: 'Work', path: 'D:\\Beta\\Work' };
const gamma = { id: 'c', name: 'Gamma', path: 'C:\\Gamma' };

test('reorders first pinned folder to the end', () => {
  assert.deepEqual(reorderPinnedFolders([alpha, beta, gamma], alpha.path, 2), [beta, gamma, alpha]);
});

test('reorders last pinned folder to the beginning', () => {
  assert.deepEqual(reorderPinnedFolders([alpha, beta, gamma], gamma.path, 0), [gamma, alpha, beta]);
});

test('reorders a middle pinned folder by path not display name', () => {
  assert.deepEqual(reorderPinnedFolders([alpha, beta, gamma], beta.path, 0), [beta, alpha, gamma]);
});

test('keeps same array for same slot and missing source', () => {
  const pins = [alpha, beta, gamma];
  assert.equal(reorderPinnedFolders(pins, beta.path, 1), pins);
  assert.equal(reorderPinnedFolders(pins, 'C:\\Missing', 1), pins);
});
