import assert from 'node:assert/strict';
import test from 'node:test';
import { useBrowser, withFixture } from '../support/harness.mjs';
import {
  GL_ARGS, MAP, WEATHER, labelPixels, magentaPixels, map, pollUntil, radarTiles, resources, trackCsp, cspViolations,
  vectorTiles, waitMapReady, waitZoom, webglAvailable, zoomOf
} from '../support/radarMap.mjs';

// Radar map interaction in real Chromium (RED until MapLibre GL JS + OpenFreeMap vector tiles replace the raster map). Fixture
// tests/browser/island-panel/main.ts answers `weather_map_resource { url }` for every `jsmap://` request and records it.
//   * wrapper `[data-testid="weather-radar-map"]` is the ONLY tab stop: role application, aria-roledescription "map", tabindex 0,
//     data-no-drag; the canvas inside is tabindex -1 and aria-hidden. It carries `data-zoom` (rounded, 4..11, home 7) and
//     `data-language` (the OpenMapTiles name:<lang> the labels use: ja | de | en | zh-Hant | ...).
//   * drag / wheel / buttons / keys (arrows pan 64 px, + / - zoom, 0 or Home recentres) work; Zoom in / Zoom out disable at 11 / 4,
//     Recenter at home; the carousel and the panel never move; Escape is not swallowed.
//   * radar frames are raster layers over the greyscale base, tiles capped at z7 even at max zoom; closing the panel destroys the
//     map (no canvas, no further requests); reopening builds a fresh map. No WebGL -> "Radar unavailable".
useBrowser({ args: GL_ARGS });

const PANEL = 'island-panel';
const radar = (page) => page.getByTestId('weather-radar');
const viewport = (width, height, extra = {}) => ({ contextOptions: { viewport: { width, height }, ...extra } });
const settle = (page, ms) => page.evaluate((delay) => new Promise((resolve) => setTimeout(resolve, delay)), ms);
const geometryCalls = (page) => page.evaluate(() => window.fixture.calls('set_panel_geometry').length);
const marker = (page) => page.locator(`${MAP} .weather-radar-marker`);
const markerX = async (page) => (await marker(page).boundingBox()).x;
const button = (page, name) => radar(page).getByRole('button', { name });

async function ready(page, base, query = WEATHER, size = [1400, 1000], tier = 'xwide') {
  await trackCsp(page);
  await page.exposeFunction('__rustResize', (width, height) => page.setViewportSize({ width, height }));
  await page.goto(`${base}${query}`);
  await page.waitForFunction(() => document.documentElement.dataset.ready === 'true');
  await page.getByTestId('weather-temp').waitFor();
  await page.setViewportSize({ width: size[0], height: size[1] });
  await page.waitForFunction((expected) => document.getElementById('island-panel')?.dataset.panelTier === expected, tier);
  await map(page).waitFor({ timeout: 8000 });
  await waitMapReady(page);
}
/** Press at the map centre and move by dx / dy; returns after the pointer moved (button still down). */
async function dragBy(page, dx, dy = 0) {
  const box = await map(page).boundingBox();
  const x = box.x + box.width / 2;
  const y = box.y + box.height / 2;
  await page.mouse.move(x, y);
  await page.mouse.down();
  await page.mouse.move(x + dx, y + dy, { steps: 12 });
}

test('map: WebGL2 is available and the wrapper is the single focusable "map" application at zoom 7 with the city marker', async () => {
  await withFixture(PANEL, 'map-a11y', viewport(1400, 1000), async ({ page, base }) => {
    await ready(page, base);
    assert.equal(await webglAvailable(page), true, 'software WebGL2 is available in the harness');
    const wrapper = map(page);
    assert.equal(await wrapper.getAttribute('tabindex'), '0');
    assert.equal(await wrapper.getAttribute('role'), 'application');
    assert.equal(await wrapper.getAttribute('aria-roledescription'), 'map');
    assert.match((await wrapper.getAttribute('aria-label')) ?? '', /Radar map/);
    assert.notEqual(await wrapper.getAttribute('data-no-drag'), null, 'the panel drag handler ignores the map');
    assert.equal(await wrapper.getAttribute('data-zoom'), '7', 'home zoom is 7');
    const canvas = page.locator(`${MAP} canvas`);
    assert.equal(await canvas.count(), 1);
    assert.equal(await canvas.getAttribute('tabindex'), '-1', 'the canvas is not a tab stop');
    assert.equal(await canvas.getAttribute('aria-hidden'), 'true');
    assert.equal(await marker(page).count(), 1, 'one city marker');
    assert.equal(await marker(page).getAttribute('aria-hidden'), 'true');
    assert.deepEqual(await cspViolations(page), []);
  });
});

test('focus: the wrapper is the only tab stop of the map (Tab leaves the canvas out, both directions)', async () => {
  await withFixture(PANEL, 'map-tabstop', viewport(1400, 1000), async ({ page, base }) => {
    await ready(page, base);
    const stops = await page.evaluate((selector) => [...document.querySelector(selector).querySelectorAll('[tabindex]')]
      .filter((el) => el.tabIndex >= 0 && !el.closest('button')).map((el) => `${el.tagName}.${el.className}`), MAP);
    assert.deepEqual(stops, [], 'nothing inside the map wrapper (canvas, container) is itself a tab stop');
    await map(page).focus();
    await page.keyboard.press('Tab');
    assert.equal(await page.evaluate(() => document.activeElement?.tagName === 'CANVAS' || Boolean(document.activeElement?.closest('.maplibregl-canvas-container'))), false, 'Tab does not land on the canvas');
    await page.keyboard.press('Shift+Tab');
    assert.equal(await page.evaluate((selector) => document.activeElement === document.querySelector(selector), MAP), true, 'Shift+Tab returns to the wrapper');
    await page.keyboard.press('Shift+Tab');
    assert.equal(await page.evaluate(() => document.activeElement?.tagName === 'CANVAS'), false);
  });
});

test('render: the radar frame is drawn (magenta fixture tiles visible) over the dark greyscale base', async () => {
  await withFixture(PANEL, 'map-magenta', viewport(1400, 1000), async ({ page, base }) => {
    await ready(page, base);
    const hits = await pollUntil(() => magentaPixels(page), (count) => count > 200, { message: 'magenta radar pixels in the canvas' });
    assert.ok(hits > 200, `magenta pixels: ${hits}`);
    assert.ok((await radarTiles(page)).length > 0);
    assert.ok((await radarTiles(page)).every((tile) => tile.z <= 7), 'RainViewer tiles never above z7');
  });
});

test('render: with no radar tiles (all fail) the map shows no magenta and nothing throws', async () => {
  await withFixture(PANEL, 'map-no-magenta', viewport(1400, 1000), async ({ page, base }) => {
    await ready(page, base, `${WEATHER}&radar=notiles`);
    await page.waitForFunction(() => window.fixture.calls('weather_map_resource').some((call) => /^jsmap:\/\/rv\//.test(call.args.url)), null, { timeout: 15000 });
    await settle(page, 800);
    assert.equal(await magentaPixels(page), 0);
  });
});

for (const [locale, language] of [['ja-JP', 'ja'], ['de-DE', 'de'], ['en-US', 'en'], ['zh-TW', 'zh-Hant'], ['pt-BR', 'pt'], ['ar-SA', 'en']]) {
  test(`language: browser locale ${locale} -> data-language "${language}"`, async () => {
    await withFixture(PANEL, `map-lang-${locale}`, viewport(1400, 1000, { locale }), async ({ page, base }) => {
      await ready(page, base);
      assert.equal(await map(page).getAttribute('data-language'), language);
    });
  });
}

test('language: ja draws its own kana label (name:ja, rendered locally), en/de never pick name:ja', async () => {
  // The fixture answers every glyph range with an empty PBF, so Latin text cannot render; CJK text is drawn by the local
  // ideograph font (localIdeographFontFamily). Bright ink on the canvas therefore proves the Japanese name was chosen.
  const ink = (locale, accept) => withFixture(PANEL, `map-ink-${locale}`, viewport(1400, 1000, { locale }), async ({ page, base }) => {
    await ready(page, base, `${WEATHER}&radar=notiles`);
    await settle(page, 1500);
    return pollUntil(() => labelPixels(page), accept, { timeout: 8000, message: `label ink for ${locale}` }).catch(() => labelPixels(page));
  });
  assert.ok((await ink('ja-JP', (count) => count > 10)) > 10, 'the Japanese label has ink');
  assert.equal(await ink('en-US', (count) => count === 0), 0, 'the English locale never selects name:ja');
});

test('drag: moving the map 650 px left loads tiles further east, the cursor grabs, and the panel and carousel stay still', async () => {
  await withFixture(PANEL, 'map-drag', viewport(1400, 1000), async ({ page, base }) => {
    await ready(page, base);
    await settle(page, 600);
    const before = await vectorTiles(page);
    const z = Math.max(...before.map((tile) => tile.z));
    const maxX = Math.max(...before.filter((tile) => tile.z === z).map((tile) => tile.x));
    const moves = await geometryCalls(page);
    const markerBefore = await markerX(page);
    await dragBy(page, -650);
    assert.equal(await map(page).evaluate((el) => getComputedStyle(el).cursor), 'grabbing', 'grabbing while dragging');
    await page.mouse.up();
    await pollUntil(() => vectorTiles(page), (tiles) => tiles.some((tile) => tile.z === z && tile.x > maxX), { message: `a z${z} tile east of x=${maxX}` });
    assert.ok((await markerX(page)) < markerBefore - 300, 'the marker moved with the map');
    assert.equal(await geometryCalls(page), moves, 'dragging never moves or resizes the panel');
    assert.equal(await page.getByRole('tab', { name: /^Weather/ }).getAttribute('aria-selected'), 'true', 'the carousel did not page');
    assert.equal(await map(page).evaluate((el) => getComputedStyle(el).cursor), 'grab');
    assert.equal(await zoomOf(page), 7, 'a drag keeps the zoom');
  });
});

test('wheel: scrolling up zooms in to 11, down out to 4, clamped at both ends; page and carousel stay still', async () => {
  await withFixture(PANEL, 'map-wheel', viewport(1400, 1000), async ({ page, base }) => {
    await ready(page, base);
    const box = await map(page).boundingBox();
    await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
    const spin = async (delta, until) => {
      for (let i = 0; i < 60 && (await zoomOf(page)) !== until; i += 1) { await page.mouse.wheel(0, delta); await settle(page, 120); }
    };
    await spin(-120, 11);
    await waitZoom(page, 11);
    for (let i = 0; i < 5; i += 1) { await page.mouse.wheel(0, -120); await settle(page, 80); }
    await settle(page, 600);
    assert.equal(await zoomOf(page), 11, 'clamped at 11');
    assert.equal(await button(page, 'Zoom in').isDisabled(), true);
    await spin(120, 4);
    await waitZoom(page, 4);
    for (let i = 0; i < 5; i += 1) { await page.mouse.wheel(0, 120); await settle(page, 80); }
    await settle(page, 600);
    assert.equal(await zoomOf(page), 4, 'clamped at 4');
    assert.equal(await button(page, 'Zoom out').isDisabled(), true);
    assert.equal(await page.evaluate(() => window.scrollY), 0, 'the page did not scroll');
    assert.equal(await page.getByRole('tab', { name: /^Weather/ }).getAttribute('aria-selected'), 'true');
  });
});

test('buttons: Zoom in / Zoom out disable at 11 / 4, Recenter is off at home and returns to zoom 7 on the city', async () => {
  await withFixture(PANEL, 'map-buttons', viewport(1400, 1000), async ({ page, base }) => {
    await ready(page, base);
    const zoomIn = button(page, 'Zoom in');
    const zoomOut = button(page, 'Zoom out');
    const recenter = button(page, 'Recenter');
    assert.equal(await recenter.isDisabled(), true, 'Recenter is off while centred at the home zoom');
    assert.equal(await zoomIn.isEnabled(), true);
    assert.equal(await zoomOut.isEnabled(), true);
    for (const expected of [8, 9, 10, 11]) { await zoomIn.click(); await waitZoom(page, expected); }
    assert.equal(await zoomIn.isDisabled(), true, 'disabled at 11');
    assert.equal(await recenter.isEnabled(), true, 'Recenter is on away from home');
    const rvZooms = (await radarTiles(page)).map((tile) => tile.z);
    assert.ok(Math.max(...rvZooms) <= 7, `at max zoom RainViewer tiles stay <= z7 (saw ${Math.max(...rvZooms)})`);
    await recenter.click();
    await waitZoom(page, 7);
    await page.waitForFunction((selector) => document.querySelector(selector).closest('[data-testid="weather-radar"]').querySelector('button[aria-label="Recenter"]')?.disabled, MAP, { timeout: 5000 });
    assert.equal(await zoomIn.isEnabled(), true);
    for (const expected of [6, 5, 4]) { await zoomOut.click(); await waitZoom(page, expected); }
    assert.equal(await zoomOut.isDisabled(), true, 'disabled at 4');
  });
});

test('buttons: Recenter after a drag brings the city marker back to where it was', async () => {
  await withFixture(PANEL, 'map-recenter-marker', viewport(1400, 1000), async ({ page, base }) => {
    await ready(page, base);
    const home = await markerX(page);
    await dragBy(page, -250, 60);
    await page.mouse.up();
    await pollUntil(() => markerX(page), (x) => Math.abs(x - home) > 150, { message: 'marker moved' });
    await button(page, 'Recenter').click();
    await pollUntil(() => markerX(page), (x) => Math.abs(x - home) < 3, { message: 'marker back home' });
    assert.equal(await button(page, 'Recenter').isDisabled(), true);
  });
});

test('keyboard: arrows pan 64 px, + and - zoom, 0 and Home recentre, and Escape is not swallowed', async () => {
  await withFixture(PANEL, 'map-keys', viewport(1400, 1000), async ({ page, base }) => {
    await ready(page, base);
    await map(page).focus();
    const home = await markerX(page);
    await page.keyboard.press('ArrowRight');
    await pollUntil(() => markerX(page), (x) => Math.abs(x - (home - 64)) < 6, { message: 'ArrowRight pans 64 px east (marker moves left)' });
    await page.keyboard.press('ArrowLeft');
    await pollUntil(() => markerX(page), (x) => Math.abs(x - home) < 6, { message: 'ArrowLeft pans back' });
    await page.keyboard.press('ArrowDown');
    const homeY = (await marker(page).boundingBox()).y;
    await pollUntil(async () => (await marker(page).boundingBox()).y, (y) => y < homeY - 20, { message: 'ArrowDown pans south (marker moves up)' });
    await page.keyboard.press('+');
    await waitZoom(page, 8);
    await page.keyboard.press('-');
    await waitZoom(page, 7);
    await page.keyboard.press('-');
    await waitZoom(page, 6);
    await page.keyboard.press('0');
    await waitZoom(page, 7);
    await pollUntil(() => markerX(page), (x) => Math.abs(x - home) < 3, { message: '0 recentres on the city' });
    await page.keyboard.press('+');
    await waitZoom(page, 8);
    await page.keyboard.press('Home');
    await waitZoom(page, 7);
    await page.evaluate(() => { window.__escape = null; document.addEventListener('keydown', (event) => { if (event.key === 'Escape') window.__escape = event.defaultPrevented; }); });
    await page.keyboard.press('Escape');
    assert.equal(await page.evaluate(() => window.__escape), false, 'Escape reaches the page and is not prevented');
  });
});

test('buttons: a fractional wheel zoom that rounds to 11 / 4 keeps Zoom in / Zoom out enabled (they disable only at the real limit)', async () => {
  await withFixture(PANEL, 'map-fractional', viewport(1400, 1000), async ({ page, base }) => {
    await ready(page, base);
    const box = await map(page).boundingBox();
    await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
    // Small ctrl+wheel (pinch-like) deltas change the zoom by fractions; stop at the first settled step whose rounded zoom is the limit.
    const nudge = (deltaY) => page.evaluate((delta) => {
      const target = document.querySelector('[data-testid="weather-radar-map"] canvas');
      const rect = target.getBoundingClientRect();
      target.dispatchEvent(new WheelEvent('wheel', { deltaY: delta, ctrlKey: true, bubbles: true, cancelable: true, clientX: rect.x + rect.width / 2, clientY: rect.y + rect.height / 2 }));
    }, deltaY);
    const reach = async (deltaY, rounded) => {
      for (let i = 0; i < 400 && (await zoomOf(page)) !== rounded; i += 1) { await nudge(deltaY); await settle(page, 60); }
      await settle(page, 500);
      assert.equal(await zoomOf(page), rounded, `reached rounded zoom ${rounded}`);
    };
    await reach(-6, 11);
    assert.equal(await button(page, 'Zoom in').isEnabled(), true, 'real zoom is below 11 (about 10.5-10.6): Zoom in still works');
    await button(page, 'Zoom in').click();
    await page.waitForFunction(() => document.querySelector('[data-testid="weather-radar"] button[aria-label="Zoom in"]')?.disabled === true, null, { timeout: 5000 });
    await button(page, 'Recenter').click();
    await waitZoom(page, 7);
    await reach(6, 4);
    assert.equal(await button(page, 'Zoom out').isEnabled(), true, 'real zoom is above 4 (about 4.4-4.5): Zoom out still works');
    await button(page, 'Zoom out').click();
    await page.waitForFunction(() => document.querySelector('[data-testid="weather-radar"] button[aria-label="Zoom out"]')?.disabled === true, null, { timeout: 5000 });
  });
});

test('keyboard: zoom keys stop at 4 and 11', async () => {
  await withFixture(PANEL, 'map-key-limits', viewport(1400, 1000), async ({ page, base }) => {
    await ready(page, base);
    await map(page).focus();
    for (let i = 0; i < 6; i += 1) { await page.keyboard.press('+'); await settle(page, 350); }
    await waitZoom(page, 11);
    for (let i = 0; i < 9; i += 1) { await page.keyboard.press('-'); await settle(page, 350); }
    await waitZoom(page, 4);
  });
});

test('reduced motion: the loop does not autoplay and zoom/pan keys move the view without an animated ease', async () => {
  await withFixture(PANEL, 'map-reduced', viewport(1400, 1000, { reducedMotion: 'reduce' }), async ({ page, base }) => {
    await ready(page, base);
    assert.match(await radar(page).getByRole('button', { name: /^(Play|Pause)/ }).getAttribute('aria-label') ?? '', /^Play/);
    await button(page, 'Zoom in').click();
    // No eased animation: the zoom lands within a couple of frames (a 300 ms ease would still read 7 here).
    await waitZoom(page, 8, 150);
  });
});

test('lifecycle: closing the panel destroys the map and stops all requests; reopening builds a fresh map at the home zoom', async () => {
  await withFixture(PANEL, 'map-lifecycle', viewport(1400, 1000), async ({ page, base }) => {
    await ready(page, base);
    await button(page, 'Zoom in').click();
    await waitZoom(page, 8);
    await page.evaluate(() => window.fixture.closed());
    await page.waitForFunction(() => document.querySelectorAll('canvas.maplibregl-canvas').length === 0, null, { timeout: 5000 });
    await settle(page, 300);
    const frozen = (await resources(page)).length;
    await settle(page, 1500);
    assert.equal((await resources(page)).length, frozen, 'no map request while the panel is closed');
    assert.equal(await page.locator(`${MAP} canvas`).count(), 0, 'no canvas after close');
    const framesBefore = await page.evaluate(() => window.fixture.calls('weather_radar_frames').length);
    await page.evaluate(() => window.fixture.open());
    await map(page).waitFor({ timeout: 8000 });
    await waitMapReady(page);
    assert.equal(await page.locator('canvas.maplibregl-canvas').count(), 1, 'exactly one canvas: no leaked old map');
    assert.equal(await zoomOf(page), 7, 'a fresh map starts at the home zoom');
    assert.ok((await resources(page)).length > frozen, 'the new map requested its resources again');
    assert.ok(framesBefore >= 1);
    assert.deepEqual(await cspViolations(page), []);
  });
});

test('lifecycle: switching to another saved city recentres at the home zoom and keeps one canvas', async () => {
  await withFixture(PANEL, 'map-city', viewport(1400, 1000), async ({ page, base }) => {
    await ready(page, base);
    await map(page).focus();
    await page.keyboard.press('+');
    await waitZoom(page, 8);
    await page.keyboard.press(']');
    await page.waitForFunction(() => /Tokyo/.test(document.querySelector('[data-testid="weather-city"]').textContent));
    await waitZoom(page, 7);
    assert.equal(await page.locator('canvas.maplibregl-canvas').count(), 1);
    assert.equal(await marker(page).count(), 1);
  });
});

test('webgl off: no GPU context reads "Radar unavailable" inside the card, the forecast stays and nothing throws', async () => {
  await withFixture(PANEL, 'map-no-webgl', viewport(1400, 1000), async ({ page, base }) => {
    await page.exposeFunction('__rustResize', (width, height) => page.setViewportSize({ width, height }));
    await page.goto(`${base}${WEATHER}&webgl=off`);
    await page.waitForFunction(() => document.documentElement.dataset.ready === 'true');
    await page.getByTestId('weather-temp').waitFor();
    await page.setViewportSize({ width: 1400, height: 1000 });
    await page.waitForFunction(() => document.getElementById('island-panel')?.dataset.panelTier === 'xwide');
    await radar(page).getByRole('status').filter({ hasText: 'Radar unavailable' }).waitFor({ timeout: 10000 });
    assert.equal(await page.locator(`${MAP} canvas`).count(), 0);
    assert.ok(await page.getByTestId('weather-temp').isVisible(), 'the forecast is untouched');
    assert.equal(await page.getByTestId('weather-error').count(), 0);
  });
});

test('network cost: while the radar was never played only the newest frame requests rv tiles; Play then requests the other frames', async () => {
  await withFixture(PANEL, 'map-paused-tiles', viewport(1400, 1000), async ({ page, base }) => {
    await ready(page, base);
    await pollUntil(() => radarTiles(page), (tiles) => tiles.length > 0, { message: 'newest-frame radar tiles' });
    await settle(page, 2500);
    const NEWEST = 'a1b2c3d4e5f60005'; // fixture frames a1b2c3d4e5f6000{0..5}, oldest first
    const perFrame = {};
    for (const tile of await radarTiles(page)) perFrame[tile.id] = (perFrame[tile.id] ?? 0) + 1;
    assert.deepEqual(Object.keys(perFrame), [NEWEST], `only the newest frame is requested before Play: ${JSON.stringify(perFrame)}`);
    await button(page, /^Play radar loop/).click();
    const ids = await pollUntil(async () => [...new Set((await radarTiles(page)).map((tile) => tile.id))], (found) => found.length > 1, { timeout: 15000, message: 'other frames requested after Play' });
    assert.ok(ids.includes(NEWEST) && ids.length > 1, `Play loads the older frames: ${ids}`);
  });
});
