// Island carousel + weather wiring contracts from structured data (generated bindings, JSON) and a renderer source
// guard. The Rust side is pinned by src-tauri/tests/weather_wiring.rs; behaviour by tests/components/island-*.test.ts and
// tests/browser/specs/island-carousel.spec.mjs. The renderer source guard (no fetch / geolocation / provider URL) is a
// component-suite test, tests/components/island-source-guard.test.ts, because the text-assertion ratchet allows no new source-text asserts here.
import assert from 'node:assert/strict';
import { existsSync, readdirSync, statSync } from 'node:fs';
import test from 'node:test';
import { readRepoFile } from './support/repoSource.mjs';
import { COMMAND_NAMES, COMMAND_WINDOWS } from '../dist-tests/ipc/bindings.js';

const exists = (relative) => existsSync(new URL(`../${relative}`, import.meta.url));
const files = (relative, extension) => {
  const root = new URL(`../${relative}`, import.meta.url);
  if (!existsSync(root)) return [];
  const out = [];
  const walk = (url, prefix) => {
    for (const name of readdirSync(url)) {
      const child = new URL(`${name}`, url.href.endsWith('/') ? url : `${url.href}/`);
      const path = `${prefix}/${name}`;
      if (statSync(child).isDirectory()) walk(child, path);
      else if (name.endsWith(extension)) out.push(path);
    }
  };
  walk(root, relative.replace(/\/$/, ''));
  return out;
};

test('the weather and carousel modules and the new surfaces exist', () => {
  for (const file of [
    'src/features/island/weatherModel.ts',
    'src/features/island/carousel.ts',
    'src/components/IslandPanelSurface.svelte',
    'src-tauri/src/weather.rs'
  ]) assert.ok(exists(file), file);
  assert.ok(files('src/components/island', '.svelte').length >= 2, 'the carousel and the weather tab live under src/components/island');
});

test('the three weather commands are generated for the island-panel window only', () => {
  for (const [key, name] of [['weatherSearchCities', 'weather_search_cities'], ['weatherForecast', 'weather_forecast'], ['saveWeatherState', 'save_weather_state']]) {
    assert.equal(COMMAND_NAMES[key], name);
    assert.deepEqual([...COMMAND_WINDOWS[name]], ['island-panel']);
  }
});

test('the island panel never gets the generic UI-state writer', () => {
  assert.ok(!COMMAND_WINDOWS.save_ui_state.includes('island-panel'));
});

test('the commands.json notes document the privacy and failure rules', () => {
  const parsed = JSON.parse(readRepoFile('src-tauri/ipc/commands.json'));
  const list = Array.isArray(parsed) ? parsed : parsed.commands;
  for (const name of ['weather_search_cities', 'weather_forecast', 'save_weather_state']) {
    const entry = list.find((command) => command.name === name);
    assert.ok(entry, name);
    assert.ok(typeof entry.note === 'string' && entry.note.length > 20, `${name} carries a note`);
    assert.deepEqual(entry.windows, ['island-panel']);
    assert.equal(entry.thread, 'async');
  }
});
