import assert from 'node:assert/strict';
import { mkdirSync } from 'node:fs';
import test from 'node:test';
import { resultsPath } from '../support/browser.mjs';
import { useBrowser, withFixture } from '../support/harness.mjs';
import { GL_ARGS, MAP, cspViolations, frameCalls, glyphUrls, matchesGrammar, resources, trackCsp, waitMapReady, webglAvailable } from '../support/radarMap.mjs';

// Weather radar card in real Chromium (RED until the MapLibre vector radar exists): the PRODUCTION IslandPanelSurface behind the
// real transport and the packaged app's CSP (fixture tests/browser/island-panel/main.ts fakes `weather_radar_frames` and
// `weather_map_resource { url }`; ?radar=ok|offline|error|slow|none|notiles). Software WebGL (GL_ARGS) renders the map.
// Contract (behavioural, never pixel-exact):
//   * wide (>= 678 content px) and xwide (>= 1038): a radar card `[data-testid="weather-radar"]` (region named "Radar") is visible
//     by default and fills spare column space; compact / medium: a "Radar" tab in the Graph metric tablist swaps the graph for it.
//   * card content: ONE map canvas inside `[data-testid="weather-radar-map"]` (no tile <img> markup), a location marker
//     (`.weather-radar-marker`), a frame label (`weather-radar-time`), Play / Pause, the attribution text; loading and "Radar unavailable".
//   * the frame list is requested once per open, only while the Weather tab shows the radar; every map request is a `jsmap://` url
//     of the closed grammar; no CSP violation; the loop never autoplays (default paused on the newest frame, any motion preference, not persisted across reopen); nothing overflows.
useBrowser({ args: GL_ARGS });

const PANEL = 'island-panel';
const WEATHER = '?cities=seattle,tokyo,london&tab=weather';
const viewportOf = (width, height, extra = {}) => ({ contextOptions: { viewport: { width, height }, ...extra } });
const shot = async (page, name) => {
  mkdirSync(resultsPath('island-weather-radar'), { recursive: true });
  await page.screenshot({ path: resultsPath('island-weather-radar', `${name}.png`) });
};
const radar = (page) => page.getByTestId('weather-radar');
const calls = (page) => page.evaluate(() => window.fixture.calls('weather_radar_frames'));
const metricTab = (page, name) => page.getByRole('tablist', { name: 'Graph metric' }).getByRole('tab', { name });
const playButton = (page) => radar(page).getByRole('button', { name: /^(Play|Pause)/ });

async function open(page, base, query = WEATHER) {
  await trackCsp(page);
  await page.exposeFunction('__rustResize', (width, height) => page.setViewportSize({ width, height }));
  await page.goto(`${base}${query}`);
  await page.waitForFunction(() => document.documentElement.dataset.ready === 'true');
  await page.getByTestId('weather-temp').waitFor();
}
async function setWindow(page, width, height, tier) {
  await page.setViewportSize({ width, height });
  await page.waitForFunction((expected) => document.getElementById('island-panel')?.dataset.panelTier === expected, tier);
  await page.waitForFunction(() => document.getAnimations().every((animation) => animation.playState !== 'running'));
}
const fits = (page) => page.evaluate(() => {
  const root = document.documentElement;
  const card = document.querySelector('[data-testid="weather-radar"]');
  const r = card?.getBoundingClientRect();
  return {
    overflow: root.scrollWidth > root.clientWidth + 1 || root.scrollHeight > root.clientHeight + 1,
    inside: r ? r.left >= -0.5 && r.top >= -0.5 && r.right <= window.innerWidth + 0.5 && r.bottom <= window.innerHeight + 0.5 : false,
    size: r ? [Math.round(r.width), Math.round(r.height)] : null,
    images: document.querySelectorAll('[data-testid="weather-radar"] img').length
  };
});

const ATTRIBUTION = '© OpenFreeMap © OpenMapTiles © OpenStreetMap contributors · Radar: RainViewer';
const flat = (text) => text.replace(/\s+/g, ' ').trim();
const ready = async (page) => { await radar(page).waitFor({ timeout: 5000 }); await waitMapReady(page); };

for (const [w, h, tier] of [[760, 900, 'wide'], [1000, 1100, 'wide'], [1400, 1000, 'xwide'], [1600, 1200, 'xwide']]) {
  test(`radar ${w}x${h} (${tier}): the card is visible by default with one map canvas, a marker, a frame label, Play/Pause and the attribution`, async () => {
    await withFixture(PANEL, `radar-${w}x${h}`, viewportOf(w, h), async ({ page, base }) => {
      await open(page, base);
      await setWindow(page, w, h, tier);
      assert.equal(await webglAvailable(page), true, 'the harness provides WebGL2 (software)');
      await ready(page);
      assert.equal(await page.getByRole('region', { name: 'Radar' }).count(), 1, 'a region named Radar');
      assert.equal(await page.locator(`${MAP} canvas`).count(), 1, 'exactly one map canvas');
      assert.equal(await page.locator('[data-testid="weather-radar"] img').count(), 0, 'no tile <img> markup: the raster map is gone');
      assert.equal(await page.getByTestId('weather-radar-tile').count(), 0);
      const marker = page.locator(`${MAP} .weather-radar-marker`);
      assert.equal(await marker.count(), 1);
      assert.equal(await marker.getAttribute('aria-hidden'), 'true');
      assert.ok(await marker.isVisible(), 'the city marker is visible');
      assert.ok((await page.getByTestId('weather-radar-time').innerText()).trim().length > 0, 'a frame label');
      assert.ok(await playButton(page).isVisible(), 'Play / Pause');
      // The credit lives behind a round "Map credits" button (hidden until hovered, focused or clicked; Escape closes it, not the panel).
      const credits = radar(page).getByRole('button', { name: 'Map credits' });
      assert.equal(await credits.getAttribute('aria-expanded'), 'false');
      assert.equal(await page.getByTestId('weather-radar-credit').isHidden(), true, 'the credit is hidden by default');
      await credits.click();
      assert.equal(await credits.getAttribute('aria-expanded'), 'true');
      assert.equal(flat(await page.getByTestId('weather-radar-credit').innerText()), ATTRIBUTION, `the attribution reads exactly "${ATTRIBUTION}"`);
      assert.doesNotMatch(await radar(page).innerText(), /CARTO/i);
      await page.keyboard.press('Escape');
      await page.getByTestId('weather-radar-credit').waitFor({ state: 'hidden' });
      assert.equal(await credits.getAttribute('aria-expanded'), 'false');
      assert.ok(await page.getByRole('dialog', { name: 'Island hub' }).isVisible(), 'Escape closed the credit, not the panel');
      const m = await fits(page);
      assert.equal(m.overflow, false, 'no scrolling');
      assert.equal(m.inside, true, 'the card lies inside the window');
      assert.equal(m.images, 0);
      assert.ok(m.size[0] >= 150 && m.size[1] >= 150, `the card is a usable size (${m.size})`);
      assert.equal((await calls(page)).length, 1, 'the frame list is requested once');
      assert.deepEqual((await calls(page))[0].args, {}, 'weather_radar_frames takes no arguments (the view is client-side now)');
      assert.deepEqual(await cspViolations(page), [], 'the packaged CSP is never violated (worker, tiles, glyphs all go through IPC)');
      await shot(page, `radar-${w}x${h}`);
    });
  });
}

test('radar: every map request is a jsmap:// url of the closed grammar, the planet TileJSON first, and nothing else reaches the network', async () => {
  await withFixture(PANEL, 'radar-urls', viewportOf(1400, 1000), async ({ page, base }) => {
    const external = [];
    page.on('request', (request) => { if (!/^(http:\/\/(127\.0\.0\.1|localhost)|data:|blob:|ws:)/.test(request.url())) external.push(request.url()); });
    await open(page, base);
    await setWindow(page, 1400, 1000, 'xwide');
    await ready(page);
    await page.waitForFunction(() => window.fixture.calls('weather_map_resource').some((call) => /^jsmap:\/\/rv\//.test(call.args.url)), null, { timeout: 15000 });
    const urls = await resources(page);
    assert.ok(urls.length > 0);
    assert.equal(urls[0], 'jsmap://ofm/planet', 'the TileJSON is the first request');
    for (const url of urls) assert.ok(matchesGrammar(url), `url outside the grammar: ${url}`);
    assert.ok(urls.some((url) => /\.pbf$/.test(url) && url.includes('/planet/')), 'vector tiles requested');
    assert.ok(urls.some((url) => url.startsWith('jsmap://rv/')), 'radar tiles requested');
    // MapLibre fills {fontstack} with a raw replace ("Noto Sans Regular"); the handler must percent-encode it before IPC, and the
    // fixture (like Rust) rejects a literal space, so a glyph request that went out wrongly shows up as a failed call.
    await page.waitForFunction(() => window.fixture.calls('weather_map_resource').some((call) => call.args.url.startsWith('jsmap://ofm/fonts/')), null, { timeout: 15000 });
    const glyphs = await glyphUrls(page);
    assert.ok(glyphs.length > 0, 'at least one glyph range was requested (the place label needs Latin glyphs)');
    for (const url of glyphs) assert.match(url, /^jsmap:\/\/ofm\/fonts\/Noto%20Sans%20(Regular|Bold)\/\d+-\d+\.pbf$/, `glyph url must use %20: ${url}`);
    assert.deepEqual(external, [], 'no direct http(s) request to any tile host');
  });
});

test('radar: forced colors keep the map and its controls usable (no tile filters exist any more)', async () => {
  await withFixture(PANEL, 'radar-forced', viewportOf(1400, 1000, { forcedColors: 'active' }), async ({ page, base }) => {
    await open(page, base);
    await setWindow(page, 1400, 1000, 'xwide');
    await ready(page);
    assert.ok(await playButton(page).isVisible());
    assert.ok(await page.locator(`${MAP} canvas`).isVisible());
    assert.ok(await radar(page).getByRole('button', { name: 'Zoom in' }).isVisible());
  });
});

const label = (button) => button.getAttribute('aria-label');
const timeText = async (page) => (await page.getByTestId('weather-radar-time').innerText()).trim();
const settleFor = (page, ms) => page.evaluate((delay) => new Promise((resolve) => setTimeout(resolve, delay)), ms);

for (const [name, extra] of [['default motion', {}], ['prefers-reduced-motion', { reducedMotion: 'reduce' }]]) {
  test(`radar (${name}): opens paused on the newest frame, never advances on its own, Play starts the loop, Pause stops it`, async () => {
    await withFixture(PANEL, `radar-paused-${name.replace(/\W/g, '')}`, viewportOf(1400, 1000, extra), async ({ page, base }) => {
      await open(page, base);
      await setWindow(page, 1400, 1000, 'xwide');
      await ready(page);
      const button = playButton(page);
      assert.match(await label(button) ?? '', /^Play radar loop/, 'default state offers Play');
      const newest = await timeText(page);
      await settleFor(page, 2500);
      assert.equal(await timeText(page), newest, 'the shown frame stays the newest and does not advance while paused');
      assert.match(await label(button) ?? '', /^Play radar loop/);
      await button.click();
      assert.match(await label(button) ?? '', /^Pause/);
      await page.waitForFunction((before) => document.querySelector('[data-testid="weather-radar-time"]')?.textContent?.trim() !== before, newest, { timeout: 15000 });
      await button.click();
      assert.match(await label(button) ?? '', /^Play radar loop/);
      const stopped = await timeText(page);
      await settleFor(page, 2500);
      assert.equal(await timeText(page), stopped, 'Pause stops the loop');
    });
  });
}

test('radar: the played state is not persisted; leaving the radar (Media tab) and returning reads Play again, paused', async () => {
  await withFixture(PANEL, 'radar-play-not-persisted', viewportOf(1400, 1000), async ({ page, base }) => {
    await open(page, base);
    await setWindow(page, 1400, 1000, 'xwide');
    await ready(page);
    await playButton(page).click();
    assert.match(await label(playButton(page)) ?? '', /^Pause/);
    await page.getByRole('tablist', { name: 'Panel' }).getByRole('tab', { name: /Media/ }).click();
    await radar(page).waitFor({ state: 'detached' });
    await page.getByRole('tablist', { name: 'Panel' }).getByRole('tab', { name: /Weather/ }).click();
    await ready(page);
    assert.match(await label(playButton(page)) ?? '', /^Play radar loop/, 'reopened radar is paused again');
    const newest = await timeText(page);
    await settleFor(page, 2500);
    assert.equal(await timeText(page), newest, 'and does not advance');
  });
});

test('radar: pressing Play, closing the panel and reopening it reads Play again, paused, and does not advance', async () => {
  await withFixture(PANEL, 'radar-close-reopen', viewportOf(1400, 1000), async ({ page, base }) => {
    await open(page, base);
    await setWindow(page, 1400, 1000, 'xwide');
    await ready(page);
    await playButton(page).click();
    assert.match(await label(playButton(page)) ?? '', /^Pause/);
    await page.evaluate(() => window.fixture.closed());
    await page.waitForFunction(() => document.querySelectorAll('canvas.maplibregl-canvas').length === 0, null, { timeout: 5000 });
    await page.evaluate(() => window.fixture.open());
    await ready(page);
    assert.match(await label(playButton(page)) ?? '', /^Play radar loop/, 'reopened radar is paused again');
    const newest = await timeText(page);
    await settleFor(page, 2500);
    assert.equal(await timeText(page), newest, 'and does not advance');
    const ids = new Set((await page.evaluate(() => window.fixture.calls('weather_map_resource').map((c) => c.args.url))).map((u) => /^jsmap:\/\/rv\/([0-9a-f]+)\//.exec(u)?.[1]).filter(Boolean));
    assert.ok(ids.size >= 1);
  });
});

test('radar: loading shows a status while the frame list is pending, then the map', async () => {
  await withFixture(PANEL, 'radar-slow', viewportOf(1400, 1000), async ({ page, base }) => {
    await open(page, base, `${WEATHER}&radar=slow`);
    await setWindow(page, 1400, 1000, 'xwide');
    await radar(page).waitFor();
    assert.ok(await radar(page).getByRole('status').filter({ hasText: /Loading radar/i }).count() >= 1, 'a Loading radar status');
    await waitMapReady(page);
    await radar(page).getByText(/Loading radar/i).waitFor({ state: 'detached', timeout: 8000 });
    assert.ok(await playButton(page).isVisible());
  });
});

for (const mode of ['offline', 'error']) {
  test(`radar: a failed frame request (${mode}) reads "Radar unavailable" inside the card and leaves the forecast intact`, async () => {
    await withFixture(PANEL, `radar-${mode}`, viewportOf(1400, 1000), async ({ page, base }) => {
      await open(page, base, `${WEATHER}&radar=${mode}`);
      await setWindow(page, 1400, 1000, 'xwide');
      await radar(page).getByRole('status').filter({ hasText: 'Radar unavailable' }).waitFor({ timeout: 5000 });
      assert.equal(await page.locator(`${MAP} canvas`).count(), 0, 'no map canvas on failure');
      assert.ok(await page.getByTestId('weather-temp').isVisible(), 'the forecast is untouched');
      assert.equal(await page.getByTestId('weather-error').count(), 0, 'the forecast error banner is not used');
      assert.equal((await fits(page)).overflow, false);
    });
  });
}

test('radar: radar tiles that all fail still render the base map without throwing; no frames reads "No radar data right now"', async () => {
  await withFixture(PANEL, 'radar-notiles', viewportOf(1400, 1000), async ({ page, base }) => {
    await open(page, base, `${WEATHER}&radar=notiles`);
    await setWindow(page, 1400, 1000, 'xwide');
    await ready(page);
    await page.waitForFunction(() => window.fixture.calls('weather_map_resource').some((call) => /^jsmap:\/\/rv\//.test(call.args.url)), null, { timeout: 15000 });
    assert.ok(await page.locator(`${MAP} canvas`).isVisible(), 'the base map stays');
    assert.equal(await radar(page).getByText('Radar unavailable').count(), 0, 'failed radar tiles are not a card-level failure');
    // page errors (uncaught) fail the fixture automatically (harness failOnPageError).
  });
  await withFixture(PANEL, 'radar-none', viewportOf(1400, 1000), async ({ page, base }) => {
    await open(page, base, `${WEATHER}&radar=none`);
    await setWindow(page, 1400, 1000, 'xwide');
    await waitMapReady(page);
    await radar(page).getByRole('status').filter({ hasText: 'No radar data right now' }).waitFor({ timeout: 5000 });
  });
});

for (const [w, h, tier] of [[380, 600, 'compact'], [560, 700, 'medium']]) {
  test(`radar ${w}x${h} (${tier}): not shown or requested until the Radar tab is chosen; it swaps the graph and Graph returns`, async () => {
    await withFixture(PANEL, `radar-tab-${tier}`, viewportOf(w, h), async ({ page, base }) => {
      await open(page, base);
      await setWindow(page, w, h, tier);
      assert.equal(await radar(page).count(), 0, 'no radar card by default');
      assert.equal((await calls(page)).length, 0, 'frames not requested while hidden');
      assert.equal((await resources(page)).length, 0, 'no map resource requested while hidden');
      assert.equal(await page.locator('canvas.maplibregl-canvas').count(), 0, 'no map canvas while hidden');
      await metricTab(page, /Radar/).click();
      await ready(page);
      const mapBox = await page.getByTestId('weather-radar-map').boundingBox();
      assert.ok(mapBox && mapBox.height >= 100 && mapBox.width >= 300, `the radar map is drawn (not 0 px tall) at ${w}x${h}: ${JSON.stringify(mapBox)}`);
      const canvasBox = await page.locator(`${MAP} canvas`).boundingBox();
      assert.ok(canvasBox && canvasBox.height >= 100 && canvasBox.width >= 300, `the canvas fills the map: ${JSON.stringify(canvasBox)}`);
      assert.equal(await metricTab(page, /Radar/).getAttribute('aria-selected'), 'true');
      assert.equal(await page.locator('[aria-roledescription="interactive chart"]').count(), 0, 'the graph is swapped out');
      assert.equal((await calls(page)).length, 1, 'frames requested once');
      const m = await fits(page);
      assert.deepEqual([m.overflow, m.inside], [false, true]);
      assert.ok(await playButton(page).isVisible());
      await metricTab(page, 'Temperature').click();
      await page.locator('[aria-roledescription="interactive chart"]').waitFor();
      assert.equal(await radar(page).count(), 0, 'the card is gone again');
      assert.equal(await page.locator('canvas.maplibregl-canvas').count(), 0, 'leaving the tab destroys the map');
      await shot(page, `radar-tab-${tier}`);
    });
  });
}

test('radar: it is not requested on the Media tab, and is requested once the Weather tab is shown', async () => {
  await withFixture(PANEL, 'radar-media-first', viewportOf(1400, 1000), async ({ page, base }) => {
    await page.exposeFunction('__rustResize', (width, height) => page.setViewportSize({ width, height }));
    await page.goto(`${base}?cities=seattle,tokyo,london&tab=media`);
    await page.waitForFunction(() => document.documentElement.dataset.ready === 'true');
    await setWindow(page, 1400, 1000, 'xwide');
    await page.evaluate(() => new Promise((resolve) => setTimeout(resolve, 400)));
    assert.equal((await calls(page)).length, 0, 'no frame request while the Media tab is showing');
    assert.equal((await resources(page)).length, 0, 'no map resource while the Media tab is showing');
    await page.getByRole('tablist', { name: 'Panel' }).getByRole('tab', { name: /Weather/ }).click();
    await ready(page);
    assert.equal((await calls(page)).length, 1);
    assert.equal(await frameCalls(page), 1);
  });
});
