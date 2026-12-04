// PRD-34: the `topBarWidgets` UI preference (RED until shellPreferences.ts has it).
import assert from 'node:assert/strict';
import test from 'node:test';
import { defaultShellPreferences, normalizeShellPreferences } from '../dist-tests/lib/shellPreferences.js';

const DEFAULTS = { battery: true, network: true, cpu: true, memory: true, disk: false };

test('defaults: battery, network, cpu and memory on, disk off', () => {
  assert.deepEqual(defaultShellPreferences.topBarWidgets, DEFAULTS);
  assert.deepEqual(normalizeShellPreferences({}).topBarWidgets, DEFAULTS);
  assert.deepEqual(normalizeShellPreferences(null).topBarWidgets, DEFAULTS);
});

test('each flag is honoured independently', () => {
  for (const key of Object.keys(DEFAULTS)) {
    for (const value of [true, false]) {
      assert.equal(normalizeShellPreferences({ topBarWidgets: { [key]: value } }).topBarWidgets[key], value, `${key}=${value}`);
    }
  }
  assert.deepEqual(
    normalizeShellPreferences({ topBarWidgets: { battery: false, disk: true } }).topBarWidgets,
    { ...DEFAULTS, battery: false, disk: true },
    'missing keys fall back to their own default'
  );
});

test('garbage never flips a widget: non-boolean values and non-object containers use the defaults', () => {
  for (const value of ['true', 'false', 0, 1, null, {}, [], 'on']) {
    assert.deepEqual(normalizeShellPreferences({ topBarWidgets: { battery: value, disk: value } }).topBarWidgets, DEFAULTS, JSON.stringify(value));
  }
  for (const container of [null, undefined, 'x', 5, true, [], [true]]) {
    assert.deepEqual(normalizeShellPreferences({ topBarWidgets: container }).topBarWidgets, DEFAULTS, JSON.stringify(container));
  }
});

test('unknown widget keys are dropped', () => {
  assert.deepEqual(normalizeShellPreferences({ topBarWidgets: { gpu: true, cpu: false } }).topBarWidgets, { ...DEFAULTS, cpu: false });
});

test('normalisation is idempotent and does not alias the shared defaults', () => {
  const once = normalizeShellPreferences({ topBarWidgets: { memory: false } });
  assert.deepEqual(normalizeShellPreferences(once).topBarWidgets, once.topBarWidgets);
  const a = normalizeShellPreferences({});
  a.topBarWidgets.battery = false;
  assert.equal(normalizeShellPreferences({}).topBarWidgets.battery, true);
  assert.equal(defaultShellPreferences.topBarWidgets.battery, true);
});

test('other preferences are untouched by the new field', () => {
  const prefs = normalizeShellPreferences({ use24HourTime: true, topBarWidgets: { cpu: false } });
  assert.equal(prefs.use24HourTime, true);
  assert.equal(prefs.showSeconds, true);
});
