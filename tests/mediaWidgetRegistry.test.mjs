// PRD-33 (island pill update): the "Now playing island" switch is searchable from Settings (RED until settingsRegistry.ts lists it).
import assert from 'node:assert/strict';
import test from 'node:test';
import { SETTINGS_REGISTRY, searchSettings } from '../dist-tests/features/settings/settingsRegistry.js';

test('bars-clock.widget-media is a Bars & clock toggle bound to the mediaWidget preference', () => {
  const entry = SETTINGS_REGISTRY.find((item) => item.id === 'bars-clock.widget-media');
  assert.ok(entry, 'registered');
  assert.equal(entry.page, 'bars-clock');
  assert.equal(entry.kind, 'toggle');
  assert.equal(entry.label, 'Now playing island');
  assert.equal(entry.inline?.control, 'toggle');
  assert.match(entry.inline.key, /mediaWidget$/);
});

test('label and synonyms (music, spotify, media, song) find it on Bars & clock', () => {
  for (const query of ['Now playing island', 'now playing', 'island', 'music', 'spotify', 'media', 'song']) {
    const hit = searchSettings(query).find((result) => result.entry.id === 'bars-clock.widget-media');
    assert.ok(hit, `"${query}" finds bars-clock.widget-media`);
    assert.match(hit.breadcrumb, /Bars & clock/);
  }
});

test('registry ids stay unique', () => {
  const ids = SETTINGS_REGISTRY.map((item) => item.id);
  assert.equal(new Set(ids).size, ids.length);
});
