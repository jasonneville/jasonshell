// PRD-33: the `mediaWidget` UI preference (RED until shellPreferences.ts has it).
import assert from 'node:assert/strict';
import test from 'node:test';
import { defaultShellPreferences, normalizeShellPreferences } from '../dist-tests/lib/shellPreferences.js';

test('defaults to on', () => {
  assert.equal(defaultShellPreferences.mediaWidget, true);
  assert.equal(normalizeShellPreferences({}).mediaWidget, true);
  assert.equal(normalizeShellPreferences(null).mediaWidget, true);
});

test('honours an explicit boolean either way', () => {
  assert.equal(normalizeShellPreferences({ mediaWidget: false }).mediaWidget, false);
  assert.equal(normalizeShellPreferences({ mediaWidget: true }).mediaWidget, true);
});

test('any non-boolean value falls back to on, never flips the widget off', () => {
  for (const value of ['false', 'true', 0, 1, null, undefined, {}, [], 'off', Number.NaN]) {
    assert.equal(normalizeShellPreferences({ mediaWidget: value }).mediaWidget, true, String(value));
  }
});

test('normalisation is idempotent and leaves the status-widget and other preferences alone', () => {
  const once = normalizeShellPreferences({ mediaWidget: false, topBarWidgets: { cpu: false }, use24HourTime: true });
  assert.deepEqual(normalizeShellPreferences(once), once);
  assert.equal(once.mediaWidget, false);
  assert.equal(once.topBarWidgets.cpu, false);
  assert.equal(once.use24HourTime, true);
  assert.equal(normalizeShellPreferences({ topBarWidgets: { cpu: false } }).mediaWidget, true);
});
