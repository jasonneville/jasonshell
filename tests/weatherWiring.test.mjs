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

test('the weather and radar-map commands are generated for the island-panel window only', () => {
  for (const [key, name] of [['weatherSearchCities', 'weather_search_cities'], ['weatherForecast', 'weather_forecast'], ['saveWeatherState', 'save_weather_state'], ['weatherRadarFrames', 'weather_radar_frames'], ['weatherMapResource', 'weather_map_resource']]) {
    assert.equal(COMMAND_NAMES[key], name);
    assert.deepEqual([...COMMAND_WINDOWS[name]], ['island-panel']);
  }
});

test('the radar commands are never generated for the top bar or any other window, and weather_radar is gone', () => {
  for (const name of ['weather_radar_frames', 'weather_map_resource']) {
    assert.deepEqual([...COMMAND_WINDOWS[name]], ['island-panel']);
    assert.ok(!COMMAND_WINDOWS[name].includes('top-bar'));
  }
  assert.equal(COMMAND_NAMES.weatherRadar, undefined);
  assert.equal(COMMAND_WINDOWS.weather_radar, undefined);
});

test('the Tauri CSP allows no remote https origin: map traffic goes through the jsmap:// Rust proxy', () => {
  const csp = JSON.parse(readRepoFile('src-tauri/tauri.conf.json')).app.security;
  for (const key of ['csp', 'devCsp']) {
    assert.ok(typeof csp[key] === 'string', key);
    assert.ok(!csp[key].includes('https:'), `${key} has no https: host: ${csp[key]}`);
    assert.ok(!/openfreemap|rainviewer|openstreetmap/i.test(csp[key]), `${key} names no tile host`);
  }
});

test('weather_map_resource is the raw-bytes command and weather_radar_frames is typed JSON', () => {
  const list = commands();
  assert.ok(typeof list.find((c) => c.name === 'weather_map_resource').raw_response === 'string');
  assert.equal(list.find((c) => c.name === 'weather_radar_frames').raw_response, undefined);
});

test('the island panel never gets the generic UI-state writer', () => {
  assert.ok(!COMMAND_WINDOWS.save_ui_state.includes('island-panel'));
});

const commands = () => {
  const parsed = JSON.parse(readRepoFile('src-tauri/ipc/commands.json'));
  return Array.isArray(parsed) ? parsed : parsed.commands;
};

test('the commands.json notes document the privacy and failure rules', () => {
  assert.ok(!commands().some((c) => c.name === 'weather_radar'), 'weather_radar is removed');
  const list = commands();
  for (const name of ['weather_search_cities', 'weather_forecast', 'save_weather_state', 'weather_radar_frames', 'weather_map_resource']) {
    const entry = list.find((command) => command.name === name);
    assert.ok(entry, name);
    assert.ok(typeof entry.note === 'string' && entry.note.length > 20, `${name} carries a note`);
    assert.deepEqual(entry.windows, ['island-panel']);
    assert.equal(entry.thread, 'async');
  }
});
