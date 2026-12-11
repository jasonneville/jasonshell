import assert from 'node:assert/strict';
import { mkdirSync } from 'node:fs';
import test from 'node:test';
import { resultsPath } from '../support/browser.mjs';
import { useBrowser, withFixture } from '../support/harness.mjs';
import { contrastWithWhite, decodePng, solidPng } from '../support/png.mjs';

// Island pill journeys in real Chromium. Two production surfaces, each behind the real @tauri-apps/api transport:
//  * `top-bar-island`: the production TopBar. The centered pill follows the `media` + `system-status` + `island-glance` feeds
//    (data-state, data-page, hysteresis-tracked data-alert: arm >= 85, clear < 80), pages with the keyboard / wheel and tells Rust
//    through `set_island_page`, shows no CPU/memory percentage, has a 4 s alert takeover, click issues `show_island_panel` with the pill's real rect, click while open hides,
//    the native closed event collapses it, middle click sends playPause, the `mediaWidget` preference toggles it (live and
//    across a reload), the media group and CPU/memory chips are gone while disk/network/battery stay.
//  * `island-panel`: the production IslandPanelSurface (window `island-panel`): media card, transport IPC, CPU/RAM rings,
//    Escape hides, feeds are held only while open.
// The native window placement (below the bar, never over it) is Rust geometry: src-tauri/tests/island_panel_placement.rs.
useBrowser();

const BAR = 'top-bar-island';
const PANEL = 'island-panel';
const open = async (page, base, query = '') => {
  await page.goto(`${base}${query}`);
  await page.waitForFunction("document.documentElement.dataset.ready === 'true'");
};
const until = (page, expression) => page.waitForFunction(expression, undefined, { timeout: 5000 });
const settle = (page, ms = 120) => page.evaluate((delay) => new Promise((resolve) => setTimeout(resolve, delay)), ms);
const session = (over = {}) => ({
  session: {
    appName: 'Spotify', title: 'Song', artist: 'Artist', album: 'Album', status: 'playing',
    canPlayPause: true, canNext: true, canPrevious: true, ...over
  }
});
const status = (over = {}) => ({
  battery: { percent: 80, charging: false, onAc: false, saver: false, minutesRemaining: null },
  network: { state: 'connected', kind: 'wifi' }, cpuPercent: 12, memoryPercent: 63,
  disk: { root: 'C:\\', freePercent: 41, freeBytes: 128849018880 }, ...over
});
const publishMedia = (page, payload) => page.evaluate((value) => window.fixture.publishMedia(value), payload);
const publishStatus = (page, payload) => page.evaluate((value) => window.fixture.publishStatus(value), payload);
const calls = (page, command) => page.evaluate((name) => window.fixture.calls(name).map((call) => call.args), command);
const shot = async (page, name) => {
  mkdirSync(resultsPath('top-bar-island'), { recursive: true });
  await page.screenshot({ path: resultsPath('top-bar-island', `${name}.png`) });
};
const pill = (page) => page.getByRole('button', { name: /^(Media|Weather|News), \d of \d: / });
const pillAttr = (page, name) => pill(page).getAttribute(name);
const BAR_VIEWPORT = { contextOptions: { viewport: { width: 1400, height: 120 } } };
// 380x600 logical px: the fixed carousel + weather flyout (src-tauri island_panel/placement.rs PANEL_HEIGHT_LOGICAL).
const PANEL_VIEWPORT = { contextOptions: { viewport: { width: 380, height: 600 } } };

// ------------------------------------------------------------------------------------------------ the pill in the bar

test('the pill is a centered popup button that sits outside the controls and never overlaps the bar chips', async () => {
  await withFixture(BAR, 'placement', BAR_VIEWPORT, async ({ page, base }) => {
    await open(page, base);
    await pill(page).waitFor();
    assert.equal(await pillAttr(page, 'aria-haspopup'), 'dialog');
    assert.equal(await pillAttr(page, 'aria-controls'), 'island-panel');
    assert.equal(await pillAttr(page, 'aria-expanded'), 'false');
    assert.equal(await pillAttr(page, 'data-state'), 'playing');
    assert.equal(await pillAttr(page, 'aria-label'), 'Media, 1 of 3: Playing Song by Artist. Opens the island hub.');
    assert.equal(await pillAttr(page, 'aria-keyshortcuts'), 'ArrowLeft ArrowRight Home End');
    assert.equal(await page.locator('[aria-controls="island-panel"]').count(), 1);
    assert.equal(await page.locator('[data-top-bar-control] [aria-controls="island-panel"]').count(), 0, 'not a reorderable control');
    assert.doesNotMatch(await pill(page).innerText(), /\d+\s*%/, 'no percentage in the pill');

    const geometry = await page.evaluate(() => {
      const box = (element) => { const r = element.getBoundingClientRect(); return { left: r.left, right: r.right, top: r.top, bottom: r.bottom, width: r.width, height: r.height }; };
      // The capsule owns the centering (play button leads inside it, so the main button sits right of centre).
      const target = box(document.querySelector('.top-bar-island-capsule'));
      const main = box(document.querySelector('[aria-controls="island-panel"]'));
      const others = Array.from(document.querySelectorAll('button, [role="group"]'))
        .filter((element) => !element.closest('.top-bar-island-capsule'))
        .map(box)
        .filter((rect) => rect.width > 0 && rect.height > 0);
      return { target, main, others, viewport: window.innerWidth };
    });
    assert.ok(geometry.target.width > 0 && geometry.target.height > 0);
    assert.ok(geometry.main.width > 0 && geometry.main.height > 0);
    assert.ok(geometry.main.left >= geometry.target.left - 0.5 && geometry.main.right <= geometry.target.right + 0.5, 'main button sits inside the capsule');
    assert.ok(Math.abs((geometry.target.left + geometry.target.right) / 2 - geometry.viewport / 2) <= 1.5, 'capsule centered in the bar');
    for (const other of geometry.others) {
      const overlap = geometry.target.left < other.right - 0.5 && geometry.target.right > other.left + 0.5
        && geometry.target.top < other.bottom - 0.5 && geometry.target.bottom > other.top + 0.5;
      assert.equal(overlap, false, `pill overlaps ${JSON.stringify(other)}`);
    }
    await shot(page, 'pill-playing');
  });
});

test('the pill is hidden on a narrow bar like the other widget groups', async () => {
  await withFixture(BAR, 'narrow', { contextOptions: { viewport: { width: 560, height: 120 } } }, async ({ page, base }) => {
    await open(page, base);
    await settle(page);
    assert.equal(await pill(page).isVisible(), false);
  });
});

test('data-state follows the media feed and data-alert arms at 85 and clears only below 80 (hysteresis)', async () => {
  await withFixture(BAR, 'states', BAR_VIEWPORT, async ({ page, base }) => {
    await open(page, base);
    await pill(page).waitFor();
    assert.equal(await pill(page).getAttribute('data-alert'), null);
    await publishMedia(page, session({ status: 'paused' }));
    await until(page, "document.querySelector('[aria-controls=\"island-panel\"]')?.dataset.state === 'paused'");
    await shot(page, 'pill-paused');
    await publishMedia(page, { session: null });
    await until(page, "document.querySelector('[aria-controls=\"island-panel\"]')?.dataset.state === 'idle'");
    // A shared Media page while idle rests on Weather.
    assert.match(await pillAttr(page, 'aria-label'), /^Weather, 2 of 3: 18 degrees, cloudy\./);
    await shot(page, 'pill-idle');

    await publishStatus(page, status({ cpuPercent: 84, memoryPercent: 84 }));
    await settle(page);
    assert.equal(await pill(page).getAttribute('data-alert'), null, '84 is below the threshold');
    await publishStatus(page, status({ cpuPercent: 85, memoryPercent: 84 }));
    await until(page, "document.querySelector('[aria-controls=\"island-panel\"]')?.dataset.alert === 'cpu'");
    await publishStatus(page, status({ cpuPercent: 84, memoryPercent: 85 }));
    await until(page, "document.querySelector('[aria-controls=\"island-panel\"]')?.dataset.alert === 'both'"); // cpu stays armed until < 80
    await publishStatus(page, status({ cpuPercent: 79, memoryPercent: 85 }));
    await until(page, "document.querySelector('[aria-controls=\"island-panel\"]')?.dataset.alert === 'memory'");
    await publishStatus(page, status({ cpuPercent: 99, memoryPercent: 91 }));
    await until(page, "document.querySelector('[aria-controls=\"island-panel\"]')?.dataset.alert === 'both'");
    await shot(page, 'pill-alert-both');
    // Hysteresis: armed at 99/91, so 84..80 keeps it and only < 80 clears; then 84 does not re-arm.
    await publishStatus(page, status({ cpuPercent: 80, memoryPercent: 84 }));
    await settle(page);
    assert.equal(await pill(page).getAttribute('data-alert'), 'both', '80 and 84 keep an armed alert');
    await publishStatus(page, status({ cpuPercent: 79, memoryPercent: 80 }));
    await until(page, "document.querySelector('[aria-controls=\"island-panel\"]')?.dataset.alert === 'memory'");
    await publishStatus(page, status());
    await until(page, "!document.querySelector('[aria-controls=\"island-panel\"]')?.hasAttribute('data-alert')");
    await publishStatus(page, status({ cpuPercent: 84, memoryPercent: 84 }));
    await settle(page);
    assert.equal(await pill(page).getAttribute('data-alert'), null, 'a cleared alert needs 85 again');
  });
});

test('the pill shows no waveform and no looping animation while playing and paused', async () => {
  await withFixture(BAR, 'motion', BAR_VIEWPORT, async ({ page, base }) => {
    await page.emulateMedia({ reducedMotion: 'no-preference' });
    await open(page, base);
    await pill(page).waitFor();
    const PILL = "document.querySelector('[aria-controls=\"island-panel\"]')";
    for (const state of ['playing', 'paused']) {
      if (state === 'paused') await publishMedia(page, session({ status: 'paused' }));
      await until(page, `${PILL}?.dataset.state === '${state}'`);
      const glyphs = await pill(page).evaluate((element) => ({
        bars: element.querySelectorAll('.top-bar-island-eq, [data-waveform]').length,
        looping: element.getAnimations({ subtree: true }).filter((a) => a.effect?.getComputedTiming().iterations === Infinity).length
      }));
      assert.deepEqual(glyphs, { bars: 0, looping: 0 }, state);
    }
    assert.equal(await subscribers(page, 'audio-peak'), 0, 'the pill never holds the peak feed');
  });
});

test('click shows the panel with the capsule rect, a second click hides it and the native closed event collapses it', async () => {
  await withFixture(BAR, 'open-close', BAR_VIEWPORT, async ({ page, base }) => {
    await open(page, base);
    await pill(page).waitFor();
    const rect = await page.locator('.top-bar-island-capsule').evaluate((element) => { const r = element.getBoundingClientRect(); return { left: r.left, width: r.width }; });
    await pill(page).click();
    await until(page, "window.fixture.calls('show_island_panel').length === 1");
    const [{ request }] = await calls(page, 'show_island_panel');
    assert.equal(request.toggle, true);
    assert.equal(request.tab, 'media', 'the current page rides along');
    assert.ok(Math.abs(request.anchorLeft - rect.left) <= 0.75, `anchorLeft ${request.anchorLeft} vs ${rect.left}`);
    assert.ok(Math.abs(request.anchorWidth - rect.width) <= 0.75, `anchorWidth ${request.anchorWidth} vs ${rect.width}`);
    assert.ok(request.anchorLeft > 0 && request.anchorWidth > 0);
    await until(page, "document.querySelector('[aria-controls=\"island-panel\"]')?.getAttribute('aria-expanded') === 'true'");
    await shot(page, 'pill-expanded');

    await pill(page).click();
    await until(page, "window.fixture.calls('hide_island_panel').length === 1");
    await until(page, "document.querySelector('[aria-controls=\"island-panel\"]')?.getAttribute('aria-expanded') === 'false'");
    assert.equal((await calls(page, 'show_island_panel')).length, 1, 'the second click hides, it does not show again');

    // Rust closes the window on its own (focus loss): the pill collapses without another hide command.
    await pill(page).click();
    await until(page, "window.fixture.calls('show_island_panel').length === 2");
    await until(page, "document.querySelector('[aria-controls=\"island-panel\"]')?.getAttribute('aria-expanded') === 'true'");
    await page.evaluate(() => window.fixture.nativeClosed());
    await until(page, "document.querySelector('[aria-controls=\"island-panel\"]')?.getAttribute('aria-expanded') === 'false'");
    assert.equal((await calls(page, 'hide_island_panel')).length, 1);
  });
});

test('the pill opens from the keyboard', async () => {
  await withFixture(BAR, 'keyboard', BAR_VIEWPORT, async ({ page, base }) => {
    await open(page, base);
    await pill(page).focus();
    await page.keyboard.press('Enter');
    await until(page, "window.fixture.calls('show_island_panel').length === 1");
    await page.evaluate(() => window.fixture.nativeClosed());
    await until(page, "document.querySelector('[aria-controls=\"island-panel\"]')?.getAttribute('aria-expanded') === 'false'");
    await pill(page).focus();
    await page.keyboard.press('Space');
    await until(page, "window.fixture.calls('show_island_panel').length === 2");
  });
});

test('a failing show leaves the pill collapsed and raises no unhandled error', async () => {
  await withFixture(BAR, 'show-fails', BAR_VIEWPORT, async ({ page, base }) => {
    const errors = [];
    page.on('pageerror', (error) => errors.push(String(error)));
    await open(page, base, '?showFails=1');
    await pill(page).click();
    await until(page, "window.fixture.calls('show_island_panel').length === 1");
    await until(page, "document.querySelector('[aria-controls=\"island-panel\"]')?.getAttribute('aria-expanded') === 'false'");
    await settle(page);
    assert.deepEqual(errors, []);
    await pill(page).click();
    await until(page, "window.fixture.calls('show_island_panel').length === 2");
  });
});

test('middle click sends playPause when allowed, nothing otherwise, and never opens the panel', async () => {
  await withFixture(BAR, 'middle-click', BAR_VIEWPORT, async ({ page, base }) => {
    await open(page, base);
    await pill(page).waitFor();
    await pill(page).click({ button: 'middle' });
    await until(page, "window.fixture.calls('media_control').length === 1");
    assert.deepEqual(await calls(page, 'media_control'), [{ action: 'playPause' }]);
    assert.equal((await calls(page, 'show_island_panel')).length, 0);
    await publishMedia(page, session({ canPlayPause: false }));
    await settle(page);
    await pill(page).click({ button: 'middle' });
    await publishMedia(page, { session: null });
    await until(page, "document.querySelector('[aria-controls=\"island-panel\"]')?.dataset.state === 'idle'");
    await pill(page).click({ button: 'middle' });
    await settle(page);
    assert.equal((await calls(page, 'media_control')).length, 1, 'no command when it cannot play/pause or nothing plays');
  });
});

test('the pill play/pause button sends playPause and never opens the dialog', async () => {
  await withFixture(BAR, 'play-button', BAR_VIEWPORT, async ({ page, base }) => {
    await open(page, base);
    await pill(page).waitFor();
    const playButton = page.locator('button.top-bar-island-play');
    await playButton.waitFor();
    assert.equal(await playButton.getAttribute('aria-label'), 'Pause');
    await playButton.click();
    await until(page, "window.fixture.calls('media_control').length === 1");
    assert.deepEqual(await calls(page, 'media_control'), [{ action: 'playPause' }]);
    await settle(page);
    assert.equal((await calls(page, 'show_island_panel')).length, 0);
    assert.equal(await pillAttr(page, 'aria-expanded'), 'false');
  });
});

test('a failing media_control from middle click is swallowed', async () => {
  await withFixture(BAR, 'control-fails', BAR_VIEWPORT, async ({ page, base }) => {
    const errors = [];
    page.on('pageerror', (error) => errors.push(String(error)));
    await open(page, base, '?controlFails=1');
    await pill(page).click({ button: 'middle' });
    await until(page, "window.fixture.calls('media_control').length === 1");
    await settle(page);
    assert.deepEqual(errors, []);
    assert.equal(await pill(page).isVisible(), true);
  });
});

test('the media widget and the CPU / memory chips are gone from the bar; disk, network and battery stay', async () => {
  await withFixture(BAR, 'bar-contents', BAR_VIEWPORT, async ({ page, base }) => {
    await open(page, base);
    await pill(page).waitFor();
    await page.evaluate(() => window.fixture.setStatusWidgets({ battery: true, network: true, cpu: true, memory: true, disk: true }));
    await page.getByRole('button', { name: /^Disk C:/ }).waitFor();
    assert.equal(await page.getByRole('group', { name: 'Now playing' }).count(), 0);
    for (const name of ['Previous track', 'Next track', 'Pause', 'Play']) {
      assert.equal(await page.getByRole('button', { name, exact: true }).count(), 0, name);
    }
    assert.equal(await page.getByRole('button', { name: /^CPU usage/ }).count(), 0);
    assert.equal(await page.getByRole('button', { name: /^Memory usage/ }).count(), 0);
    assert.equal(await page.getByText(/^CPU \d+%/).count(), 0);
    assert.equal(await page.getByText(/^RAM \d+%/).count(), 0);
    assert.equal(await page.getByLabel(/^Battery \d+%/).count(), 1);
    assert.equal(await page.getByLabel(/^Network /).count(), 1);
    await shot(page, 'bar-contents');
  });
});

test('the mediaWidget preference toggles the pill and its feeds live and across a reload', async () => {
  await withFixture(BAR, 'preference', BAR_VIEWPORT, async ({ page, base }) => {
    await open(page, base);
    await pill(page).waitFor();
    assert.equal(await page.evaluate(() => window.fixture.subscribers('media')), 1);
    await page.evaluate(() => window.fixture.setMediaWidget(false));
    await until(page, "!document.querySelector('[aria-controls=\"island-panel\"]')");
    await until(page, "window.fixture.subscribers('media') === 0");

    await open(page, base); // reload: the Rust-owned preference document is restored
    await settle(page);
    assert.equal(await pill(page).count(), 0);
    assert.equal(await page.evaluate(() => window.fixture.subscribeCalls('media')), 0, 'never subscribed while off');

    await page.evaluate(() => window.fixture.setMediaWidget(true));
    await until(page, "window.fixture.subscribers('media') === 1");
    await pill(page).waitFor();
  });
});

test('a feed error leaves an idle pill and a good frame brings it back; malformed frames never render', async () => {
  await withFixture(BAR, 'recovery', BAR_VIEWPORT, async ({ page, base }) => {
    await open(page, base);
    await pill(page).waitFor();
    await page.evaluate(() => window.fixture.failMedia('failed'));
    await settle(page);
    assert.equal(await page.getByRole('button', { name: /^Open calendar/ }).count(), 1, 'the bar survives');
    await page.evaluate(() => window.fixture.failMedia(null));
    await publishMedia(page, { session: { title: 5, status: 'buffering' } });
    await settle(page);
    assert.doesNotMatch(await page.locator('body').innerText(), /NaN|undefined/);
    await publishMedia(page, session({ title: 'Recovered' }));
    await until(page, "/Recovered/.test(document.querySelector('[aria-controls=\"island-panel\"]')?.getAttribute('aria-label') ?? '')");
  });
});

// ------------------------------------------------------------------------------------------------ Pager + Wash journeys

const CAPSULE = '.top-bar-island-capsule';
const capAttr = (page, name) => page.locator(CAPSULE).getAttribute(name);
const pageCalls = (page) => calls(page, 'set_island_page');
const activePip = (page) => page.evaluate(() => Array.from(document.querySelectorAll('.top-bar-island-pips i')).findIndex((pip) => pip.hasAttribute('data-active') && pip.getAttribute('data-active') !== 'false'));
const glance = (over = {}) => ({
  page: 'media', units: 'metric', hasCity: true,
  weather: { cityName: 'Seattle', tempC: 18, weatherCode: 3, isDay: true, fetchedAtMs: 1_700_000_000_000 }, ...over
});
const publishGlance = (page, payload) => page.evaluate((value) => window.fixture.publishGlance(value), payload);
const waitPage = (page, expected) => until(page, "document.querySelector('.top-bar-island-capsule')?.dataset.page === '" + expected + "'");
const takeoverGone = (page) => page.waitForFunction("!document.querySelector('.top-bar-island-capsule')?.hasAttribute('data-takeover')", undefined, { timeout: 8000 });
const capsuleWidthLimit = (page) => page.evaluate(() => 12 * parseFloat(getComputedStyle(document.documentElement).fontSize));
const capsuleWidth = (page) => page.locator(CAPSULE).evaluate((element) => element.getBoundingClientRect().width);

test('paging: arrows, Home/End clamp, wheel steps and set_island_page, in a real browser', async () => {
  await withFixture(BAR, 'paging', BAR_VIEWPORT, async ({ page, base }) => {
    await open(page, base);
    await pill(page).waitFor();
    assert.equal(await capAttr(page, 'data-page'), 'media');
    assert.equal(await page.locator('.top-bar-island-pips i').count(), 3);
    assert.equal(await activePip(page), 0);
    assert.equal(await page.locator('.top-bar-island-live').getAttribute('aria-live'), 'polite');
    assert.equal((await page.locator('.top-bar-island-live').textContent()).trim(), '', 'silent before the user pages');

    await pill(page).focus();
    await page.keyboard.press('ArrowRight');
    await waitPage(page, 'weather');
    assert.match(await pillAttr(page, 'aria-label'), /^Weather, 2 of 3: 18 degrees, cloudy\./);
    assert.equal(await activePip(page), 1);
    assert.match(await page.locator('.top-bar-island-glance').innerText(), /18°/);
    assert.deepEqual(await pageCalls(page), [{ page: 'weather' }]);
    await until(page, "document.querySelector('.top-bar-island-live')?.textContent.trim() === 'Weather, 2 of 3: 18 degrees, cloudy'");
    await shot(page, 'pill-weather-page');

    await page.keyboard.press('End');
    await waitPage(page, 'news');
    assert.equal(await pillAttr(page, 'aria-label'), 'News, 3 of 3: Top stories. Opens the island hub.');
    assert.equal(await activePip(page), 2);
    await page.keyboard.press('ArrowRight');
    await settle(page);
    assert.equal(await capAttr(page, 'data-page'), 'news', 'clamped at the last page, no wrap');
    assert.equal((await pageCalls(page)).length, 2, 'a clamp is not a user step');

    await page.keyboard.press('Home');
    await waitPage(page, 'media');
    await page.keyboard.press('Home');
    await page.keyboard.press('ArrowLeft');
    await settle(page);
    assert.equal(await capAttr(page, 'data-page'), 'media');
    assert.deepEqual((await pageCalls(page)).map((call) => call.page), ['weather', 'news', 'media']);
    assert.equal((await calls(page, 'show_island_panel')).length, 0, 'arrows never open the panel');

    // Wheel over the capsule: one step per gesture (250 ms throttle), vertical or horizontal.
    const box = await page.locator(CAPSULE).boundingBox();
    await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
    await page.mouse.wheel(0, 120);
    await waitPage(page, 'weather');
    await page.mouse.wheel(0, -120); // same gesture: throttled
    await settle(page, 60);
    assert.equal(await capAttr(page, 'data-page'), 'weather');
    await settle(page, 320);
    await page.mouse.wheel(0, -120);
    await waitPage(page, 'media');
    await settle(page, 320);
    await page.mouse.wheel(120, 0);
    await waitPage(page, 'weather');
    assert.deepEqual((await pageCalls(page)).map((call) => call.page), ['weather', 'news', 'media', 'weather', 'media', 'weather']);
  });
});

test('the pill follows island-glance.page live, silently, and a click opens the panel on the page shown', async () => {
  await withFixture(BAR, 'follow-and-click', BAR_VIEWPORT, async ({ page, base }) => {
    await open(page, base);
    await pill(page).waitFor();
    await publishGlance(page, glance({ page: 'weather' }));
    await waitPage(page, 'weather');
    assert.equal(await activePip(page), 1);
    assert.equal((await page.locator('.top-bar-island-live').textContent()).trim(), '', 'feed-driven moves are silent');
    assert.equal((await pageCalls(page)).length, 0, 'the pill does not write back what it follows');
    await pill(page).click();
    await until(page, "window.fixture.calls('show_island_panel').length === 1");
    assert.equal((await calls(page, 'show_island_panel'))[0].request.tab, 'weather');
    await page.evaluate(() => window.fixture.nativeClosed());
    await publishGlance(page, glance({ page: 'media' }));
    await waitPage(page, 'media');
  });
});

test('weather glance states: temperature, no city, unavailable, imperial', async () => {
  await withFixture(BAR, 'weather-states', BAR_VIEWPORT, async ({ page, base }) => {
    await open(page, base, '?page=weather');
    await pill(page).waitFor();
    assert.match(await page.locator('.top-bar-island-glance').innerText(), /18°/);
    await publishGlance(page, glance({ page: 'weather', units: 'imperial' }));
    await until(page, "/64°/.test(document.querySelector('.top-bar-island-glance')?.textContent ?? '')");
    await publishGlance(page, glance({ page: 'weather', hasCity: false, weather: null }));
    await until(page, "/Add a city\\. Opens/.test(document.querySelector('[aria-controls=\"island-panel\"]')?.getAttribute('aria-label') ?? '')");
    await publishGlance(page, glance({ page: 'weather', hasCity: true, weather: null }));
    await until(page, "/Unavailable\\. Opens/.test(document.querySelector('[aria-controls=\"island-panel\"]')?.getAttribute('aria-label') ?? '')");
    assert.doesNotMatch(await page.locator('body').innerText(), /NaN|undefined/);
  });
});

test('takeover: words only for 4 s, then the glance returns and the alert icon stays; no percentage ever', async () => {
  await withFixture(BAR, 'takeover', BAR_VIEWPORT, async ({ page, base }) => {
    await open(page, base);
    await pill(page).waitFor();
    await publishStatus(page, status({ cpuPercent: 91 }));
    await until(page, "document.querySelector('.top-bar-island-capsule')?.hasAttribute('data-takeover')");
    const take = page.locator('.top-bar-island-takeover');
    await take.waitFor({ state: 'visible' });
    assert.equal((await take.innerText()).trim(), 'CPU high');
    assert.doesNotMatch(await page.locator(CAPSULE).innerText(), /\d+\s*%/);
    assert.equal(await pill(page).getAttribute('data-alert'), 'cpu');
    assert.match(await pillAttr(page, 'aria-label'), /Alert: CPU high\. Opens the island hub\.$/);
    await shot(page, 'pill-takeover-cpu');
    await takeoverGone(page);
    assert.equal(await take.count(), 0);
    assert.equal(await pill(page).getAttribute('data-alert'), 'cpu', 'the alert settles, it does not clear');
    const icon = page.locator('svg.top-bar-island-alert-icon[data-kind="cpu"]');
    assert.equal(await icon.count(), 1);
    assert.equal(await icon.getAttribute('aria-hidden'), 'true');
    const iconBox = await icon.boundingBox();
    assert.ok(Math.abs(iconBox.width - 12) <= 1 && Math.abs(iconBox.height - 12) <= 1, 'a 12px glyph ' + iconBox.width + 'x' + iconBox.height);
    assert.doesNotMatch(await page.locator(CAPSULE).innerText(), /\d+\s*%/);
    await shot(page, 'pill-alert-settled-cpu');

    await publishStatus(page, status({ cpuPercent: 40, memoryPercent: 91 }));
    await until(page, "document.querySelector('[aria-controls=\"island-panel\"]')?.dataset.alert === 'memory'");
    assert.equal((await take.innerText()).trim(), 'Memory high', 'memory arming takes over again');
    await publishStatus(page, status({ cpuPercent: 95, memoryPercent: 95 }));
    await until(page, "document.querySelector('[aria-controls=\"island-panel\"]')?.dataset.alert === 'both'");
    assert.equal(await page.locator('svg.top-bar-island-alert-icon').count(), 2);
    assert.equal((await take.innerText()).trim(), 'High');
  });
});

test('click during the takeover opens Media even on the Weather page', async () => {
  await withFixture(BAR, 'takeover-click', BAR_VIEWPORT, async ({ page, base }) => {
    await open(page, base, '?page=weather');
    await pill(page).waitFor();
    await publishStatus(page, status({ cpuPercent: 91 }));
    await until(page, "document.querySelector('.top-bar-island-capsule')?.hasAttribute('data-takeover')");
    await pill(page).click();
    await until(page, "window.fixture.calls('show_island_panel').length === 1");
    assert.equal((await calls(page, 'show_island_panel'))[0].request.tab, 'media');
  });
});

test('the capsule never exceeds 12rem in any page x alert x takeover state, even with hostile long text', async () => {
  await withFixture(BAR, 'max-width', BAR_VIEWPORT, async ({ page, base }) => {
    await open(page, base);
    await pill(page).waitFor();
    const limit = await capsuleWidthLimit(page);
    const long = session({ title: 'T'.repeat(240), artist: 'A'.repeat(120) });
    await publishMedia(page, long);
    const measure = async (label) => {
      const width = await capsuleWidth(page);
      assert.ok(width <= limit + 0.5, label + ': ' + width + 'px > 12rem (' + limit + 'px)');
      assert.doesNotMatch(await page.locator(CAPSULE).innerText(), /\d+\s*%/, label);
    };
    const alerts = [['cpu', { cpuPercent: 99, memoryPercent: 10 }], ['memory', { cpuPercent: 10, memoryPercent: 99 }], ['both', { cpuPercent: 99, memoryPercent: 99 }]];
    await measure('quiet media');
    await publishGlance(page, glance({ page: 'weather', weather: { cityName: 'C'.repeat(200), tempC: -12.6, weatherCode: 95, isDay: false, fetchedAtMs: 1 } }));
    await waitPage(page, 'weather');
    await measure('quiet weather (longest condition)');
    for (const [kind, over] of alerts) {
      await publishStatus(page, status());
      await until(page, "!document.querySelector('[aria-controls=\"island-panel\"]')?.hasAttribute('data-alert')");
      await publishStatus(page, status(over));
      await until(page, "document.querySelector('[aria-controls=\"island-panel\"]')?.dataset.alert === '" + kind + "'");
      await settle(page, 220); // width transition
      await measure(kind + ' takeover on weather');
      await publishGlance(page, glance({ page: 'media' }));
      await waitPage(page, 'media');
      await settle(page, 220);
      await measure(kind + ' takeover on media');
      await takeoverGone(page);
      await settle(page, 220);
      await measure(kind + ' settled on media');
      await publishGlance(page, glance({ page: 'weather', weather: { cityName: 'C'.repeat(200), tempC: -12.6, weatherCode: 95, isDay: false, fetchedAtMs: 1 } }));
      await waitPage(page, 'weather');
      await settle(page, 220);
      await measure(kind + ' settled on weather');
    }
    await shot(page, 'pill-max-width');
  });
});

test('width tiers step full -> compact -> minimal before the crowded hide, and alert icons survive', async () => {
  await withFixture(BAR, 'tiers', { contextOptions: { viewport: { width: 1400, height: 120 } } }, async ({ page, base }) => {
    await open(page, base);
    await pill(page).waitFor();
    await publishStatus(page, status({ cpuPercent: 99 }));
    await until(page, "document.querySelector('[aria-controls=\"island-panel\"]')?.dataset.alert === 'cpu'");
    await takeoverGone(page);
    const seen = [];
    for (let width = 1400; width >= 760; width -= 20) {
      await page.setViewportSize({ width, height: 120 });
      await settle(page, 140);
      seen.push(await page.evaluate(() => {
        const capsule = document.querySelector('.top-bar-island-capsule');
        const main = document.querySelector('[aria-controls="island-panel"]');
        return {
          tier: capsule?.dataset.tier ?? null, crowded: capsule?.hasAttribute('data-crowded') ?? false,
          hidden: !capsule || getComputedStyle(capsule).display === 'none' || getComputedStyle(capsule).visibility === 'hidden',
          icons: main?.querySelectorAll('svg.top-bar-island-alert-icon').length ?? 0,
          pips: main?.querySelectorAll('.top-bar-island-pips i').length ?? 0,
          glance: main?.querySelector('.top-bar-island-glance')?.textContent.trim().length ?? 0
        };
      }));
      seen[seen.length - 1].width = width;
    }
    const order = { full: 0, compact: 1, minimal: 2 };
    assert.equal(seen[0].tier, 'full', 'a wide bar is Full');
    let last = -1;
    for (const row of seen) {
      assert.ok(row.tier in order, 'data-tier is full|compact|minimal at ' + row.width + ': ' + row.tier);
      assert.ok(order[row.tier] >= last, 'tiers never get fuller as the bar narrows (' + row.width + ': ' + row.tier + ')');
      last = order[row.tier];
      if (row.crowded) assert.equal(row.tier, 'minimal', 'the crowded hide comes only after Minimal (' + row.width + ')');
      if (!row.hidden) assert.equal(row.icons, 1, 'the alert icon is dropped last (' + row.width + ')');
      if (row.tier === 'full' && !row.hidden) { assert.equal(row.pips, 3); assert.ok(row.glance > 0); }
      if (row.tier === 'compact' && !row.hidden) assert.equal(row.pips, 3, 'compact keeps the pips');
      if (row.tier === 'minimal' && !row.hidden) { assert.equal(row.pips, 0, 'minimal has no pips'); assert.equal(row.glance, 0, 'minimal has no glance text'); }
    }
    const tiers = new Set(seen.filter((row) => !row.hidden).map((row) => row.tier));
    assert.ok(tiers.has('compact') && tiers.has('minimal'), 'both reduced tiers occur before the hide: ' + JSON.stringify([...tiers]));
  });
});

test('reduced motion: paging, takeover and the end nudge start no animation or transition', async () => {
  await withFixture(BAR, 'reduced-motion', BAR_VIEWPORT, async ({ page, base }) => {
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await open(page, base);
    await pill(page).waitFor();
    const running = () => page.locator(CAPSULE).evaluate((element) => element.getAnimations({ subtree: true }).filter((a) => a.playState === 'running' && (a.effect?.getComputedTiming().activeDuration ?? 0) > 0).length);
    await pill(page).focus();
    await page.keyboard.press('ArrowRight');
    await waitPage(page, 'weather');
    assert.equal(await running(), 0, 'page change swaps instantly');
    await page.keyboard.press('ArrowRight'); // end nudge is off
    assert.equal(await running(), 0, 'no 2px nudge');
    await publishStatus(page, status({ cpuPercent: 95 }));
    await until(page, "document.querySelector('.top-bar-island-capsule')?.hasAttribute('data-takeover')");
    assert.equal((await page.locator('.top-bar-island-takeover').innerText()).trim(), 'CPU high', 'the takeover text is content, not motion');
    assert.equal(await running(), 0);
    const durations = await page.locator(CAPSULE).evaluate((element) => [element, ...element.querySelectorAll('*')].map((node) => getComputedStyle(node).transitionDuration.split(',').map((value) => parseFloat(value))).flat());
    assert.ok(durations.every((value) => !(value > 0.001)), 'no transition duration under reduced motion: ' + durations.join(','));
    await takeoverGone(page);
  });
});

test('forced colors: washes hidden, ButtonFace/ButtonText capsule, Mark alert outline, pips in system colours', async () => {
  await withFixture(BAR, 'forced-colors', { contextOptions: { viewport: { width: 1400, height: 120 }, forcedColors: 'active' } }, async ({ page, base }) => {
    await open(page, base);
    await pill(page).waitFor();
    await publishStatus(page, status({ cpuPercent: 95 }));
    await until(page, "document.querySelector('[aria-controls=\"island-panel\"]')?.dataset.alert === 'cpu'");
    await takeoverGone(page);
    const probe = (color, property) => page.evaluate(([name, prop]) => { const el = document.createElement('i'); el.style[prop] = name; document.body.append(el); const value = getComputedStyle(el)[prop === 'color' ? 'color' : 'backgroundColor']; el.remove(); return value; }, [color, property]);
    const buttonText = await probe('ButtonText', 'color');
    const grayText = await probe('GrayText', 'color');
    const mark = await probe('Mark', 'color');
    const buttonFace = await probe('ButtonFace', 'backgroundColor');
    const result = await page.evaluate(() => {
      const capsule = document.querySelector('.top-bar-island-capsule');
      const main = document.querySelector('[aria-controls="island-panel"]');
      const style = (element) => getComputedStyle(element);
      const painted = Array.from(capsule.querySelectorAll('*')).filter((node) => !(node instanceof SVGElement) && !node.closest('.top-bar-island-pips') && style(node).backgroundImage.includes('gradient'))
        .filter((node) => style(node).display !== 'none' && style(node).visibility !== 'hidden' && Number(style(node).opacity) > 0);
      const pips = Array.from(document.querySelectorAll('.top-bar-island-pips i')).map((pip) => ({ active: pip.hasAttribute('data-active') && pip.getAttribute('data-active') !== 'false', background: style(pip).backgroundColor }));
      const outlined = [capsule, main].some((node) => (style(node).outlineStyle !== 'none' && parseFloat(style(node).outlineWidth) === 2 ? style(node).outlineColor : style(node).borderTopWidth === '2px' ? style(node).borderTopColor : null) !== null);
      const outlineColors = [capsule, main].map((node) => (style(node).outlineStyle !== 'none' && parseFloat(style(node).outlineWidth) === 2 ? style(node).outlineColor : style(node).borderTopWidth === '2px' ? style(node).borderTopColor : null));
      return { painted: painted.length, pips, outlined, outlineColors, face: style(capsule).backgroundColor, text: style(main).color };
    });
    assert.equal(result.painted, 0, 'no wash gradient is painted');
    assert.equal(result.face, buttonFace, 'capsule is ButtonFace');
    assert.equal(result.text, buttonText, 'text is ButtonText');
    assert.ok(result.outlined && result.outlineColors.includes(mark), 'alert has a 2px Mark outline: ' + JSON.stringify(result.outlineColors));
    assert.equal(result.pips.find((pip) => pip.active).background, buttonText, 'active pip is ButtonText');
    assert.equal(result.pips.find((pip) => !pip.active).background, grayText, 'other pips are GrayText');
    await shot(page, 'pill-forced-colors');
  });
});

// ------------------------------------------------------------------------------------------------ collision handling

const manyPins = (count) => Array.from({ length: count }, (_, index) => ({
  id: `pin-${index}`,
  name: `A long pinned folder name number ${index}`,
  path: `C:\Projects\clients\long-folder-name-${index}`
}));
const publishPins = (page, pins) => page.evaluate((value) => window.fixture.publishPins(value), pins);
const railBox = (page) => page.evaluate(() => {
  const r = document.querySelector('.top-bar .rail-wrap').getBoundingClientRect();
  return { left: r.left, right: r.right };
});
const pillBox = (page) => pill(page).evaluate((element) => {
  const r = element.getBoundingClientRect();
  return { left: r.left, right: r.right, cx: (r.left + r.right) / 2, cy: (r.top + r.bottom) / 2 };
});
const topAtPillCenter = (page) => page.evaluate(() => {
  const target = document.querySelector('[aria-controls="island-panel"]');
  const r = target.getBoundingClientRect();
  const hit = document.elementFromPoint((r.left + r.right) / 2, (r.top + r.bottom) / 2);
  return { isPill: hit === target || target.contains(hit), tag: hit?.tagName ?? null };
});

test('many long pins scroll inside a rail capped before the pill, and the pill stays visible and clickable', async () => {
  await withFixture(BAR, 'rail-cap', BAR_VIEWPORT, async ({ page, base }) => {
    await open(page, base);
    await pill(page).waitFor();
    await publishPins(page, manyPins(12));
    await until(page, "document.querySelectorAll('.top-bar .rail-wrap').length > 0 && !!document.querySelector('.top-bar .rail-wrap').style.getPropertyValue('--top-bar-island-rail-limit')");
    assert.equal(await pill(page).isVisible(), true);
    assert.equal(await pillAttr(page, 'data-crowded'), null);
    const rail = await railBox(page);
    const target = await pillBox(page);
    assert.ok(rail.right <= target.left - 3, `rail right ${rail.right} must end before pill left ${target.left}`);
    assert.equal((await topAtPillCenter(page)).isPill, true, 'the pill, not a pin, is on top at its center');
    await shot(page, 'rail-capped');
  });
});

test('a narrow bar hides the pill whole so clicks reach the controls underneath', async () => {
  await withFixture(BAR, 'crowded', { contextOptions: { viewport: { width: 900, height: 120 } } }, async ({ page, base }) => {
    await open(page, base);
    await until(page, "document.querySelector('[aria-controls=\"island-panel\"]')?.hasAttribute('data-crowded')");
    // getByRole skips hidden elements, so read the node directly.
    assert.equal(await page.evaluate(() => getComputedStyle(document.querySelector('[aria-controls="island-panel"]')).visibility), 'hidden');
    assert.equal((await topAtPillCenter(page)).isPill, false, 'a control under the pill receives the click');
    await shot(page, 'crowded-900');
  });
});

test('widening the bar brings the pill back', async () => {
  await withFixture(BAR, 'uncrowd', { contextOptions: { viewport: { width: 900, height: 120 } } }, async ({ page, base }) => {
    await open(page, base);
    await until(page, "document.querySelector('[aria-controls=\"island-panel\"]')?.hasAttribute('data-crowded')");
    await page.setViewportSize({ width: 1280, height: 120 });
    await until(page, "document.querySelector('[aria-controls=\"island-panel\"]') && !document.querySelector('[aria-controls=\"island-panel\"]').hasAttribute('data-crowded')");
    assert.equal(await pill(page).evaluate((element) => getComputedStyle(element).visibility), 'visible');
    assert.equal(await pill(page).isVisible(), true);
    assert.equal((await topAtPillCenter(page)).isPill, true);
  });
});

test('hiding the pill at a very narrow width releases the rail cap and widening restores it', async () => {
  await withFixture(BAR, 'cap-narrow-roundtrip', BAR_VIEWPORT, async ({ page, base }) => {
    const limit = "document.querySelector('.top-bar .rail-wrap')?.style.getPropertyValue('--top-bar-island-rail-limit')";
    await open(page, base);
    await pill(page).waitFor();
    await publishPins(page, manyPins(12));
    await until(page, `!!${limit}`);
    await page.setViewportSize({ width: 560, height: 120 });
    await until(page, `!${limit}`);
    assert.equal(await page.evaluate(() => getComputedStyle(document.querySelector('[aria-controls="island-panel"]')).display), 'none');
    await page.setViewportSize({ width: 1280, height: 120 });
    await until(page, `!!${limit} && !document.querySelector('[aria-controls="island-panel"]').hasAttribute('data-crowded')`);
    assert.equal(await pill(page).isVisible(), true);
    assert.equal(await pillAttr(page, 'data-crowded'), null);
    const rail = await railBox(page);
    const target = await pillBox(page);
    assert.ok(rail.right <= target.left - 3, 'the cap is back in force');
  });
});

test('with the island off the pin rail is not capped', async () => {
  await withFixture(BAR, 'rail-uncapped', BAR_VIEWPORT, async ({ page, base }) => {
    await open(page, base);
    await publishPins(page, manyPins(12));
    await until(page, "!!document.querySelector('.top-bar .rail-wrap')?.style.getPropertyValue('--top-bar-island-rail-limit')");
    await page.evaluate(() => window.fixture.setMediaWidget(false));
    await until(page, "!document.querySelector('[aria-controls=\"island-panel\"]')");
    await until(page, "!document.querySelector('.top-bar .rail-wrap').style.getPropertyValue('--top-bar-island-rail-limit')");
    assert.equal(await page.evaluate(() => document.querySelector('.top-bar .rail-wrap').getAttribute('style')?.includes('--top-bar-island-rail-limit') ?? false), false);
  });
});

// ---------------------------------------------------------------------------------------------------- the panel window

const dialog = (page) => page.getByRole('dialog', { name: 'Island hub' });
const ring = (page, kind) => page.getByTestId(`island-ring-${kind}`);
const transport = (page, name) => dialog(page).getByRole('button', { name, exact: true });
const panelShot = async (page, name) => {
  mkdirSync(resultsPath('island-panel'), { recursive: true });
  await page.screenshot({ path: resultsPath('island-panel', `${name}.png`) });
};

test('panel: media card and CPU/RAM rings render from the feeds', async () => {
  await withFixture(PANEL, 'render', PANEL_VIEWPORT, async ({ page, base }) => {
    await open(page, base);
    await dialog(page).waitFor();
    const text = await dialog(page).innerText();
    for (const expected of ['Song', 'Artist', 'Album', 'Spotify']) assert.ok(text.includes(expected), expected);
    assert.equal((await page.getByTestId('island-art').innerText()).trim(), 'S');
    assert.match(await ring(page, 'cpu').innerText(), /CPU[\s\S]*23%/);
    assert.match(await ring(page, 'ram').innerText(), /RAM[\s\S]*41%/);
    assert.equal(await ring(page, 'cpu').locator('svg').count() > 0, true);
    assert.equal(await page.evaluate(() => document.documentElement.scrollWidth > document.documentElement.clientWidth), false, 'no horizontal overflow');
    await panelShot(page, 'panel-default');
  });
});

test('panel: empty state, alert rings and an unavailable metric', async () => {
  await withFixture(PANEL, 'empty-alert', PANEL_VIEWPORT, async ({ page, base }) => {
    await open(page, base, '?empty=1&cpu=85&mem=null');
    await dialog(page).waitFor();
    await page.getByText('Nothing playing').waitFor();
    assert.equal(await transport(page, 'Next track').count(), 0);
    assert.equal(await ring(page, 'cpu').getAttribute('data-alert'), 'true', '85 alerts');
    assert.match(await ring(page, 'ram').innerText(), /—/);
    assert.match((await ring(page, 'ram').innerText()).toLowerCase(), /unavailable/);
    assert.equal(await ring(page, 'ram').getAttribute('data-alert'), null);
    await publishStatus(page, status({ cpuPercent: 84, memoryPercent: 90 }));
    await until(page, "document.querySelector('[data-testid=\"island-ring-ram\"]')?.getAttribute('data-alert') === 'true'");
    assert.equal(await ring(page, 'cpu').getAttribute('data-alert'), null, '84 does not alert');
    await panelShot(page, 'panel-empty-alert');
  });
});

test('panel: transport buttons send the exact IPC, follow capability flags and the next frame', async () => {
  await withFixture(PANEL, 'transport', PANEL_VIEWPORT, async ({ page, base }) => {
    await open(page, base);
    await transport(page, 'Previous track').click();
    await transport(page, 'Pause').click();
    await transport(page, 'Next track').click();
    await until(page, "window.fixture.calls('media_control').length === 3");
    assert.deepEqual(await calls(page, 'media_control'), [{ action: 'previous' }, { action: 'playPause' }, { action: 'next' }]);
    assert.equal(await transport(page, 'Pause').count(), 1, 'label waits for the next frame');
    await publishMedia(page, session({ status: 'paused', canNext: false, canPrevious: false }));
    await until(page, "[...document.querySelectorAll('[role=\"dialog\"] button')].some((b) => (b.getAttribute('aria-label') ?? b.textContent.trim()) === 'Play')");
    assert.equal(await transport(page, 'Next track').isDisabled(), true);
    assert.equal(await transport(page, 'Previous track').isDisabled(), true);
    assert.equal(await transport(page, 'Play').isDisabled(), false);
    await transport(page, 'Next track').click({ force: true });
    await settle(page);
    assert.equal((await calls(page, 'media_control')).length, 3, 'disabled buttons send nothing');
    await transport(page, 'Play').focus();
    await page.keyboard.press('Enter');
    await until(page, "window.fixture.calls('media_control').length === 4");
  });
});

test('panel: a failing media_control is swallowed and the panel stays usable', async () => {
  await withFixture(PANEL, 'control-fails', PANEL_VIEWPORT, async ({ page, base }) => {
    const errors = [];
    page.on('pageerror', (error) => errors.push(String(error)));
    await open(page, base, '?controlFails=1');
    await transport(page, 'Next track').click();
    await until(page, "window.fixture.calls('media_control').length === 1");
    await settle(page);
    assert.deepEqual(errors, []);
    assert.equal(await transport(page, 'Next track').isDisabled(), false);
  });
});

test('panel: Escape asks the shell to hide it, from the dialog and from a focused button', async () => {
  await withFixture(PANEL, 'escape', PANEL_VIEWPORT, async ({ page, base }) => {
    await open(page, base);
    await dialog(page).waitFor();
    await transport(page, 'Next track').focus();
    await page.keyboard.press('Escape');
    await until(page, "window.fixture.calls('hide_island_panel').length === 1");
    await page.keyboard.press('a');
    await settle(page);
    assert.equal((await calls(page, 'hide_island_panel')).length, 1);
  });
});

test('panel: feeds are held only while open and released when the window closes', async () => {
  await withFixture(PANEL, 'subscriptions', PANEL_VIEWPORT, async ({ page, base }) => {
    await open(page, base);
    await until(page, "window.fixture.subscribers('media') === 1 && window.fixture.subscribers('system-status') === 1");
    await page.evaluate(() => window.fixture.closed());
    await until(page, "window.fixture.subscribers('media') === 0 && window.fixture.subscribers('system-status') === 0");
    await page.evaluate(() => window.fixture.open());
    await until(page, "window.fixture.subscribers('media') === 1 && window.fixture.subscribers('system-status') === 1");
  });
});

test('panel: hostile and very long track text stays text and never overflows the 380px window', async () => {
  await withFixture(PANEL, 'hostile-long', PANEL_VIEWPORT, async ({ page, base }) => {
    await open(page, base);
    await dialog(page).waitFor();
    await publishMedia(page, session({ title: '<img src=x onerror=alert(1)>' + 'T'.repeat(300), artist: 'A'.repeat(300), album: 'B'.repeat(300) }));
    await until(page, "document.body.innerText.includes('<img')");
    assert.equal(await dialog(page).locator('img').count(), 0);
    const overflow = await page.evaluate(() => ({
      x: document.documentElement.scrollWidth > document.documentElement.clientWidth,
      y: document.documentElement.scrollHeight > document.documentElement.clientHeight + 1
    }));
    assert.equal(overflow.x, false, 'no horizontal overflow');
    assert.equal(overflow.y, false, 'the 380x600 window still fits (title is clamped)');
    for (const name of ['Previous track', 'Pause', 'Next track']) assert.equal(await transport(page, name).isVisible(), true, name);
    await panelShot(page, 'panel-long-title');
  });
});

test('panel: forced 2x scale (the other half of the DPI matrix) still fits without scrolling', async () => {
  await withFixture(PANEL, 'dpr-2', { contextOptions: { viewport: { width: 380, height: 600 }, deviceScaleFactor: 2 } }, async ({ page, base }) => {
    await open(page, base);
    await dialog(page).waitFor();
    assert.equal(await page.evaluate(() => document.documentElement.scrollHeight > document.documentElement.clientHeight + 1), false);
    assert.equal(await page.evaluate(() => document.documentElement.scrollWidth > document.documentElement.clientWidth), false);
  });
});

// ------------------------------------------------------------------------------------- D1 duotone panel (art, icon, strip)
// Contract: tests/components/island-panel-duotone.test.ts (DOM + feed lifecycle). Here: what only a real engine can prove.
const ICON_URL = `http://icon.localhost/${'a'.repeat(32)}`;
const ART_URL = `http://icon.localhost/${'0123456789abcdef'.repeat(2)}`;
const ART_QUERY = '?art=1';
const strip = (page) => page.getByTestId('island-waveform');
const BAR_SELECTOR = '[data-testid="island-waveform"] i';
const peak = (page, value) => page.evaluate((v) => window.fixture.publishPeak(v), value);
const subscribers = (page, topic) => page.evaluate((name) => window.fixture.subscribers(name), topic);
const openPanel = async (page, base, query = ART_QUERY) => {
  await open(page, base, query);
  await dialog(page).waitFor();
  await strip(page).waitFor();
};
const layout = (page) => page.evaluate((barSelector) => {
  const box = (element) => {
    const r = element.getBoundingClientRect();
    return { left: r.left, right: r.right, top: r.top, bottom: r.bottom, width: r.width, height: r.height, cx: (r.left + r.right) / 2 };
  };
  const one = (selector) => { const element = document.querySelector(selector); return element ? box(element) : null; };
  const toggle = Array.from(document.querySelectorAll('button')).find((button) => button.getAttribute('aria-label') === 'Pause' || button.getAttribute('aria-label') === 'Play');
  return {
    panel: one('[role="dialog"]'),
    strip: one('[data-testid="island-waveform"]'),
    bars: Array.from(document.querySelectorAll(barSelector)).map(box),
    transport: one('.island-transport'),
    toggle: toggle ? box(toggle) : null,
    meta: one('.island-media-meta'),
    art: one('[data-testid="island-art"]'),
    viewport: { width: window.innerWidth, height: window.innerHeight }
  };
}, BAR_SELECTOR);
// Opacity of an element up to (excluding) the dialog: what the strip itself contributes, not the panel enter motion.
const effectiveOpacity = (page, selector) => page.evaluate((query) => {
  let element = document.querySelector(query);
  const dialogElement = document.querySelector('[role="dialog"]');
  let value = 1;
  while (element && element !== dialogElement) { value *= Number(getComputedStyle(element).opacity); element = element.parentElement; }
  return value;
}, selector);
const barHeights = (page) => layout(page).then((geometry) => geometry.bars.map((bar) => bar.height));
// A2: the wave is ambient behind the hero (no own row): centred on the panel axis, inside the panel, PANEL_WAVEFORM_BARS (48) bars
// running left to right and filling the strip.
const WAVE_BARS = 48;
const assertCentredStrip = (geometry, label) => {
  const { panel, strip: stripBox, bars } = geometry;
  assert.ok(stripBox && stripBox.width > 0 && stripBox.height > 0, `${label}: wave is rendered`);
  assert.ok(Math.abs(stripBox.cx - panel.cx) <= 2, `${label}: wave centre ${stripBox.cx} vs panel centre ${panel.cx}`);
  assert.ok(stripBox.left >= panel.left - 0.5 && stripBox.right <= panel.right + 0.5, `${label}: wave stays inside the panel`);
  assert.ok(stripBox.width >= panel.width * 0.5, `${label}: wave is wide enough to read as a timeline (${stripBox.width})`);
  assert.equal(bars.length, WAVE_BARS, `${label}: exactly ${WAVE_BARS} bars`);
  assert.ok(bars.every((bar) => bar.width > 0), `${label}: every bar has width`);
  for (let i = 1; i < bars.length; i += 1) assert.ok(bars[i].left >= bars[i - 1].left, `${label}: bars run left to right`);
  assert.ok(bars[0].left >= stripBox.left - 0.5 && bars[WAVE_BARS - 1].right <= stripBox.right + 0.5, `${label}: bars fill the wave`);
  assert.ok(Math.abs((bars[0].left + bars[WAVE_BARS - 1].right) / 2 - panel.cx) <= 3, `${label}: the bars themselves are centred`);
};

test('panel D1: art session renders backdrop, art tile, source icon, a centred 48-bar wave and no green dot in 380x600', async () => {
  await withFixture(PANEL, 'd1-art', PANEL_VIEWPORT, async ({ page, base }) => {
    await openPanel(page, base);
    await page.waitForFunction(() => Array.from(document.images).every((image) => image.complete));
    const backdrop = page.getByTestId('island-backdrop');
    await backdrop.waitFor();
    assert.equal(await backdrop.getAttribute('data-art'), 'image');
    const geometry = await layout(page);
    const back = await backdrop.boundingBox();
    assert.ok(back.width >= geometry.panel.width - 2 && back.height >= geometry.panel.height - 2, `backdrop covers the panel (${back.width}x${back.height})`);
    assert.equal(await page.locator('feColorMatrix').count() > 0 && await page.locator('feComponentTransfer').count() > 0, true, 'gradient-map SVG filter present');

    const tile = page.getByTestId('island-art').locator('img');
    assert.equal(await tile.getAttribute('src'), ART_URL);
    assert.equal(await tile.evaluate((image) => image.naturalWidth > 0), true, 'art loaded');
    const tileBox = await page.getByTestId('island-art').boundingBox();
    assert.ok(Math.abs(tileBox.width - tileBox.height) <= 1 && tileBox.width >= 96 && tileBox.width <= 128, `tall-layout square art tile, 96-128px (${tileBox.width}x${tileBox.height})`);

    const icon = dialog(page).locator('img.island-media-app-icon');
    assert.equal(await icon.getAttribute('src'), ICON_URL);
    assert.equal(await icon.getAttribute('alt'), '');
    assert.equal(await icon.evaluate((image) => image.naturalWidth > 0), true, 'icon loaded');
    const iconBox = await icon.boundingBox();
    assert.ok(Math.abs(iconBox.width - 16) <= 0.5 && Math.abs(iconBox.height - 16) <= 0.5, `16px icon (${iconBox.width}x${iconBox.height})`);
    const nameBox = await dialog(page).getByText('Spotify', { exact: true }).boundingBox();
    assert.ok(iconBox.x + iconBox.width <= nameBox.x + 0.5, 'icon sits before the app name');

    const dot = await page.evaluate(() => {
      const app = document.querySelector('.island-media-app');
      if (!app) return { missing: true };
      const before = getComputedStyle(app, '::before');
      return { missing: false, content: before.content, display: before.display, playing: app.classList.contains('is-playing') };
    });
    assert.ok(dot.missing || ['none', 'normal'].includes(dot.content) || dot.display === 'none', `no ::before dot (${JSON.stringify(dot)})`);
    assert.equal(dot.playing ?? false, false, 'no is-playing marker');
    assert.equal(await dialog(page).getByText('Paused', { exact: true }).count(), 0, 'playing shows no Paused word');

    assertCentredStrip(geometry, 'art');
    assert.equal(await page.evaluate(() => document.documentElement.scrollHeight > document.documentElement.clientHeight + 1), false, 'fits 600px without scrolling');
    assert.equal(await page.evaluate(() => document.documentElement.scrollWidth > document.documentElement.clientWidth), false);
    for (const name of ['Previous track', 'Pause', 'Next track']) assert.equal(await transport(page, name).isVisible(), true, name);
    const title = await page.evaluate(() => getComputedStyle(document.querySelector('.island-media-title')).color.match(/\d+/g).slice(0, 3).map(Number));
    assert.ok(title.every((channel) => channel >= 235), `title text is white-ish over the backdrop (${title})`);
    await panelShot(page, 'd1-art-live');
  });
});

test('panel D1: the wave is centred and 48 bars wide in every state (no art, icon only, paused, empty-to-playing)', async () => {
  for (const [name, query] of [['app-fallback', ''], ['icon-only', '?icon=1'], ['paused', '?art=1&paused=1']]) {
    await withFixture(PANEL, `d1-centred-${name}`, PANEL_VIEWPORT, async ({ page, base }) => {
      await openPanel(page, base, query);
      assertCentredStrip(await layout(page), name);
    });
  }
  await withFixture(PANEL, 'd1-centred-from-empty', PANEL_VIEWPORT, async ({ page, base }) => {
    await open(page, base, '?empty=1');
    await dialog(page).waitFor();
    await page.getByText('Nothing playing').waitFor();
    assert.equal(await strip(page).count(), 0, 'no strip for Nothing playing');
    assert.equal(await page.getByTestId('island-backdrop').count(), 0, 'no backdrop for Nothing playing');
    await publishMedia(page, session({ appIconUrl: ICON_URL, artUrl: ART_URL, artPalette: { dominant: '#e8553a', secondary: '#1a3c8f' } }));
    await strip(page).waitFor();
    assertCentredStrip(await layout(page), 'from-empty');
  });
});

test('panel D1: no-art fallback shows the duotone app backdrop with the initial tile; icon-only shows the icon tile', async () => {
  await withFixture(PANEL, 'd1-no-art', PANEL_VIEWPORT, async ({ page, base }) => {
    await openPanel(page, base, '');
    const backdrop = page.getByTestId('island-backdrop');
    await backdrop.waitFor();
    assert.equal(await backdrop.getAttribute('data-art'), 'app');
    assert.equal((await page.getByTestId('island-art').innerText()).trim(), 'S');
    assert.equal(await dialog(page).locator('img.island-media-app-icon').count(), 0);
    const box = await backdrop.boundingBox();
    assert.ok(box.width > 300 && box.height > 200, 'the app backdrop still fills the panel');
    await panelShot(page, 'd1-app-fallback');
  });
  await withFixture(PANEL, 'd1-icon-only', PANEL_VIEWPORT, async ({ page, base }) => {
    await openPanel(page, base, '?icon=1');
    assert.equal(await page.getByTestId('island-backdrop').getAttribute('data-art'), 'app');
    assert.equal(await page.getByTestId('island-art').locator('img').getAttribute('src'), ICON_URL);
    assert.equal(await dialog(page).locator('img.island-media-app-icon').getAttribute('src'), ICON_URL);
  });
});

test('panel D1: live bars grow from the right, stay bottom-anchored and older bars fade', async () => {
  await withFixture(PANEL, 'd1-live', PANEL_VIEWPORT, async ({ page, base }) => {
    await openPanel(page, base);
    await until(page, "window.fixture.subscribers('audio-peak') === 1");
    await peak(page, 0);
    await until(page, "document.querySelector('[data-testid=\"island-waveform\"]').getAttribute('data-waveform') === 'live'");
    await peak(page, 1);
    await page.waitForFunction((selector) => { const found = document.querySelectorAll(selector); return found[found.length - 1].getBoundingClientRect().height > found[0].getBoundingClientRect().height + 2; }, BAR_SELECTOR, { timeout: 5000 });
    const { bars } = await layout(page);
    assert.ok(bars[bars.length - 1].height > bars[0].height, 'newest bar is the tallest slot');
    const min = Math.min(...bars.map((bar) => bar.height));
    assert.ok(min > 0, 'idle bars keep a visible floor (min scale 0.16)');
    for (const bar of bars) assert.ok(Math.abs(bar.bottom - bars[0].bottom) <= 0.75, `bottom-anchored (${bar.bottom} vs ${bars[0].bottom})`);
    // A2: bars no longer fade by age; the played/preview tint (data-tint) carries the progress.
    assert.equal(await page.locator(`${BAR_SELECTOR}[data-tint]`).count(), 48, 'every bar carries data-tint');
    const fill = await page.evaluate((selector) => getComputedStyle(document.querySelectorAll(selector)[47]).backgroundColor, BAR_SELECTOR);
    assert.doesNotMatch(fill, /rgba\(0, 0, 0, 0\)|transparent/, 'bars are painted (accent colour)');
    const motion = await page.evaluate((selector) => { const style = getComputedStyle(document.querySelectorAll(selector)[47]); return { property: style.transitionProperty, duration: style.transitionDuration, timing: style.transitionTimingFunction }; }, BAR_SELECTOR);
    assert.match(motion.property, /transform/, 'bars animate transform');
    assert.doesNotMatch(motion.property, /(width|height|left|top)|^all$/, 'never layout properties');
    assert.equal(motion.duration.split(',')[0].trim(), '0.05s', '50ms press token');
    assert.match(motion.timing, /linear/);
    await panelShot(page, 'd1-live-bars');
  });
});

test('panel D1: pausing settles the wave toward the floor, shows Paused, releases the peak feed; resuming restarts it', async () => {
  await withFixture(PANEL, 'd1-pause', PANEL_VIEWPORT, async ({ page, base }) => {
    await openPanel(page, base);
    await until(page, "window.fixture.subscribers('audio-peak') === 1");
    for (const value of [0.1, 1, 0.4, 0.8]) await peak(page, value);
    await until(page, "document.querySelector('[data-testid=\"island-waveform\"]').getAttribute('data-waveform') === 'live'");
    await settle(page, 200);
    const playingTallest = Math.max(...await barHeights(page));
    const playingOpacity = await effectiveOpacity(page, `${BAR_SELECTOR}:last-child`);
    await publishMedia(page, session({ status: 'paused', appIconUrl: ICON_URL, artUrl: ART_URL, artPalette: { dominant: '#e8553a', secondary: '#1a3c8f' } }));
    await until(page, "document.querySelector('[data-testid=\"island-waveform\"]').getAttribute('data-state') === 'paused'");
    assert.equal(await strip(page).getAttribute('data-waveform'), 'static');
    await until(page, "window.fixture.subscribers('audio-peak') === 0");
    assert.equal(await dialog(page).getByText('Paused', { exact: true }).isVisible(), true, 'the word Paused');
    assert.equal(await dialog(page).locator('.island-media-state:not(.island-media-live)').count(), 1);
    await settle(page, 400);
    const pausedOpacity = await effectiveOpacity(page, `${BAR_SELECTOR}:last-child`);
    assert.ok(pausedOpacity < playingOpacity - 0.05, `paused strip is dimmed (${pausedOpacity} < ${playingOpacity})`);
    // A2 "settle": the bars sink toward the low floor (scale 0.16) instead of freezing; later peaks are ignored.
    await page.waitForFunction((args) => {
      const found = Array.from(document.querySelectorAll(args.selector)).map((bar) => bar.getBoundingClientRect().height);
      return Math.max(...found) < args.tallest * 0.5;
    }, { selector: BAR_SELECTOR, tallest: playingTallest }, { timeout: 5000 });
    let settled = await barHeights(page);
    for (let attempt = 0; attempt < 40; attempt += 1) {
      await settle(page, 100);
      const next = await barHeights(page);
      const done = next.every((height, index) => Math.abs(height - settled[index]) <= 0.25);
      settled = next;
      if (done) break;
    }
    await peak(page, 0.9);
    await peak(page, 0.9);
    await settle(page, 200);
    const later = await barHeights(page);
    settled.forEach((height, index) => assert.ok(Math.abs(height - later[index]) <= 1, `bar ${index} stays on the floor while paused`));
    assert.equal(settled.length, 48);
    assert.ok(Math.min(...settled) > 0, 'the floor keeps a visible height');
    await panelShot(page, 'd1-paused');
    await publishMedia(page, session({ status: 'playing', appIconUrl: ICON_URL, artUrl: ART_URL, artPalette: { dominant: '#e8553a', secondary: '#1a3c8f' } }));
    await until(page, "window.fixture.subscribers('audio-peak') === 1");
    assert.equal(await dialog(page).locator('.island-media-state:not(.island-media-live)').count(), 0, 'Paused word gone');
    await until(page, "document.querySelector('[data-testid=\"island-waveform\"]').getAttribute('data-state') === 'playing'");
  });
});

test('panel D1: audio-peak is held only while open and playing, and a feed error leaves the strip idle', async () => {
  await withFixture(PANEL, 'd1-subscriptions', PANEL_VIEWPORT, async ({ page, base }) => {
    await openPanel(page, base);
    await until(page, "window.fixture.subscribers('audio-peak') === 1");
    await page.evaluate(() => window.fixture.closed());
    await until(page, "window.fixture.subscribers('audio-peak') === 0 && window.fixture.subscribers('media') === 0");
    await page.evaluate(() => window.fixture.open());
    await until(page, "window.fixture.subscribers('audio-peak') === 1");
    await publishMedia(page, { session: null });
    await until(page, "window.fixture.subscribers('audio-peak') === 0");
    assert.equal(await strip(page).count(), 0);
    await publishMedia(page, session());
    await until(page, "window.fixture.subscribers('audio-peak') === 1");
    await page.evaluate(() => window.fixture.failPeak('failed'));
    await until(page, "document.querySelector('[data-testid=\"island-waveform\"]').getAttribute('data-waveform') === 'idle'");
    assert.equal(await dialog(page).getByRole('button', { name: 'Pause' }).isEnabled(), true, 'the panel keeps working');
  });
  await withFixture(PANEL, 'd1-paused-start', PANEL_VIEWPORT, async ({ page, base }) => {
    await openPanel(page, base, '?art=1&paused=1');
    await settle(page, 250);
    assert.equal(await subscribers(page, 'audio-peak'), 0, 'a paused session never starts the peak feed');
  });
});

test('panel D1: reduced motion never starts the peak feed and the strip stays static', async () => {
  await withFixture(PANEL, 'd1-reduced', { contextOptions: { viewport: { width: 380, height: 600 }, reducedMotion: 'reduce' } }, async ({ page, base }) => {
    await openPanel(page, base);
    await settle(page, 300);
    assert.equal(await subscribers(page, 'audio-peak'), 0);
    assert.equal(await strip(page).getAttribute('data-waveform'), 'static');
    assert.equal(await page.locator(BAR_SELECTOR).count(), 48);
    await peak(page, 1);
    await settle(page, 150);
    const heights = await barHeights(page);
    assert.ok(Math.max(...heights) - Math.min(...heights) <= 0.5, 'bars do not react to peaks under reduced motion');
  });
});

test('panel D1: forced colors hides the backdrop and keeps text and bars in system colours', async () => {
  await withFixture(PANEL, 'd1-forced-colors', { contextOptions: { viewport: { width: 380, height: 600 }, forcedColors: 'active' } }, async ({ page, base }) => {
    await openPanel(page, base);
    await page.getByTestId('island-backdrop').waitFor({ state: 'attached' });
    const backdropVisible = await page.getByTestId('island-backdrop').evaluate((element) => {
      const style = getComputedStyle(element);
      return style.display !== 'none' && style.visibility !== 'hidden' && Number(style.opacity) > 0;
    });
    assert.equal(backdropVisible, false, 'backdrop is hidden under forced colors');
    const colours = await page.evaluate((selector) => ({
      title: getComputedStyle(document.querySelector('.island-media-title')).color,
      bar: getComputedStyle(document.querySelectorAll(selector)[47]).backgroundColor
    }), BAR_SELECTOR);
    const canvasText = await page.evaluate(() => { const probe = document.createElement('i'); probe.style.color = 'CanvasText'; document.body.append(probe); const value = getComputedStyle(probe).color; probe.remove(); return value; });
    assert.equal(colours.title, canvasText, 'text is CanvasText');
    assert.equal(colours.bar, canvasText, 'bars are CanvasText');
  });
});

test('panel D1: a pure-white cover keeps every text region at >= 6:1 against white in the rendered pixels', async () => {
  await withFixture(PANEL, 'd1-white-cover', PANEL_VIEWPORT, async ({ page, context, base }) => {
    await context.route(new RegExp(`^${ART_URL.replaceAll('.', '\\.')}$`), (route) => route.fulfill({
      status: 200, contentType: 'image/png', headers: { 'Cache-Control': 'no-store' }, body: solidPng([255, 255, 255], 16)
    }));
    await openPanel(page, base, '?art=1&pal=white');
    await page.waitForFunction(() => Array.from(document.images).every((image) => image.complete));
    await settle(page, 700);
    const rects = await page.evaluate(() => {
      const take = (selector) => Array.from(document.querySelectorAll(selector)).map((element) => {
        const r = element.getBoundingClientRect();
        return { selector, x: Math.floor(r.left), y: Math.floor(r.top), w: Math.ceil(r.width), h: Math.ceil(r.height) };
      });
      return [
        ...take('.island-media-title'), ...take('.island-media-subtitle'), ...take('.island-media-app'),
        ...take('.island-ring-label'), ...take('.island-ring-value')
      ].filter((rect) => rect.w > 0 && rect.h > 0);
    });
    assert.ok(rects.length >= 5, `found the text regions (${rects.length})`);
    await panelShot(page, 'd1-white-cover');
    // Hide glyphs so only the backdrop behind them is measured.
    await page.addStyleTag({ content: '*, *::before, *::after { color: transparent !important; text-shadow: none !important; -webkit-text-fill-color: transparent !important; }' });
    await settle(page, 100);
    const shot = decodePng(await page.screenshot());
    let worst = Infinity;
    let where = '';
    for (const rect of rects) {
      for (let y = rect.y; y < Math.min(rect.y + rect.h, shot.height); y += 2) {
        for (let x = rect.x; x < Math.min(rect.x + rect.w, shot.width); x += 2) {
          const ratio = contrastWithWhite(shot.pixel(x, y));
          if (ratio < worst) { worst = ratio; where = `${rect.selector}@${x},${y}`; }
        }
      }
    }
    assert.ok(worst >= 6, `white text over the white-cover backdrop: worst contrast ${worst.toFixed(2)}:1 at ${where}`);
  });
});

// ------------------------------------------------------------------------------------------------ prev / next arrows
// docs/mockups/topbar-island-hub-pill-mockups.html direction D: hover-revealed chevrons beside the main button. Contract:
// `button.top-bar-island-arrow[data-dir=prev|next]` named "Previous island page" / "Next island page", siblings of the main button
// inside the capsule (DOM order play, prev, main, next, live region), opacity 0 until the capsule is :hover / :focus-within with an
// opacity-only reveal, width ALWAYS reserved, absent in the minimal tier, no transition under reduced motion, system colours when forced.

const prevArrow = (page) => page.getByRole('button', { name: 'Previous island page' });
const nextArrow = (page) => page.getByRole('button', { name: 'Next island page' });
const AWAY = { x: 6, y: 100 };
const arrowOpacity = (page) => page.evaluate(() => Array.from(document.querySelectorAll('button.top-bar-island-arrow')).map((arrow) => Number(getComputedStyle(arrow).opacity)));
const arrowRects = (page) => page.evaluate(() => Array.from(document.querySelectorAll('button.top-bar-island-arrow')).map((arrow) => { const r = arrow.getBoundingClientRect(); return { dir: arrow.dataset.dir, left: r.left, right: r.right, top: r.top, bottom: r.bottom, width: r.width, height: r.height }; }));

test('arrows: sibling buttons in order, named, clamped with aria-disabled, never nested or popup-flagged', async () => {
  await withFixture(BAR, 'arrows-structure', BAR_VIEWPORT, async ({ page, base }) => {
    await open(page, base);
    await pill(page).waitFor();
    assert.equal(await prevArrow(page).count(), 1);
    assert.equal(await nextArrow(page).count(), 1);
    const shape = await page.evaluate(() => {
      const capsule = document.querySelector('.top-bar-island-capsule');
      const main = document.querySelector('[aria-controls="island-panel"]');
      return {
        order: Array.from(capsule.children).map((el) => el.tagName === 'BUTTON' ? (el.dataset.dir ? 'arrow-' + el.dataset.dir : el.classList.contains('top-bar-island-play') ? 'play' : 'main') : el.className.includes('top-bar-island-live') ? 'live' : el.tagName.toLowerCase()).filter((name) => ['play', 'arrow-prev', 'main', 'arrow-next', 'live'].includes(name)),
        nested: main.querySelectorAll('button').length,
        popupAttrs: Array.from(document.querySelectorAll('button.top-bar-island-arrow')).map((arrow) => ['aria-controls', 'aria-haspopup', 'aria-expanded'].filter((name) => arrow.hasAttribute(name))),
        types: Array.from(document.querySelectorAll('button.top-bar-island-arrow')).map((arrow) => arrow.getAttribute('type')),
        controls: document.querySelectorAll('[aria-controls="island-panel"]').length
      };
    });
    assert.deepEqual(shape.order, ['play', 'arrow-prev', 'main', 'arrow-next', 'live']);
    assert.equal(shape.nested, 0);
    assert.deepEqual(shape.popupAttrs, [[], []]);
    assert.deepEqual(shape.types, ['button', 'button']);
    assert.equal(shape.controls, 1);
    assert.equal(await prevArrow(page).getAttribute('aria-disabled'), 'true', 'prev clamps on the first page');
    assert.notEqual(await nextArrow(page).getAttribute('aria-disabled'), 'true');
    assert.equal(await prevArrow(page).getAttribute('disabled'), null, 'aria-disabled, never the disabled attribute');
    await pill(page).focus();
    await page.keyboard.press('End');
    await waitPage(page, 'news');
    assert.equal(await nextArrow(page).getAttribute('aria-disabled'), 'true', 'next clamps on the last page');
    assert.notEqual(await prevArrow(page).getAttribute('aria-disabled'), 'true');
    assert.equal(await nextArrow(page).getAttribute('disabled'), null);
  });
});

test('arrows: hidden until hover or focus-within, opacity-only reveal, width always reserved', async () => {
  await withFixture(BAR, 'arrows-reveal', BAR_VIEWPORT, async ({ page, base }) => {
    await open(page, base);
    await pill(page).waitFor();
    await page.mouse.move(AWAY.x, AWAY.y);
    await until(page, "Array.from(document.querySelectorAll('button.top-bar-island-arrow')).length === 2 && Array.from(document.querySelectorAll('button.top-bar-island-arrow')).every((a) => Number(getComputedStyle(a).opacity) === 0)");
    await settle(page, 400); // pip width transition
    const restWidth = await capsuleWidth(page);
    const restRects = await arrowRects(page);
    assert.equal(restRects.length, 2);
    for (const rect of restRects) assert.ok(rect.width > 0 && rect.height > 0, 'a hidden arrow still reserves its box: ' + JSON.stringify(rect));
    const transitions = await page.evaluate(() => Array.from(document.querySelectorAll('button.top-bar-island-arrow')).map((arrow) => { const s = getComputedStyle(arrow); return { property: s.transitionProperty, display: s.display, visibility: s.visibility }; }));
    for (const t of transitions) {
      assert.notEqual(t.display, 'none', 'hidden by opacity, not display');
      assert.notEqual(t.visibility, 'hidden', 'hidden by opacity, not visibility');
      assert.ok(!/\b(all|width|max-width|margin|padding|flex|left|right)\b/.test(t.property), 'opacity-only reveal: ' + t.property);
    }

    await pill(page).hover();
    await until(page, "Array.from(document.querySelectorAll('button.top-bar-island-arrow')).every((a) => Number(getComputedStyle(a).opacity) === 1)");
    assert.equal(await capsuleWidth(page), restWidth, 'capsule width is identical hovered and not');
    assert.deepEqual(await arrowRects(page), restRects, 'arrow boxes do not move on reveal');
    await shot(page, 'pill-arrows-hover');

    await page.mouse.move(AWAY.x, AWAY.y);
    await until(page, "Array.from(document.querySelectorAll('button.top-bar-island-arrow')).every((a) => Number(getComputedStyle(a).opacity) === 0)");
    await pill(page).focus(); // :focus-within on the capsule reveals them without a pointer
    await until(page, "Array.from(document.querySelectorAll('button.top-bar-island-arrow')).every((a) => Number(getComputedStyle(a).opacity) === 1)");
    assert.equal(await capsuleWidth(page), restWidth, 'width unchanged under focus-within');
    await page.evaluate(() => document.activeElement.blur());
    await until(page, "Array.from(document.querySelectorAll('button.top-bar-island-arrow')).every((a) => Number(getComputedStyle(a).opacity) === 0)");
    await nextArrow(page).focus(); // focusing an arrow itself also reveals the pair
    assert.deepEqual(await arrowOpacity(page), [1, 1]);
  });
});

test('arrows: sit inside the capsule, left and right of the main button, without overlapping it or any bar control', async () => {
  await withFixture(BAR, 'arrows-geometry', BAR_VIEWPORT, async ({ page, base }) => {
    await open(page, base);
    await pill(page).waitFor();
    const g = await page.evaluate(() => {
      const box = (el) => { const r = el.getBoundingClientRect(); return { left: r.left, right: r.right, top: r.top, bottom: r.bottom, width: r.width, height: r.height }; };
      const capsule = document.querySelector('.top-bar-island-capsule');
      return {
        capsule: box(capsule), main: box(document.querySelector('[aria-controls="island-panel"]')),
        prev: box(document.querySelector('button.top-bar-island-arrow[data-dir="prev"]')),
        next: box(document.querySelector('button.top-bar-island-arrow[data-dir="next"]')),
        play: box(document.querySelector('button.top-bar-island-play')),
        others: Array.from(document.querySelectorAll('button, [role="group"]')).filter((el) => !capsule.contains(el)).map(box).filter((r) => r.width > 0 && r.height > 0),
        viewport: window.innerWidth
      };
    });
    const eps = 0.5;
    assert.ok(g.prev.left >= g.capsule.left - eps && g.next.right <= g.capsule.right + eps, 'arrows are inside the capsule');
    assert.ok(g.prev.right <= g.main.left + eps, 'prev sits left of the main button');
    assert.ok(g.next.left >= g.main.right - eps, 'next sits right of the main button');
    assert.ok(g.play.right <= g.prev.left + eps, 'play button leads, before prev');
    assert.ok(g.prev.width >= 8 && g.prev.height >= 8 && g.next.width >= 8 && g.next.height >= 8, 'arrows have a usable hit box');
    assert.ok(Math.abs((g.capsule.left + g.capsule.right) / 2 - g.viewport / 2) <= 1.5, 'capsule stays centered');
    for (const other of g.others) {
      for (const arrow of [g.prev, g.next]) {
        const overlap = arrow.left < other.right - eps && arrow.right > other.left + eps && arrow.top < other.bottom - eps && arrow.bottom > other.top + eps;
        assert.equal(overlap, false, 'arrow overlaps ' + JSON.stringify(other));
      }
    }
    // Hit-testing: the arrow centres are the arrows (not covered by the washes / main button).
    await pill(page).hover();
    const hits = await page.evaluate(() => ['prev', 'next'].map((dir) => {
      const arrow = document.querySelector('button.top-bar-island-arrow[data-dir="' + dir + '"]');
      const r = arrow.getBoundingClientRect();
      const hit = document.elementFromPoint((r.left + r.right) / 2, (r.top + r.bottom) / 2);
      return hit === arrow || arrow.contains(hit);
    }));
    assert.deepEqual(hits, [true, true]);
  });
});

test('arrows: clicking next / prev pages the pill and never opens the panel; ends nudge without a write', async () => {
  await withFixture(BAR, 'arrows-paging', BAR_VIEWPORT, async ({ page, base }) => {
    await open(page, base);
    await pill(page).waitFor();
    await pill(page).hover();
    await nextArrow(page).click();
    await waitPage(page, 'weather');
    assert.match(await pillAttr(page, 'aria-label'), /^Weather, 2 of 3: 18 degrees, cloudy\./);
    assert.equal(await activePip(page), 1);
    assert.deepEqual(await pageCalls(page), [{ page: 'weather' }]);
    await until(page, "document.querySelector('.top-bar-island-live')?.textContent.trim() === 'Weather, 2 of 3: 18 degrees, cloudy'");
    await nextArrow(page).click();
    await waitPage(page, 'news');
    assert.equal(await nextArrow(page).getAttribute('aria-disabled'), 'true');
    // Clamp: no wrap, no write, no new announcement, main button nudges toward the end.
    const liveBefore = (await page.locator('.top-bar-island-live').textContent()).trim();
    await nextArrow(page).click({ force: true }); // aria-disabled is not 'enabled' to Playwright
    await until(page, "document.querySelector('[aria-controls=\"island-panel\"]')?.dataset.nudge === 'end'");
    await settle(page);
    assert.equal(await capAttr(page, 'data-page'), 'news');
    assert.equal((await pageCalls(page)).length, 2, 'a clamped click is not a user step');
    assert.equal((await page.locator('.top-bar-island-live').textContent()).trim(), liveBefore);
    await prevArrow(page).click();
    await waitPage(page, 'weather');
    await prevArrow(page).click();
    await waitPage(page, 'media');
    await prevArrow(page).click({ force: true });
    await until(page, "document.querySelector('[aria-controls=\"island-panel\"]')?.dataset.nudge === 'start'");
    assert.equal(await capAttr(page, 'data-page'), 'media');
    assert.deepEqual((await pageCalls(page)).map((call) => call.page), ['weather', 'news', 'weather', 'media']);
    assert.equal((await calls(page, 'show_island_panel')).length, 0, 'arrows never open the panel');
    assert.equal((await calls(page, 'hide_island_panel')).length, 0);
    assert.equal(await pillAttr(page, 'aria-expanded'), 'false');
    await shot(page, 'pill-arrows-paged');
  });
});

test('arrows: with the panel open a click pages without hide/show and aria-expanded stays', async () => {
  await withFixture(BAR, 'arrows-open-panel', BAR_VIEWPORT, async ({ page, base }) => {
    await open(page, base);
    await pill(page).waitFor();
    await pill(page).click();
    await until(page, "window.fixture.calls('show_island_panel').length === 1");
    assert.equal(await pillAttr(page, 'aria-expanded'), 'true');
    await nextArrow(page).click();
    await waitPage(page, 'weather');
    assert.equal((await calls(page, 'show_island_panel')).length, 1, 'no second show');
    assert.equal((await calls(page, 'hide_island_panel')).length, 0, 'no hide');
    assert.equal(await pillAttr(page, 'aria-expanded'), 'true');
  });
});

test('arrows: the capsule stays within 12rem hovered, during every alert takeover, with hostile long text', async () => {
  await withFixture(BAR, 'arrows-max-width', BAR_VIEWPORT, async ({ page, base }) => {
    await open(page, base);
    await pill(page).waitFor();
    const limit = await capsuleWidthLimit(page);
    await publishMedia(page, session({ title: 'T'.repeat(240), artist: 'A'.repeat(120) }));
    await pill(page).hover();
    for (const [kind, over] of [['cpu', { cpuPercent: 99, memoryPercent: 10 }], ['both', { cpuPercent: 99, memoryPercent: 99 }]]) {
      await publishStatus(page, status());
      await until(page, "!document.querySelector('[aria-controls=\"island-panel\"]')?.hasAttribute('data-alert')");
      await publishStatus(page, status(over));
      await until(page, "document.querySelector('[aria-controls=\"island-panel\"]')?.dataset.alert === '" + kind + "'");
      await settle(page, 220);
      const width = await capsuleWidth(page);
      assert.ok(width <= limit + 0.5, kind + ' takeover hovered: ' + width + 'px > ' + limit + 'px');
      const rects = await arrowRects(page);
      assert.equal(rects.length, 2, kind + ': both arrows are rendered while hovered in a takeover');
      const capsule = await page.locator(CAPSULE).boundingBox();
      for (const rect of rects) assert.ok(rect.left >= capsule.x - 0.5 && rect.right <= capsule.x + capsule.width + 0.5, kind + ': arrow inside capsule ' + JSON.stringify(rect));
      await takeoverGone(page);
    }
    await publishGlance(page, glance({ page: 'weather', weather: { cityName: 'C'.repeat(200), tempC: -12.6, weatherCode: 95, isDay: false, fetchedAtMs: 1 } }));
    await waitPage(page, 'weather');
    await settle(page, 220);
    assert.ok((await capsuleWidth(page)) <= limit + 0.5, 'weather page hovered');
  });
});

test('arrows: rendered in full and compact, absent in minimal, and the tier never depends on hover', async () => {
  await withFixture(BAR, 'arrows-tiers', { contextOptions: { viewport: { width: 1400, height: 120 } } }, async ({ page, base }) => {
    await open(page, base);
    await pill(page).waitFor();
    const sample = () => page.evaluate(() => {
      const capsule = document.querySelector('.top-bar-island-capsule');
      return { tier: capsule?.dataset.tier ?? null, crowded: capsule?.hasAttribute('data-crowded') ?? false, arrows: capsule?.querySelectorAll('button.top-bar-island-arrow').length ?? 0, width: capsule?.getBoundingClientRect().width ?? 0 };
    });
    const seen = [];
    for (let width = 1400; width >= 760; width -= 20) {
      await page.setViewportSize({ width, height: 120 });
      await page.mouse.move(AWAY.x, AWAY.y);
      await settle(page, 140);
      const rest = await sample();
      const hidden = await page.locator(CAPSULE).evaluate((el) => getComputedStyle(el).display === 'none' || getComputedStyle(el).visibility === 'hidden');
      let hovered = rest;
      if (!hidden && (await pill(page).isVisible())) { await pill(page).hover(); await settle(page, 140); hovered = await sample(); }
      seen.push({ width, rest, hovered, hidden });
    }
    for (const row of seen) {
      if (row.hidden) continue;
      assert.equal(row.hovered.tier, row.rest.tier, 'tier does not flap on hover at ' + row.width);
      assert.equal(row.hovered.width, row.rest.width, 'capsule width identical on hover at ' + row.width);
      if (row.rest.tier === 'minimal') assert.equal(row.rest.arrows, 0, 'minimal renders no arrows at ' + row.width);
      else assert.equal(row.rest.arrows, 2, row.rest.tier + ' renders both arrows at ' + row.width);
    }
    const tiers = new Set(seen.filter((row) => !row.hidden).map((row) => row.rest.tier));
    assert.ok(tiers.has('full') && tiers.has('compact') && tiers.has('minimal'), 'the sweep hits every tier: ' + JSON.stringify([...tiers]));
    assert.equal(seen[0].rest.tier, 'full');
  });
});

test('arrows: reduced motion starts no transition or animation on them', async () => {
  await withFixture(BAR, 'arrows-reduced-motion', BAR_VIEWPORT, async ({ page, base }) => {
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await open(page, base);
    await pill(page).waitFor();
    await page.mouse.move(AWAY.x, AWAY.y);
    const durations = () => page.evaluate(() => Array.from(document.querySelectorAll('button.top-bar-island-arrow')).flatMap((arrow) => [arrow, ...arrow.querySelectorAll('*')].flatMap((node) => getComputedStyle(node).transitionDuration.split(',').map((v) => parseFloat(v)))));
    const values = await durations();
    assert.ok(values.length >= 2, 'arrows exist');
    assert.ok(values.every((v) => !(v > 0.001)), 'no transition duration on arrows: ' + values.join(','));
    await pill(page).hover();
    const running = await page.locator(CAPSULE).evaluate((el) => el.getAnimations({ subtree: true }).filter((a) => a.playState === 'running' && (a.effect?.getComputedTiming().activeDuration ?? 0) > 0).length);
    assert.equal(running, 0, 'revealing the arrows is instant');
    assert.deepEqual(await arrowOpacity(page), [1, 1], 'revealed immediately with no fade');
  });
});

test('arrows: forced colors paint a visible system-colour chevron when revealed', async () => {
  await withFixture(BAR, 'arrows-forced-colors', { contextOptions: { viewport: { width: 1400, height: 120 }, forcedColors: 'active' } }, async ({ page, base }) => {
    await open(page, base);
    await pill(page).waitFor();
    await pill(page).hover();
    await until(page, "Array.from(document.querySelectorAll('button.top-bar-island-arrow')).every((a) => Number(getComputedStyle(a).opacity) === 1)");
    const probe = (color) => page.evaluate((name) => { const el = document.createElement('i'); el.style.color = name; document.body.append(el); const value = getComputedStyle(el).color; el.remove(); return value; }, color);
    const allowed = [await probe('ButtonText'), await probe('CanvasText')];
    const painted = await page.evaluate(() => Array.from(document.querySelectorAll('button.top-bar-island-arrow')).map((arrow) => {
      const shape = arrow.querySelector('svg path, svg polyline, svg line, svg') ?? arrow;
      const s = getComputedStyle(shape);
      const a = getComputedStyle(arrow);
      return { opacity: Number(a.opacity), stroke: s.stroke, strokeWidth: parseFloat(s.strokeWidth), color: a.color, svg: !!arrow.querySelector('svg'), ariaHidden: arrow.querySelector('svg')?.getAttribute('aria-hidden') };
    }));
    assert.equal(painted.length, 2);
    for (const arrow of painted) {
      assert.ok(arrow.svg && arrow.ariaHidden === 'true', 'chevron is an aria-hidden svg');
      assert.equal(arrow.opacity, 1);
      assert.ok(allowed.includes(arrow.stroke) || allowed.includes(arrow.color), 'system colour stroke ' + arrow.stroke + ' / ' + arrow.color + ' not in ' + allowed.join('|'));
      assert.ok(arrow.strokeWidth > 0, 'chevron has a stroke');
    }
    await shot(page, 'pill-arrows-forced-colors');
  });
});

test('arrows: a mouse click keeps focus on the main button, and Enter / Space on a focused arrow step the page', async () => {
  await withFixture(BAR, 'arrows-focus-keys', BAR_VIEWPORT, async ({ page, base }) => {
    await open(page, base);
    await pill(page).waitFor();
    await pill(page).focus();
    await pill(page).hover();
    await nextArrow(page).click();
    await waitPage(page, 'weather');
    assert.equal(await page.evaluate(() => document.activeElement?.getAttribute('aria-controls')), 'island-panel', 'mousedown is prevented: focus stays on the main button');
    await prevArrow(page).click();
    await waitPage(page, 'media');
    assert.equal(await page.evaluate(() => document.activeElement?.getAttribute('aria-controls')), 'island-panel');

    await nextArrow(page).focus();
    await page.keyboard.press('Enter');
    await waitPage(page, 'weather');
    await page.keyboard.press('Space');
    await waitPage(page, 'news');
    assert.deepEqual((await pageCalls(page)).map((call) => call.page), ['weather', 'media', 'weather', 'news']);
    // At the end Enter nudges without a write.
    const before = (await pageCalls(page)).length;
    await page.keyboard.press('Enter');
    await until(page, "document.querySelector('[aria-controls=\"island-panel\"]')?.dataset.nudge === 'end'");
    assert.equal((await pageCalls(page)).length, before, 'no write at the clamp');
    assert.equal(await capAttr(page, 'data-page'), 'news');
    assert.equal((await calls(page, 'show_island_panel')).length, 0);
  });
});
