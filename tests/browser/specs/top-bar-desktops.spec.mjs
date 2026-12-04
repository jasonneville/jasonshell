import assert from 'node:assert/strict';
import { mkdirSync } from 'node:fs';
import test from 'node:test';
import { resultsPath } from '../support/browser.mjs';
import { useBrowser, withFixture } from '../support/harness.mjs';

// PRD-24 journeys on the production TopBar in real Chromium: the virtual desktop indicator follows `virtual-desktops`
// frames, is hidden with a single desktop, sits between the controls and the clock, and opens Task View on click or Enter.
useBrowser();

const NAME = 'top-bar-desktops';
const open = async (page, base, query = '') => {
  await page.goto(`${base}${query}`);
  await page.waitForFunction("document.documentElement.dataset.ready === 'true'");
};
const until = (page, expression) => page.waitForFunction(expression, undefined, { timeout: 5000 });
const names = (page, list, current) => page.evaluate(([n, c]) => window.fixture.desktops(n, c), [list, current]);
const publish = (page, payload) => page.evaluate((value) => window.fixture.publish(value), payload);
const indicator = (page) => page.getByRole('button', { name: /^Virtual desktop \d+ of \d+: / });
const shot = async (page, name) => {
  mkdirSync(resultsPath(NAME), { recursive: true });
  await page.screenshot({ path: resultsPath(NAME, `${name}.png`) });
};

test('indicator renders from the feed, updates on new frames and sits between the controls and the clock', async () => {
  await withFixture(NAME, 'feed-updates', { contextOptions: { viewport: { width: 1280, height: 120 } } }, async ({ page, base }) => {
    await open(page, base);
    const button = indicator(page);
    await button.waitFor();
    assert.equal(await button.getAttribute('aria-label'), 'Virtual desktop 2 of 3: Work');
    assert.match(await button.innerText(), /2\s*Work/);

    const rects = await page.evaluate(() => {
      const box = (element) => { const r = element.getBoundingClientRect(); return { left: r.left, right: r.right, width: r.width, height: r.height }; };
      const controls = Array.from(document.querySelectorAll('[data-top-bar-control]')).map(box);
      return {
        lastControlRight: Math.max(...controls.map((r) => r.right)),
        indicator: box(document.querySelector('button[aria-label^="Virtual desktop"]')),
        clock: box(document.querySelector('button[aria-label^="Open calendar"]'))
      };
    });
    assert.ok(rects.indicator.width > 0 && rects.indicator.height > 0);
    assert.ok(rects.indicator.left >= rects.lastControlRight - 0.5, 'starts after the reorderable controls');
    assert.ok(rects.indicator.right <= rects.clock.left + 0.5, 'ends before the clock');
    await shot(page, 'indicator-custom-name');

    await publish(page, await names(page, ['Desktop 1', 'Work', 'Desktop 3'], 3));
    await until(page, "document.querySelector('button[aria-label^=\"Virtual desktop\"]')?.getAttribute('aria-label') === 'Virtual desktop 3 of 3: Desktop 3'");
    assert.equal((await button.innerText()).trim(), '3', 'default name shows only the number');

    await publish(page, await names(page, ['Desktop 1', 'Work', 'Desktop 3', 'Desktop 4'], 4));
    await until(page, "document.querySelector('button[aria-label^=\"Virtual desktop\"]')?.getAttribute('aria-label') === 'Virtual desktop 4 of 4: Desktop 4'");
    await shot(page, 'indicator-four-desktops');
  });
});

test('hidden with a single desktop, shown again when a second one appears', async () => {
  await withFixture(NAME, 'single-desktop', {}, async ({ page, base }) => {
    await open(page, base, '?start=single');
    assert.equal(await indicator(page).count(), 0);
    await publish(page, await names(page, ['Desktop 1', 'Desktop 2'], 2));
    await until(page, "!!document.querySelector('button[aria-label^=\"Virtual desktop\"]')");
    assert.equal(await indicator(page).getAttribute('aria-label'), 'Virtual desktop 2 of 2: Desktop 2');
    await publish(page, await names(page, ['Desktop 1'], 1));
    await until(page, "!document.querySelector('button[aria-label^=\"Virtual desktop\"]')");
    await publish(page, null);
    await publish(page, { count: 'bad' });
    assert.equal(await indicator(page).count(), 0, 'null and malformed frames never show an indicator');
  });
});

test('click and Enter call open_task_view; a failing command leaves the bar intact', async () => {
  await withFixture(NAME, 'open-task-view', {}, async ({ page, base }) => {
    await open(page, base);
    await indicator(page).waitFor();
    await indicator(page).click();
    await until(page, "window.fixture.calls('open_task_view').length === 1");
    await indicator(page).focus();
    await page.keyboard.press('Enter');
    await until(page, "window.fixture.calls('open_task_view').length === 2");
    await page.keyboard.press('Space');
    await until(page, "window.fixture.calls('open_task_view').length === 3");
    assert.equal(await indicator(page).count(), 1);
  });
});

test('the bar holds exactly one virtual-desktops subscription', async () => {
  await withFixture(NAME, 'subscription', {}, async ({ page, base }) => {
    await open(page, base);
    await indicator(page).waitFor();
    assert.equal(await page.evaluate(() => window.fixture.subscribers()), 1);
  });
});
