// PRD-34: every remaining top-bar widget switch (CPU and Memory moved into the island panel) is searchable from Settings (RED until settingsRegistry.ts lists them).
import assert from 'node:assert/strict';
import test from 'node:test';
import { SETTINGS_REGISTRY, searchSettings } from '../dist-tests/features/settings/settingsRegistry.js';

const WIDGETS = [
  ['bars-clock.widget-battery', 'Battery', 'battery'],
  ['bars-clock.widget-network', 'Network', 'wifi'],
  ['bars-clock.widget-disk', 'Disk', 'storage']
];

test('each widget has a Bars & clock toggle entry with an inline key', () => {
  for (const [id, label] of WIDGETS) {
    const entry = SETTINGS_REGISTRY.find((item) => item.id === id);
    assert.ok(entry, `${id} is registered`);
    assert.equal(entry.page, 'bars-clock');
    assert.equal(entry.kind, 'toggle');
    assert.equal(entry.inline?.control, 'toggle');
    assert.ok(entry.inline.key.length > 0);
    assert.match(entry.label, new RegExp(`^${label}`), `${id} label starts with the widget name`);
  }
  const keys = WIDGETS.map(([id]) => SETTINGS_REGISTRY.find((item) => item.id === id)?.inline?.key);
  assert.equal(new Set(keys).size, keys.length, 'inline keys are unique');
});

test('searching a widget name or a synonym finds its entry on Bars & clock', () => {
  for (const [id, label, synonym] of WIDGETS) {
    for (const query of [label, label.toLowerCase(), synonym, 'top bar ' + label.toLowerCase()]) {
      const hit = searchSettings(query).find((result) => result.entry.id === id);
      assert.ok(hit, `"${query}" finds ${id}`);
      assert.match(hit.breadcrumb, /Bars & clock/);
    }
  }
});

test('the CPU and Memory chip switches are gone: those metrics live in the island panel now', () => {
  for (const id of ['bars-clock.widget-cpu', 'bars-clock.widget-memory']) {
    assert.equal(SETTINGS_REGISTRY.find((item) => item.id === id), undefined, `${id} must not be registered`);
  }
});
