import assert from 'node:assert/strict';
import { mkdirSync } from 'node:fs';
import test from 'node:test';
import { resultsPath } from '../support/browser.mjs';
import { useBrowser, withFixture } from '../support/harness.mjs';

// PRD-25 / WIN-23 journeys on the production BottomBar as the secondary-monitor strip in real Chromium: only the
// windows of this monitor are listed, a local clock is shown, the strip is read-only (no launchers, no context menu,
// no preview, no UI-state writes) and follows snapshot updates.
useBrowser();

const NAME = 'secondary-bar';
const open = async (page, base, query = '') => {
  await page.goto(`${base}${query}`);
  await page.waitForFunction("document.documentElement.dataset.ready === 'true'");
};
const groups = (page) => page.getByRole('group').evaluateAll((els) => els.map((el) => el.getAttribute('aria-label')));
const shot = async (page, name) => {
  mkdirSync(resultsPath(NAME), { recursive: true });
  await page.screenshot({ path: resultsPath(NAME, `${name}.png`) });
};

test('strip lists only this monitor\'s windows and shows a local clock', async () => {
  await withFixture(NAME, 'filtered-with-clock', { contextOptions: { viewport: { width: 1280, height: 120 } } }, async ({ page, base }) => {
    await open(page, base);
    assert.deepEqual((await groups(page)).sort(), ['Alpha, 1 window', 'Gamma, 1 window']);
    assert.equal(await page.getByRole('button', { name: /Doc Beta/ }).count(), 0, 'other monitor window hidden');
    assert.equal(await page.getByRole('button', { name: /Doc Delta/ }).count(), 0, 'empty monitorKey window hidden');
    const clock = page.locator('time');
    await clock.waitFor();
    assert.match((await clock.innerText()).trim(), /\d{1,2}[:.]\d{2}/);
    const box = await clock.boundingBox();
    assert.ok(box && box.width > 0 && box.height > 0, 'clock is laid out');
    const strip = await page.getByRole('toolbar', { name: 'Open windows' }).boundingBox();
    assert.ok(strip.x + strip.width <= box.x + 0.5, 'clock sits to the right of the task strip');
    await shot(page, 'filtered-with-clock');
  });
});

test('read-only: no launchers or process manager, no context menu, no hover preview, no UI-state writes', async () => {
  await withFixture(NAME, 'read-only', { contextOptions: { viewport: { width: 1280, height: 120 } } }, async ({ page, base }) => {
    await open(page, base);
    assert.equal(await page.getByLabel('Pinned Explorer taskbar apps').count(), 0);
    assert.equal(await page.getByRole('button', { name: /quick launch|process manager/i }).count(), 0);
    const tile = page.getByRole('button', { name: /Doc Alpha/ });
    await tile.hover();
    await tile.click({ button: 'right' });
    await page.waitForFunction(() => window.fixture.calls('show_task_window_preview').length === 0);
    assert.equal(await page.getByRole('menu').count(), 0);
    for (const forbidden of ['save_ui_state', 'migrate_ui_state_if_absent', 'resize_shell_bar', 'save_shell_bar_height', 'show_task_gallery', 'allocate_task_preview_request_id', 'show_task_window_preview']) {
      assert.equal(await page.evaluate((c) => window.fixture.calls(c).length, forbidden), 0, forbidden);
    }
  });
});

test('clicking a tile activates exactly that window through the minimal command', async () => {
  await withFixture(NAME, 'activate', {}, async ({ page, base }) => {
    await open(page, base);
    await page.getByRole('button', { name: /Doc Gamma/ }).click();
    await page.waitForFunction(() => window.fixture.calls('activate_task_window').length === 1);
    const args = await page.evaluate(() => window.fixture.calls('activate_task_window')[0].args);
    assert.equal(args.hwnd, '3');
    assert.equal(await page.evaluate(() => window.fixture.calls('request_taskbar_windows_refresh').length), 0);
  });
});

test('follows snapshots: a window moved onto the monitor appears and one moved away disappears', async () => {
  await withFixture(NAME, 'snapshots', {}, async ({ page, base }) => {
    await open(page, base);
    await page.evaluate(() => {
      const f = window.fixture;
      f.publish([f.task('1', 'Alpha', '\\\\.\\DISPLAY1'), f.task('2', 'Beta', f.key, true), f.task('3', 'Gamma', f.key)]);
    });
    await page.waitForFunction(() => Array.from(document.querySelectorAll('[role=group]')).map((g) => g.getAttribute('aria-label')).sort().join('|') === 'Beta, 1 window, active|Gamma, 1 window');
    assert.equal(await page.getByRole('button', { name: /Doc Alpha/ }).count(), 0);
  });
});

test('another monitor key shows its own windows (the key comes from the injected global)', async () => {
  await withFixture(NAME, 'other-key', {}, async ({ page, base }) => {
    await open(page, base, '?key=%5C%5C.%5CDISPLAY1');
    assert.deepEqual(await groups(page), ['Beta, 1 window, active']);
  });
});
