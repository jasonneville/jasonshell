import assert from 'node:assert/strict';
import test from 'node:test';
import { browserCandidates } from './browser/support/browser.mjs';
import { selectSpecs } from '../scripts/run-browser-tests.mjs';

test('browser selection prefers explicit overrides and otherwise Edge then Chrome', () => {
  assert.deepEqual(browserCandidates({}, () => false).map((c) => c.label), ['channel:msedge', 'channel:chrome']);
  assert.deepEqual(browserCandidates({ JASONSHELL_BROWSER_CHANNEL: 'chrome' }, () => true).map((c) => c.label), ['channel:chrome']);
  assert.deepEqual(browserCandidates({ JASONSHELL_BROWSER_PATH: 'X:/b.exe', JASONSHELL_BROWSER_CHANNEL: 'msedge' }, () => true).map((c) => c.label), ['path:X:/b.exe', 'channel:msedge']);
});

test('fallback executables are only offered when they exist', () => {
  const labels = browserCandidates({}, (path) => path.endsWith('chrome.exe')).map((c) => c.label);
  assert.equal(labels.filter((label) => label.startsWith('path:')).length, 1);
  assert.ok(labels.at(-1).endsWith('chrome.exe'));
});

test('spec selection filters by substring and defaults to all', () => {
  const all = ['a.spec.mjs', 'close-parity.spec.mjs', 'close-x.spec.mjs'];
  assert.deepEqual(selectSpecs(all, []), all);
  assert.deepEqual(selectSpecs(all, ['close']), ['close-parity.spec.mjs', 'close-x.spec.mjs']);
  assert.deepEqual(selectSpecs(all, ['nothing']), []);
});
