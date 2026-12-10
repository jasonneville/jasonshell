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
  ...walk(join(root, 'src/features/island'), '.ts'),
  join(root, 'src/lib/islandPanel.ts'),
  join(root, 'src/lib/panelGeometryIpc.ts')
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
    [/localStorage/, 'panel-owned storage'],
    [/startResizeDragging/, 'the OS resize border (the panel moves and resizes through set_panel_geometry)']
  ])('no island source contains %s (%s)', (pattern) => {
    for (const file of sources) expect(strip(readFileSync(file, 'utf8')), file).not.toMatch(pattern);
  });

  // Plan 8.1: article blocks and feed text render from typed data only. No News component (or the News tab) may render HTML.
  it('News components render no HTML from data: no {@html and no innerHTML in News*.svelte or IslandNewsTab.svelte', () => {
    const news = walk(join(root, 'src/components/island'), '.svelte').filter((file) => /[\\/](?:News[^\\/]*|IslandNewsTab)\.svelte$/.test(file));
    const names = news.map((file) => file.replace(/\\/g, '/').split('/').pop());
    for (const name of ['IslandNewsTab.svelte', 'NewsStoryRow.svelte', 'NewsClusterCard.svelte', 'NewsStoryMenu.svelte', 'NewsFullCoverage.svelte', 'NewsFollowing.svelte', 'NewsReader.svelte', 'NewsReaderTextMenu.svelte']) {
      expect(names, name).toContain(name);
    }
    for (const file of news) {
      const text = readFileSync(file, 'utf8');
      expect(text, file).not.toMatch(/\{@html/);
      expect(text, file).not.toMatch(/innerHTML|outerHTML|insertAdjacentHTML/);
    }
    for (const file of ['newsController.svelte.ts', 'newsView.ts', 'newsKeys.ts'].map((name) => join(root, 'src/components/island', name)).filter(existsSync)) {
      expect(readFileSync(file, 'utf8'), file).not.toMatch(/innerHTML|outerHTML|insertAdjacentHTML/);
    }
  });

  it('news work goes through the dedicated news commands and images arrive as bytes (news_image), never as URLs', () => {
    const text = sources.map((file) => readFileSync(file, 'utf8')).join('\n');
    for (const name of ['newsFeed', 'newsArticle', 'newsOpenOriginal', 'newsCopyLink', 'saveNewsState']) expect(text, name).toMatch(new RegExp(`IPC_COMMANDS\\.${name}\\b`));
    expect(text).toMatch(/newsImage\(/);
    expect(text).toMatch(/URL\.createObjectURL/);
  });

  it('weather work goes through the three dedicated commands', () => {
    const text = sources.map((file) => readFileSync(file, 'utf8')).join('\n');
    expect(text).toMatch(/saveWeatherState/);
    expect(text).toMatch(/weatherSearchCities/);
    expect(text).toMatch(/weatherForecast/);
  });

  it('scans the layout seams: panelLayout.ts, weatherMetrics.ts, weatherChart.ts and the shared geometry IPC wrapper', () => {
    const names = sources.map((file) => file.replace(/\\/g, '/').split('/').pop());
    for (const name of ['panelLayout.ts', 'weatherMetrics.ts', 'weatherChart.ts', 'panelGeometryIpc.ts']) expect(names, name).toContain(name);
  });

  it('the panel moves and resizes through the shared set_panel_geometry command only (resize_island_panel and its wrapper are gone)', () => {
    const lib = join(root, 'src/lib/panelGeometryIpc.ts');
    expect(existsSync(lib), 'src/lib/panelGeometryIpc.ts').toBe(true);
    expect(strip(readFileSync(lib, 'utf8'))).toMatch(/setPanelGeometry/);
    for (const file of sources) expect(strip(readFileSync(file, 'utf8')), file).not.toMatch(/resizeIslandPanel|resize_island_panel/);
    expect(existsSync(join(root, 'src/components/island/panelResizeController.svelte.ts')), 'the island grip controller is replaced').toBe(false);
  });
});

// The layout tiers are decided twice: in TypeScript (panelLayout, for the day rows, tiles and graph box) and in CSS (@container
// rules for everything that is only styling). Both must use the same two thresholds, in content-box px.
describe('container query thresholds match the TypeScript tiers', () => {
  const layout = join(root, 'src/features/island/panelLayout.ts');
  const styled = [join(root, 'src/components/IslandPanelSurface.svelte'), ...walk(join(root, 'src/components/island'), '.svelte')].filter(existsSync);
  const constant = (name: string) => {
    const match = readFileSync(layout, 'utf8').match(new RegExp(`export\\s+const\\s+${name}\\s*(?::\\s*number\\s*)?=\\s*(\\d+)`));
    return match ? Number(match[1]) : null;
  };
  const queries = () => styled.flatMap((file) => [...readFileSync(file, 'utf8').matchAll(/@container\b([^{]*)\{/g)].map((match) => ({ file, condition: match[1] })));

  it('panelLayout.ts exports TIER_MEDIUM_MIN 518, TIER_WIDE_MIN 678 and TIER_XWIDE_MIN 1038', () => {
    expect(existsSync(layout), 'src/features/island/panelLayout.ts').toBe(true);
    expect(constant('TIER_MEDIUM_MIN')).toBe(518);
    expect(constant('TIER_WIDE_MIN')).toBe(678);
    expect(constant('TIER_XWIDE_MIN')).toBe(1038);
    expect(constant('PANEL_MAX_WIDTH')).toBe(1600);
    expect(constant('PANEL_MAX_HEIGHT')).toBe(1200);
  });

  it('declares the island container (container-type size) on the panel root', () => {
    const text = styled.map((file) => readFileSync(file, 'utf8')).join('\n');
    expect(text).toMatch(/container:\s*island\s*\/\s*size|container-name:\s*island[\s\S]{0,80}container-type:\s*size|container-type:\s*size[\s\S]{0,80}container-name:\s*island/);
  });

  it('every @container query is on the island container and uses only 518 / 678 / 1038 (or 517 / 677 / 1037 for max-width ranges)', () => {
    const found = queries();
    expect(found.length, 'the CSS has container queries').toBeGreaterThan(0);
    const numbers = new Set<number>();
    for (const { file, condition } of found) {
      expect(condition, file).toMatch(/\bisland\b/);
      for (const match of condition.matchAll(/(\d+(?:\.\d+)?)px/g)) numbers.add(Number(match[1]));
    }
    expect([...numbers].every((value) => [517, 518, 677, 678, 1037, 1038].includes(value)), `thresholds used: ${[...numbers].join(', ')}`).toBe(true);
    expect(numbers.has(678), 'a 678 query').toBe(true);
    expect(numbers.has(1038), 'a 1038 (xwide, three-column) query').toBe(true);
  });

  // Plan 2.4: the News tab uses the same three content-box thresholds. Home is one column below 678, two from 678 (wide) and
  // three from 1038 (xwide), with sticky column labels; the side padding grows at 518 (medium).
  it('the News tab has a rule at each tier (518 / 678 / 1038) and its Home grid has two then three columns', () => {
    const tab = readFileSync(join(root, 'src/components/island/IslandNewsTab.svelte'), 'utf8');
    for (const width of [constant('TIER_MEDIUM_MIN'), constant('TIER_WIDE_MIN'), constant('TIER_XWIDE_MIN')]) {
      expect(tab, `${width}px`).toContain(`@container island (min-width: ${width}px)`);
    }
    expect(tab).toMatch(/@container island \(min-width: 678px\)[\s\S]*?\.news-cols \{[\s\S]*?grid-template-columns: minmax\(0, 1\.2fr\) minmax\(0, 1fr\)/);
    expect(tab).toMatch(/@container island \(min-width: 1038px\)[\s\S]*?\.news-cols \{[\s\S]*?grid-template-columns: minmax\(0, 1\.25fr\) minmax\(0, 1fr\) minmax\(0, 1fr\)/);
    expect(tab).toMatch(/position: sticky/);
    const news = queries().filter(({ file }) => /[\\/](?:News[^\\/]*|IslandNewsTab)\.svelte$/.test(file));
    expect(news.length).toBeGreaterThanOrEqual(3);
  });

  it('no media or viewport query decides the tier (the window is not the container)', () => {
    for (const file of styled) {
      const text = strip(readFileSync(file, 'utf8'));
      expect(text, file).not.toMatch(/@media[^{]*\((?:min|max)-(?:width|height)\s*:/);
    }
  });
});
