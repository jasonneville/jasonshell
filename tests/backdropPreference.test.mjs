// Tier 3 item 6 (U): the `backdrop` UI preference (auto|on|off). RED until shellPreferences.ts has it.
import assert from 'node:assert/strict';
import test from 'node:test';
import { applyShellPreferences, defaultShellPreferences, normalizeShellPreferences } from '../dist-tests/lib/shellPreferences.js';

const documentElement = () => ({ dataset: {}, style: { setProperty() {} } });

test('backdrop defaults to auto and survives normalisation', () => {
  assert.equal(defaultShellPreferences.backdrop, 'auto');
  assert.equal(normalizeShellPreferences({}).backdrop, 'auto');
  assert.equal(normalizeShellPreferences({ backdrop: 'off' }).backdrop, 'off');
  assert.equal(normalizeShellPreferences({ backdrop: 'on' }).backdrop, 'on');
  assert.equal(normalizeShellPreferences({ backdrop: 'auto' }).backdrop, 'auto');
});

test('unknown backdrop values fall back to auto, never to off', () => {
  for (const value of ['ON', 'Off', '', null, 1, true, {}, [], 'acrylic', 'true']) {
    assert.equal(normalizeShellPreferences({ backdrop: value }).backdrop, 'auto', String(value));
  }
});

test('the html dataset mirrors on and off and clears for auto', () => {
  const html = documentElement();
  applyShellPreferences({ ...defaultShellPreferences, backdrop: 'off' }, { documentElement: html });
  assert.equal(html.dataset.shellBackdrop, 'off');
  applyShellPreferences({ ...defaultShellPreferences, backdrop: 'on' }, { documentElement: html });
  assert.equal(html.dataset.shellBackdrop, 'on');
  applyShellPreferences({ ...defaultShellPreferences, backdrop: 'auto' }, { documentElement: html });
  assert.equal(html.dataset.shellBackdrop, undefined);
});

test('the existing reduced-transparency preference is independent of the backdrop setting', () => {
  const html = documentElement();
  applyShellPreferences({ ...defaultShellPreferences, reducedTransparency: true, backdrop: 'auto' }, { documentElement: html });
  assert.equal(html.dataset.shellTransparency, 'reduced');
  assert.equal(html.dataset.shellBackdrop, undefined);
});
