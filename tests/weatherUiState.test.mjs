// The Rust-owned `weather` UI-state section on the renderer side (RED until src/lib/uiState.ts knows `weather`).
//  * UI_STATE_SECTIONS lists `weather`; FIRST_PAINT_KEYS.weather is a non-empty localStorage key.
//  * mirrorToFirstPaintCache writes a confirmed weather value (as JSON) under that key, only when the section changed,
//    never for an absent (null) section, never from a read-only snapshot.
// The island panel has NO save_ui_state grant: it writes through `save_weather_state` (tests/components/island-panel-weather.test.ts).
import assert from 'node:assert/strict';
import test from 'node:test';
import { FIRST_PAINT_KEYS, UI_STATE_SECTIONS, mirrorToFirstPaintCache } from '../dist-tests/lib/uiState.js';
import { memoryStorage } from './support/fakeRustUiState.mjs';

const empty = { revision: 0, value: null };
const snapshot = (weather, over = {}) => ({
  revision: 1, readOnly: false, error: null, initial: false,
  preferences: empty, themes: empty, launcherOrder: empty, controlOrder: empty, searchUsage: empty, searchPanel: empty,
  weather, ...over
});
const value = { version: 1, cities: [], defaultCityId: null, activeCityId: null, units: 'metric', lastTab: 'weather' };

test('weather is a known UI-state section with a first-paint key', () => {
  assert.ok(UI_STATE_SECTIONS.includes('weather'));
  assert.equal(typeof FIRST_PAINT_KEYS.weather, 'string');
  assert.ok(FIRST_PAINT_KEYS.weather.length > 0);
  const keys = Object.values(FIRST_PAINT_KEYS);
  assert.equal(new Set(keys).size, keys.length, 'first-paint keys are unique');
});

test('a confirmed weather value is mirrored to the first-paint cache as JSON', () => {
  const storage = memoryStorage();
  mirrorToFirstPaintCache(snapshot({ revision: 2, value }), new Set(['weather']), storage);
  assert.deepEqual(JSON.parse(storage.values.get(FIRST_PAINT_KEYS.weather)), value);
});

test('nothing is mirrored for an unchanged, absent or read-only weather section', () => {
  const unchanged = memoryStorage();
  mirrorToFirstPaintCache(snapshot({ revision: 2, value }), new Set(['themes']), unchanged);
  assert.equal(unchanged.values.get(FIRST_PAINT_KEYS.weather) ?? null, null);
  const absent = memoryStorage();
  mirrorToFirstPaintCache(snapshot(empty), new Set(['weather']), absent);
  assert.equal(absent.values.get(FIRST_PAINT_KEYS.weather) ?? null, null);
  const readOnly = memoryStorage();
  mirrorToFirstPaintCache(snapshot({ revision: 2, value }, { readOnly: true }), new Set(['weather']), readOnly);
  assert.equal(readOnly.values.get(FIRST_PAINT_KEYS.weather) ?? null, null);
});
