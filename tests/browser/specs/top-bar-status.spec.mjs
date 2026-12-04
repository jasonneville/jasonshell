import assert from 'node:assert/strict';
import { mkdirSync } from 'node:fs';
import test from 'node:test';
import { resultsPath } from '../support/browser.mjs';
import { useBrowser, withFixture } from '../support/harness.mjs';

// PRD-34 journeys on the production TopBar in real Chromium (island pill update: CPU and memory chips moved into the island
// pill/panel): status widgets follow the `system-status` feed, honour the per-widget preference (live and across a reload),
// hide null values, open the Process Manager from disk, leave network/battery inert, and cost nothing (no subscription)
// when every widget AND the island pill are off.
useBrowser();

const NAME = 'top-bar-status';
const open = async (page, base, query = '') => {
  await page.goto(`${base}${query}`);
  await page.waitForFunction("document.documentElement.dataset.ready === 'true'");
};
const until = (page, expression) => page.waitForFunction(expression, undefined, { timeout: 5000 });
const status = (over = {}) => ({
  battery: { percent: 80, charging: false, onAc: false, saver: false, minutesRemaining: null },
  network: { state: 'connected', kind: 'wifi' },
  cpuPercent: 12,
  memoryPercent: 63,
  disk: { root: 'C:\\', freePercent: 41, freeBytes: 128849018880 },
  ...over
});
const publish = (page, payload) => page.evaluate((value) => window.fixture.publish(value), payload);
const setWidgets = (page, widgets) => page.evaluate((value) => window.fixture.setWidgets(value), widgets);
const setIsland = (page, value) => page.evaluate((on) => window.fixture.setMediaWidget(on), value);
const group = (page) => page.getByRole('group', { name: 'System status' });
const cpu = (page) => page.getByRole('button', { name: /^CPU usage/ });
const memory = (page) => page.getByRole('button', { name: /^Memory usage/ });
const disk = (page) => page.getByRole('button', { name: /^Disk / });
const battery = (page) => page.getByLabel(/^Battery \d+%/);
const network = (page) => page.getByLabel(/^Network /);
const count = (locator) => locator.count();
const shot = async (page, name) => {
  mkdirSync(resultsPath(NAME), { recursive: true });
  await page.screenshot({ path: resultsPath(NAME, `${name}.png`) });
};

test('widgets render from the feed, update on new frames and stay between the controls and the clock', async () => {
  await withFixture(NAME, 'feed-updates', { contextOptions: { viewport: { width: 1280, height: 120 } } }, async ({ page, base }) => {
    await open(page, base);
    await group(page).waitFor();
    assert.match(await battery(page).innerText(), /80%/);
    assert.equal(await count(cpu(page)), 0, 'the CPU chip moved into the island panel');
    assert.equal(await count(memory(page)), 0, 'the memory chip moved into the island panel');
    assert.equal(await network(page).getAttribute('aria-label'), 'Network connected, Wi-Fi');
    assert.equal(await count(disk(page)), 0, 'disk is off by default');

    // Geometry: after the last reorderable control, before the clock, never overlapping the clock.
    const rects = await page.evaluate(() => {
      const box = (element) => { const r = element.getBoundingClientRect(); return { left: r.left, right: r.right, width: r.width, height: r.height }; };
      const controls = Array.from(document.querySelectorAll('[data-top-bar-control]')).map(box);
      const widgets = box(document.querySelector('[role="group"][aria-label="System status"]'));
      const clock = box(document.querySelector('button[aria-label^="Open calendar"]'));
      return { lastControlRight: Math.max(...controls.map((r) => r.right)), widgets, clock };
    });
    assert.ok(rects.widgets.width > 0 && rects.widgets.height > 0);
    assert.ok(rects.widgets.left >= rects.lastControlRight - 0.5, 'widgets start after the controls');
    assert.ok(rects.widgets.right <= rects.clock.left + 0.5, 'widgets end before the clock');
    await shot(page, 'widgets-default');

    await publish(page, status({ battery: { percent: 79, charging: true, onAc: true, saver: false, minutesRemaining: null }, network: { state: 'offline', kind: null }, cpuPercent: 97, memoryPercent: 64 }));
    await until(page, "/^Battery 79%/.test(document.querySelector('[aria-label^=\"Battery\"]')?.getAttribute('aria-label') ?? '')");
    assert.match(await battery(page).getAttribute('aria-label'), /^Battery 79%.*charging/i);
    assert.equal(await network(page).getAttribute('aria-label'), 'Network offline');
    assert.equal(await count(memory(page)), 0);
    await shot(page, 'widgets-updated');
  });
});

test('null values hide their widget: a desktop has no battery, an unreadable disk is blank', async () => {
  await withFixture(NAME, 'null-values', {}, async ({ page, base }) => {
    await open(page, base);
    await setWidgets(page, { battery: true, network: true, cpu: true, memory: true, disk: true });
    await disk(page).waitFor();
    await publish(page, status({ battery: null, disk: null }));
    await until(page, "!document.querySelector('[aria-label^=\"Battery\"]') && !document.querySelector('button[aria-label^=\"Disk \"]')");
    assert.equal(await count(network(page)), 1);
    await publish(page, status());
    await until(page, "!!document.querySelector('button[aria-label^=\"Disk \"]') && !!document.querySelector('[aria-label^=\"Battery\"]')");
  });
});

test('Settings switches (preferences lane) show and hide widgets live and survive a reload', async () => {
  await withFixture(NAME, 'preferences', {}, async ({ page, base }) => {
    await open(page, base);
    await group(page).waitFor();
    await setWidgets(page, { battery: true, network: false, cpu: true, memory: true, disk: true });
    await until(page, "!document.querySelector('[aria-label^=\"Network\"]') && !!document.querySelector('button[aria-label^=\"Disk \"]')");
    assert.match(await disk(page).innerText(), /C: 41% free/);
    assert.equal(await count(cpu(page)), 0, 'cpu flag on still renders no chip');
    assert.equal(await count(memory(page)), 0, 'memory flag on still renders no chip');

    await open(page, base); // reload: the Rust-owned preference document is restored
    await group(page).waitFor();
    assert.equal(await count(disk(page)), 1);
    assert.equal(await count(network(page)), 0);
    assert.equal(await count(cpu(page)), 0);
    assert.equal(await count(memory(page)), 0);
  });
});

test('with every widget off the group disappears; only the island pill keeps the system-status subscription', async () => {
  await withFixture(NAME, 'all-off', {}, async ({ page, base }) => {
    await open(page, base);
    await group(page).waitFor();
    assert.equal(await page.evaluate(() => window.fixture.subscribers()), 1);
    await setWidgets(page, { battery: false, network: false, cpu: false, memory: false, disk: false });
    await until(page, "!document.querySelector('[role=\"group\"][aria-label=\"System status\"]')");
    assert.equal(await page.evaluate(() => window.fixture.subscribers()), 1, 'the island pill still follows CPU/RAM');
    await setIsland(page, false);
    await until(page, 'window.fixture.subscribers() === 0');
    await setWidgets(page, { battery: false, network: false, cpu: true, memory: true, disk: false });
    await page.evaluate(() => new Promise((resolve) => setTimeout(resolve, 150)));
    assert.equal(await page.evaluate(() => window.fixture.subscribers()), 0, 'cpu/memory flags alone never subscribe');
    await setWidgets(page, { battery: false, network: false, cpu: false, memory: false, disk: true });
    await until(page, 'window.fixture.subscribers() === 1');
    assert.equal(await count(disk(page)), 1);
  });
});

test('disk opens the Process Manager; network and battery are inert', async () => {
  await withFixture(NAME, 'clicks', {}, async ({ page, base }) => {
    await open(page, base);
    await setWidgets(page, { battery: true, network: true, cpu: true, memory: true, disk: true });
    await disk(page).waitFor();
    const opens = () => page.evaluate(() => window.fixture.calls('show_process_manager').map((call) => call.args.request));

    for (const [index, widget] of [disk(page)].entries()) {
      await widget.click();
      await until(page, `window.fixture.calls('show_process_manager').length === ${index + 1}`);
    }
    for (const request of await opens()) {
      assert.equal(request.toggle, true);
      assert.ok(Number.isFinite(request.anchorLeft) && request.anchorLeft >= 0);
      assert.ok(Number.isFinite(request.anchorWidth) && request.anchorWidth > 0);
      assert.ok(request.focusPid == null);
    }
    // Keyboard: focus + Enter on the widget button opens too.
    await disk(page).focus();
    await page.keyboard.press('Enter');
    await until(page, "window.fixture.calls('show_process_manager').length === 2");

    // Inert widgets: no button role, no open/show/launch command on click.
    assert.equal(await page.getByRole('button', { name: /^Network/ }).count(), 0);
    assert.equal(await page.getByRole('button', { name: /^Battery/ }).count(), 0);
    const before = await page.evaluate(() => window.fixture.ledger.length);
    await network(page).click({ force: true });
    await battery(page).click({ force: true });
    await page.evaluate(() => new Promise((resolve) => setTimeout(resolve, 150)));
    const added = await page.evaluate((from) => window.fixture.ledger.slice(from).map((entry) => entry.command), before);
    assert.deepEqual(added.filter((command) => /^(open_|show_|launch_)/.test(command)), []);
  });
});

test('a feed error hides the widgets and a later good frame brings them back without a reload', async () => {
  await withFixture(NAME, 'recovery', {}, async ({ page, base }) => {
    await open(page, base);
    await setWidgets(page, { battery: true, network: true, cpu: true, memory: true, disk: true });
    await disk(page).waitFor();
    await page.evaluate(() => window.fixture.fail('failed'));
    await until(page, "!document.querySelector('button[aria-label^=\"Disk \"]')");
    await page.evaluate(() => window.fixture.fail(null));
    await publish(page, status({ disk: { root: 'C:\\', freePercent: 44, freeBytes: 1024 } }));
    await until(page, '/44% free/.test(document.body.innerText)');
  });
});
