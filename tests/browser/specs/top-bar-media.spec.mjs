import assert from 'node:assert/strict';
import { mkdirSync } from 'node:fs';
import test from 'node:test';
import { resultsPath } from '../support/browser.mjs';
import { useBrowser, withFixture } from '../support/harness.mjs';

// PRD-33 journeys on the production TopBar in real Chromium: the now-playing widget follows the `media` feed, toggles
// Play/Pause from the next frame (never optimistically), disables unsupported controls, hides on a null session,
// honours the `mediaWidget` preference (releasing the subscription), and sends the exact `media_control` IPC.
useBrowser();

const NAME = 'top-bar-media';
const open = async (page, base, query = '') => {
  await page.goto(`${base}${query}`);
  await page.waitForFunction("document.documentElement.dataset.ready === 'true'");
};
const until = (page, expression) => page.waitForFunction(expression, undefined, { timeout: 5000 });
const session = (over = {}) => ({
  session: {
    appName: 'Spotify', title: 'Song', artist: 'Artist', album: 'Album', status: 'playing',
    canPlayPause: true, canNext: true, canPrevious: true, ...over
  }
});
const publish = (page, payload) => page.evaluate((value) => window.fixture.publish(value), payload);
const group = (page) => page.getByRole('group', { name: 'Now playing' });
const btn = (page, name) => group(page).getByRole('button', { name, exact: true });
const mediaCalls = (page) => page.evaluate(() => window.fixture.calls('media_control').map((call) => call.args));
const shot = async (page, name) => {
  mkdirSync(resultsPath(NAME), { recursive: true });
  await page.screenshot({ path: resultsPath(NAME, `${name}.png`) });
};

test('widget renders from the feed, updates on new frames and sits before System status and the clock', async () => {
  await withFixture(NAME, 'feed-updates', { contextOptions: { viewport: { width: 1280, height: 120 } } }, async ({ page, base }) => {
    await open(page, base);
    await group(page).waitFor();
    assert.match(await group(page).innerText(), /Song — Artist/);
    assert.equal(await btn(page, 'Pause').count(), 1);
    assert.equal(await group(page).locator('[title="Song — Artist"]').count(), 1, 'full label is the tooltip');

    const rects = await page.evaluate(() => {
      const box = (element) => { const r = element.getBoundingClientRect(); return { left: r.left, right: r.right, width: r.width, height: r.height }; };
      const controls = Array.from(document.querySelectorAll('[data-top-bar-control]')).map(box);
      return {
        lastControlRight: Math.max(...controls.map((r) => r.right)),
        media: box(document.querySelector('[role="group"][aria-label="Now playing"]')),
        status: box(document.querySelector('[role="group"][aria-label="System status"]')),
        clock: box(document.querySelector('button[aria-label^="Open calendar"]'))
      };
    });
    assert.ok(rects.media.width > 0 && rects.media.height > 0);
    assert.ok(rects.media.left >= rects.lastControlRight - 0.5, 'after the controls');
    assert.ok(rects.media.right <= rects.status.left + 0.5, 'before System status');
    assert.ok(rects.media.right <= rects.clock.left + 0.5, 'before the clock');
    await shot(page, 'media-default');

    await publish(page, session({ title: 'Next Song', artist: 'Other Band', appName: 'Groove' }));
    await until(page, "/Next Song \\u2014 Other Band/.test(document.body.innerText)");
    await shot(page, 'media-updated');
  });
});

test('Play/Pause label follows the next frame, not the click', async () => {
  await withFixture(NAME, 'toggle', {}, async ({ page, base }) => {
    await open(page, base);
    await btn(page, 'Pause').click();
    await until(page, "window.fixture.calls('media_control').length === 1");
    assert.equal(await btn(page, 'Pause').count(), 1, 'still Pause until Rust reports the new state');
    await publish(page, session({ status: 'paused' }));
    await until(page, "!!Array.from(document.querySelectorAll('[role=\"group\"][aria-label=\"Now playing\"] button')).find((b) => b.getAttribute('aria-label') === 'Play' || b.textContent.trim() === 'Play')");
    assert.equal(await btn(page, 'Play').count(), 1);
    await btn(page, 'Play').click();
    await until(page, "window.fixture.calls('media_control').length === 2");
    assert.deepEqual(await mediaCalls(page), [{ action: 'playPause' }, { action: 'playPause' }]);
  });
});

test('buttons send the exact IPC and disable per capability', async () => {
  await withFixture(NAME, 'controls', {}, async ({ page, base }) => {
    await open(page, base);
    await btn(page, 'Previous track').click();
    await btn(page, 'Pause').click();
    await btn(page, 'Next track').click();
    await until(page, "window.fixture.calls('media_control').length === 3");
    assert.deepEqual(await mediaCalls(page), [{ action: 'previous' }, { action: 'playPause' }, { action: 'next' }]);

    await publish(page, session({ canNext: false, canPrevious: false }));
    await until(page, "document.querySelector('[role=\"group\"][aria-label=\"Now playing\"] button[aria-label=\"Next track\"]')?.disabled === true");
    assert.equal(await btn(page, 'Next track').isDisabled(), true);
    assert.equal(await btn(page, 'Previous track').isDisabled(), true);
    assert.equal(await btn(page, 'Pause').isDisabled(), false);
    await btn(page, 'Next track').click({ force: true });
    await page.evaluate(() => new Promise((resolve) => setTimeout(resolve, 100)));
    assert.equal((await mediaCalls(page)).length, 3, 'disabled buttons send nothing');

    // Keyboard: focus + Enter on an enabled button.
    await btn(page, 'Pause').focus();
    await page.keyboard.press('Enter');
    await until(page, "window.fixture.calls('media_control').length === 4");
    assert.deepEqual((await mediaCalls(page)).at(-1), { action: 'playPause' });
  });
});

test('a null session hides the widget and a later session brings it back', async () => {
  await withFixture(NAME, 'null-session', {}, async ({ page, base }) => {
    await open(page, base);
    await group(page).waitFor();
    await publish(page, { session: null });
    await until(page, "!document.querySelector('[role=\"group\"][aria-label=\"Now playing\"]')");
    assert.equal(await page.evaluate(() => window.fixture.subscribers()), 1, 'still subscribed while a player may start');
    await publish(page, session({ title: 'Again' }));
    await until(page, '/Again/.test(document.body.innerText)');
  });
});

test('mediaWidget off hides the widget, releases the subscription and survives a reload', async () => {
  await withFixture(NAME, 'preference', {}, async ({ page, base }) => {
    await open(page, base);
    await group(page).waitFor();
    assert.equal(await page.evaluate(() => window.fixture.subscribers()), 1);
    await page.evaluate(() => window.fixture.setMediaWidget(false));
    await until(page, "!document.querySelector('[role=\"group\"][aria-label=\"Now playing\"]')");
    await until(page, 'window.fixture.subscribers() === 0');

    await open(page, base); // reload: the Rust-owned preference document is restored
    await page.waitForFunction('window.fixture.subscribers() === 0');
    assert.equal(await group(page).count(), 0);
    assert.equal(await page.evaluate(() => window.fixture.subscribeCalls()), 0, 'never subscribed while off');

    await page.evaluate(() => window.fixture.setMediaWidget(true));
    await until(page, 'window.fixture.subscribers() === 1');
    await group(page).waitFor();
  });
});

test('a feed error hides the widget and a good frame brings it back; malformed frames never render', async () => {
  await withFixture(NAME, 'recovery', {}, async ({ page, base }) => {
    await open(page, base);
    await group(page).waitFor();
    await page.evaluate(() => window.fixture.fail('failed'));
    await until(page, "!document.querySelector('[role=\"group\"][aria-label=\"Now playing\"]')");
    await page.evaluate(() => window.fixture.fail(null));
    await publish(page, { session: { title: 5, status: 'buffering' } });
    await page.evaluate(() => new Promise((resolve) => setTimeout(resolve, 100)));
    assert.equal(await group(page).count(), 0);
    await publish(page, session({ title: 'Recovered' }));
    await until(page, '/Recovered/.test(document.body.innerText)');
  });
});

test('a failing media_control is swallowed: the widget stays usable', async () => {
  await withFixture(NAME, 'control-fails', {}, async ({ page, base }) => {
    const errors = [];
    page.on('pageerror', (error) => errors.push(String(error)));
    await open(page, base, '?controlFails=1');
    await btn(page, 'Next track').click();
    await until(page, "window.fixture.calls('media_control').length === 1");
    await page.evaluate(() => new Promise((resolve) => setTimeout(resolve, 100)));
    assert.deepEqual(errors, [], 'no unhandled rejection');
    assert.equal(await btn(page, 'Next track').isDisabled(), false);
    await btn(page, 'Next track').click();
    await until(page, "window.fixture.calls('media_control').length === 2");
  });
});

test('a very long title truncates inside the widget without pushing the clock off the bar', async () => {
  await withFixture(NAME, 'long-title', { contextOptions: { viewport: { width: 900, height: 120 } } }, async ({ page, base }) => {
    await open(page, base);
    await group(page).waitFor();
    await publish(page, session({ title: 'T'.repeat(200), artist: 'A'.repeat(200) }));
    await until(page, "document.body.innerText.includes('TTTT')");
    const rects = await page.evaluate(() => {
      const box = (element) => { const r = element.getBoundingClientRect(); return { left: r.left, right: r.right }; };
      return {
        media: box(document.querySelector('[role="group"][aria-label="Now playing"]')),
        clock: box(document.querySelector('button[aria-label^="Open calendar"]')),
        scrolls: document.documentElement.scrollWidth > document.documentElement.clientWidth
      };
    });
    assert.ok(rects.media.right <= rects.clock.left + 0.5, 'never overlaps the clock');
    assert.ok(rects.clock.right <= 900 + 0.5, 'clock stays on screen');
    assert.equal(rects.scrolls, false, 'no horizontal overflow');
    for (const name of ['Previous track', 'Pause', 'Next track']) assert.equal(await btn(page, name).isVisible(), true, name);
    await shot(page, 'media-long-title');
  });
});
