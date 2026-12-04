import assert from 'node:assert/strict';
import { mkdirSync } from 'node:fs';
import test from 'node:test';
import { resultsPath } from '../support/browser.mjs';
import { useBrowser, withFixture } from '../support/harness.mjs';

// Island pill journeys in real Chromium. Two production surfaces, each behind the real @tauri-apps/api transport:
//  * `top-bar-island`: the production TopBar. The centered pill follows the `media` + `system-status` feeds (data-state,
//    data-alert at >= 85), has no digits, click issues `show_island_panel` with the pill's real rect, click while open hides,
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
const pill = (page) => page.getByRole('button', { name: /^(Now playing|Nothing playing)/ });
const pillAttr = (page, name) => pill(page).getAttribute(name);
const BAR_VIEWPORT = { contextOptions: { viewport: { width: 1280, height: 120 } } };
const PANEL_VIEWPORT = { contextOptions: { viewport: { width: 380, height: 260 } } };

// ------------------------------------------------------------------------------------------------ the pill in the bar

test('the pill is a centered popup button that sits outside the controls and never overlaps the bar chips', async () => {
  await withFixture(BAR, 'placement', BAR_VIEWPORT, async ({ page, base }) => {
    await open(page, base);
    await pill(page).waitFor();
    assert.equal(await pillAttr(page, 'aria-haspopup'), 'dialog');
    assert.equal(await pillAttr(page, 'aria-controls'), 'island-panel');
    assert.equal(await pillAttr(page, 'aria-expanded'), 'false');
    assert.equal(await pillAttr(page, 'data-state'), 'playing');
    assert.equal(await pillAttr(page, 'aria-label'), 'Now playing: Song by Artist. CPU 12%, memory 63%');
    assert.equal(await page.locator('[aria-controls="island-panel"]').count(), 1);
    assert.equal(await page.locator('[data-top-bar-control] [aria-controls="island-panel"]').count(), 0, 'not a reorderable control');
    assert.doesNotMatch((await pill(page).innerText()).replace(/\s+/g, ''), /\d/, 'no numbers in the pill');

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

test('data-state follows the media feed and data-alert flips exactly at 85 percent', async () => {
  await withFixture(BAR, 'states', BAR_VIEWPORT, async ({ page, base }) => {
    await open(page, base);
    await pill(page).waitFor();
    assert.equal(await pill(page).getAttribute('data-alert'), null);
    await publishMedia(page, session({ status: 'paused' }));
    await until(page, "document.querySelector('[aria-controls=\"island-panel\"]')?.dataset.state === 'paused'");
    await shot(page, 'pill-paused');
    await publishMedia(page, { session: null });
    await until(page, "document.querySelector('[aria-controls=\"island-panel\"]')?.dataset.state === 'idle'");
    assert.match(await pillAttr(page, 'aria-label'), /^Nothing playing\. CPU 12%, memory 63%/);
    await shot(page, 'pill-idle');

    await publishStatus(page, status({ cpuPercent: 84, memoryPercent: 84 }));
    await settle(page);
    assert.equal(await pill(page).getAttribute('data-alert'), null, '84 is below the threshold');
    await publishStatus(page, status({ cpuPercent: 85, memoryPercent: 84 }));
    await until(page, "document.querySelector('[aria-controls=\"island-panel\"]')?.dataset.alert === 'cpu'");
    await publishStatus(page, status({ cpuPercent: 84, memoryPercent: 85 }));
    await until(page, "document.querySelector('[aria-controls=\"island-panel\"]')?.dataset.alert === 'memory'");
    await publishStatus(page, status({ cpuPercent: 99, memoryPercent: 91 }));
    await until(page, "document.querySelector('[aria-controls=\"island-panel\"]')?.dataset.alert === 'both'");
    await shot(page, 'pill-alert-both');
    await publishStatus(page, status());
    await until(page, "!document.querySelector('[aria-controls=\"island-panel\"]')?.hasAttribute('data-alert')");
  });
});

test('the equalizer animates only while playing and stops under reduced motion', async () => {
  await withFixture(BAR, 'motion', BAR_VIEWPORT, async ({ page, base }) => {
    await page.emulateMedia({ reducedMotion: 'no-preference' });
    await open(page, base);
    await pill(page).waitFor();
    await until(page, "document.querySelector('[aria-controls=\"island-panel\"]').getAnimations({ subtree: true }).some((a) => a.playState === 'running')");
    await publishMedia(page, session({ status: 'paused' }));
    await until(page, "document.querySelector('[aria-controls=\"island-panel\"]')?.dataset.state === 'paused'");
    await until(page, "!document.querySelector('[aria-controls=\"island-panel\"]').getAnimations({ subtree: true }).some((a) => a.playState === 'running' && a.effect?.getComputedTiming().iterations === Infinity)");
    await publishMedia(page, session());
    await until(page, "document.querySelector('[aria-controls=\"island-panel\"]')?.dataset.state === 'playing'");
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await until(page, "!document.querySelector('[aria-controls=\"island-panel\"]').getAnimations({ subtree: true }).some((a) => a.playState === 'running' && a.effect?.getComputedTiming().iterations === Infinity)");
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

const dialog = (page) => page.getByRole('dialog', { name: 'Now playing and system' });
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
    assert.equal(overflow.y, false, 'the 380x260 window still fits (title is clamped)');
    for (const name of ['Previous track', 'Pause', 'Next track']) assert.equal(await transport(page, name).isVisible(), true, name);
    await panelShot(page, 'panel-long-title');
  });
});

test('panel: forced 2x scale (the other half of the DPI matrix) still fits without scrolling', async () => {
  await withFixture(PANEL, 'dpr-2', { contextOptions: { viewport: { width: 380, height: 260 }, deviceScaleFactor: 2 } }, async ({ page, base }) => {
    await open(page, base);
    await dialog(page).waitFor();
    assert.equal(await page.evaluate(() => document.documentElement.scrollHeight > document.documentElement.clientHeight + 1), false);
    assert.equal(await page.evaluate(() => document.documentElement.scrollWidth > document.documentElement.clientWidth), false);
  });
});
