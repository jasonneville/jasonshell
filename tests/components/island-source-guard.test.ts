import { existsSync, readFileSync, readdirSync } from 'node:fs';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';

// Source guard for the island renderer: all network access stays in Rust (Open-Meteo is fetched by weather.rs), the panel has no
// geolocation, no panel-owned storage and no generic UI-state writer (island-panel has no `save_ui_state` grant).
const root = join(__dirname, '..', '..');
const walk = (dir: string, extension: string): string[] => (existsSync(dir)
  ? readdirSync(dir, { withFileTypes: true }).flatMap((entry) => (entry.isDirectory() ? walk(join(dir, entry.name), extension) : entry.name.endsWith(extension) ? [join(dir, entry.name)] : []))
  : []);
const sources = [
  join(root, 'src/components/IslandPanelSurface.svelte'),
  ...walk(join(root, 'src/components/island'), '.svelte'),
  ...walk(join(root, 'src/components/island'), '.ts'),
  ...walk(join(root, 'src/features/island'), '.ts')
].filter(existsSync);
const strip = (text: string) => text.replace(/\/\*[\s\S]*?\*\//g, '').replace(/^\s*\/\/.*$/gm, '').replace(/<!--[\s\S]*?-->/g, '');

describe('island renderer source guard', () => {
  it('scans the surface, the island components and the island features', () => {
    expect(sources.length).toBeGreaterThanOrEqual(4);
  });

  it.each([
    [/\bfetch\s*\(/, 'fetch('],
    [/XMLHttpRequest/, 'XMLHttpRequest'],
    [/\bWebSocket\b/, 'WebSocket'],
    [/\bEventSource\b/, 'EventSource'],
    [/sendBeacon/, 'sendBeacon'],
    [/open-meteo/i, 'open-meteo'],
    [/geolocation/i, 'geolocation'],
    [/https?:\/\/(?!icon\.localhost)/, 'a remote URL'],
    [/from\s+['"]@tauri-apps\/api\/core['"]/, 'a direct @tauri-apps/api/core import'],
    [/saveUiState|save_ui_state|uiState\(\)\.save\(/, 'the generic UI-state writer'],
    [/localStorage/, 'panel-owned storage']
  ])('no island source contains %s (%s)', (pattern) => {
    for (const file of sources) expect(strip(readFileSync(file, 'utf8')), file).not.toMatch(pattern);
  });

  it('weather work goes through the three dedicated commands', () => {
    const text = sources.map((file) => readFileSync(file, 'utf8')).join('\n');
    expect(text).toMatch(/saveWeatherState/);
    expect(text).toMatch(/weatherSearchCities/);
    expect(text).toMatch(/weatherForecast/);
  });
});
