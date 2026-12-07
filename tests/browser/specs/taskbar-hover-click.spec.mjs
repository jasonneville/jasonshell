import assert from 'node:assert/strict';
import test from 'node:test';
import { useBrowser, withFixture } from '../support/harness.mjs';

// Taskbar hover/click UX journeys (docs/audits/2026-12-04-taskbar-hover-click-ux-audit.md) on the production BottomBar in real
// Chromium with real pointer movement, real timers and real layout. Native commands are mocked and stamped with
// performance.now() so hover delays and activation ordering are measured, not assumed.
//
// Timing bounds are deliberately loose upper bounds (CI jitter): the warm switch is specified at 30 ms, asserted below
// 130 ms, which is still well under the 180 ms cold delay it replaces.
useBrowser();

const VIEWPORT = { viewport: { width: 1100, height: 120 } };
const open = async (page, base, query = '') => {
  await page.goto(`${base}${query}`);
  await page.waitForFunction("document.documentElement.dataset.ready === 'true'");
  await page.waitForFunction("document.querySelectorAll('.task-button').length === 3", undefined, { timeout: 5000 });
};
const until = (page, expression, timeout = 5000) => page.waitForFunction(expression, undefined, { timeout });
const now = (page) => page.evaluate(() => performance.now());
const calls = (page, command) => page.evaluate((name) => window.fixture.calls(name).map((entry) => ({ args: entry.args, t: entry.t })), command);
const center = async (page, selector) => {
  const box = await page.locator(selector).boundingBox();
  assert.ok(box, `${selector} has a box`);
  return { x: box.x + box.width / 2, y: box.y + box.height / 2, box };
};
const tileSelector = (name) => `button.task-button:has-text("Doc ${name}")`;

test('hover sweep across three tiles: cold open, then warm switching without a hide or an allocation IPC', async () => {
  await withFixture('taskbar-hover-click', 'sweep', { contextOptions: VIEWPORT }, async ({ page, base }) => {
    await open(page, base);
    const a = await center(page, tileSelector('Alpha'));
    const b = await center(page, tileSelector('Beta'));
    const c = await center(page, tileSelector('Gamma'));

    const enteredA = await now(page);
    await page.mouse.move(a.x, a.y);
    await until(page, "window.fixture.calls('show_task_window_preview').length === 1");
    const [first] = await calls(page, 'show_task_window_preview');
    const cold = first.t - enteredA;
    assert.ok(cold >= 150, `cold open waits about 180 ms (measured ${cold.toFixed(0)} ms)`);
    assert.equal(first.args.request.hwnd, '1');

    const enteredB = await now(page);
    await page.mouse.move(b.x, b.y, { steps: 6 });
    await until(page, "window.fixture.calls('show_task_window_preview').length === 2");
    const second = (await calls(page, 'show_task_window_preview'))[1];
    assert.ok(second.t - enteredB < 130, `warm switch to the neighbour is fast (measured ${(second.t - enteredB).toFixed(0)} ms)`);
    assert.equal(second.args.request.hwnd, '2');

    const enteredC = await now(page);
    await page.mouse.move(c.x, c.y, { steps: 6 });
    await until(page, "window.fixture.calls('show_task_window_preview').length === 3");
    const third = (await calls(page, 'show_task_window_preview'))[2];
    assert.ok(third.t - enteredC < 130, `warm switch again is fast (measured ${(third.t - enteredC).toFixed(0)} ms)`);
    assert.equal(third.args.request.hwnd, '3');

    assert.equal((await calls(page, 'hide_task_window_preview')).length, 0, 'the preview is never hidden between tiles');
    assert.equal((await calls(page, 'allocate_task_preview_request_id')).length, 0);
    assert.equal(first.args.request.requestId, undefined, 'Rust allocates the request id');
    assert.equal(await page.locator('button.task-button-preview-connected').count(), 1, 'exactly the last tile is connected');
    assert.match(await page.locator('button.task-button-preview-connected').innerText(), /Gamma/);

    // Leaving the bar hides after the 250 ms grace period, not before.
    const left = await now(page);
    await page.mouse.move(c.x, 110);
    await page.mouse.move(c.x, 400);
    await until(page, "window.fixture.calls('hide_task_window_preview').length === 1");
    const [hide] = await calls(page, 'hide_task_window_preview');
    assert.ok(hide.t - left >= 230, `hide waits about 250 ms (measured ${(hide.t - left).toFixed(0)} ms)`);
    assert.equal(hide.args.requestId, undefined, 'hide carries no request id');
  });
});

test('click: the tile is active in the same frame, activation is not held up, a second click is not dropped', async () => {
  await withFixture('taskbar-hover-click', 'optimistic-click', { contextOptions: VIEWPORT }, async ({ page, base }) => {
    await open(page, base, '?activateDelay=900');
    const alpha = tileSelector('Alpha');
    const gamma = tileSelector('Gamma');
    const ariaCurrent = (name) => `Array.from(document.querySelectorAll('button.task-button')).find((b) => b.textContent.includes('Doc ${name}'))?.getAttribute('aria-current') === 'true'`;
    const a = await center(page, alpha);
    const clicked = await now(page);
    await page.mouse.move(a.x, a.y);
    await page.mouse.down();
    await page.mouse.up();

    await until(page, ariaCurrent('Alpha'), 600);
    const shown = await now(page);
    assert.ok(shown - clicked < 600);
    assert.equal(await page.evaluate(() => window.fixture.resolvedActivations.length), 0, 'the tile changed before activation resolved');
    assert.equal(await page.locator(`${alpha}[disabled]`).count(), 0, 'the tile is never disabled');
    assert.equal(await page.locator('button.task-button:disabled').count(), 0);
    const [activation] = await calls(page, 'activate_task_window');
    assert.ok(activation, 'activation was requested');
    assert.ok(activation.t - clicked < 300, 'activation is not delayed behind a preview hide');
    assert.equal(activation.args.hwnd, '1');
    assert.equal((await calls(page, 'allocate_task_preview_request_id')).length, 0);
    const opacity = await page.locator(alpha).evaluate((element) => getComputedStyle(element).opacity);
    assert.equal(opacity, '1', 'in-flight activation does not dim the tile');

    // A second click while the first is in flight is not dropped: the latest request reaches native.
    const g = await center(page, gamma);
    await page.mouse.move(g.x, g.y);
    await page.mouse.down();
    await page.mouse.up();
    await until(page, ariaCurrent('Gamma'), 600);
    await until(page, "window.fixture.calls('activate_task_window').length === 2", 3000);
    const second = (await calls(page, 'activate_task_window'))[1];
    assert.equal(second.args.hwnd, '3');
  });
});

test('keyboard: the strip is one Tab stop and arrows rove; focus shows the preview', async () => {
  await withFixture('taskbar-hover-click', 'tab-stop', { contextOptions: VIEWPORT }, async ({ page, base }) => {
    await open(page, base);
    const tabIndexes = await page.evaluate(() => Array.from(document.querySelectorAll('.task-strip .task-button')).map((button) => button.tabIndex));
    assert.equal(tabIndexes.filter((value) => value >= 0).length, 1, `exactly one tile is in the Tab order (got ${JSON.stringify(tabIndexes)})`);

    await page.focus('.task-strip .task-button[tabindex="0"]');
    const focused = () => page.evaluate(() => document.activeElement?.textContent?.trim());
    const start = await focused();
    await page.keyboard.press('ArrowRight');
    assert.notEqual(await focused(), start, 'ArrowRight moves along the strip');
    assert.equal(await page.evaluate(() => document.querySelectorAll('.task-strip .task-button[tabindex="0"]').length), 1);
    assert.equal(await page.evaluate(() => document.activeElement?.getAttribute('tabindex')), '0', 'the roving stop follows focus');

    await page.keyboard.press('Tab');
    assert.equal(await page.evaluate(() => document.activeElement?.closest('.task-strip') !== null && document.activeElement?.classList.contains('task-button')), false, 'one Tab leaves the strip');

    // Keyboard focus queues the preview at the cold delay.
    await page.keyboard.press('Shift+Tab');
    await until(page, "window.fixture.calls('show_task_window_preview').length >= 1", 2000);
  });
});

test('keyboard: Shift+F10 on a focused tile opens the task context menu', async () => {
  await withFixture('taskbar-hover-click', 'shift-f10', { contextOptions: VIEWPORT }, async ({ page, base }) => {
    await open(page, base);
    await page.focus(tileSelector('Alpha'));
    await page.keyboard.press('Shift+F10');
    await until(page, "window.fixture.calls('show_context_menu_overlay').length >= 1", 2000);
    const request = await page.evaluate(() => window.fixture.calls('show_context_menu_overlay')[0].args.request);
    assert.equal(request.kind, 'task-window');
    const box = await page.locator(tileSelector('Alpha')).boundingBox();
    // Chromium raises the native contextmenu for Shift+F10; its position must land on the focused tile, not at (0, 0).
    assert.ok(request.x >= box.x - 1 && request.x <= box.x + box.width + 1 && request.y >= box.y - 1 && request.y <= box.y + box.height + 1, `menu anchors on the tile (got ${request.x},${request.y}; tile ${JSON.stringify(box)})`);
  });
});

// H6 depends on the designer's BottomBar.css (hit areas overlap through the 3 px gap). RED until that lands.
test('H6 (needs designer CSS): the 3 px gap between tiles is still a tile hit area, and the faces do not move', async () => {
  await withFixture('taskbar-hover-click', 'gap-hit-area', { contextOptions: VIEWPORT }, async ({ page, base }) => {
    await open(page, base);
    const a = (await center(page, tileSelector('Alpha'))).box;
    const b = (await center(page, tileSelector('Beta'))).box;
    const gap = b.x - (a.x + a.width);
    assert.ok(gap >= 2.5 && gap <= 3.5, `visible faces keep the 3 px gap (measured ${gap})`);
    const midX = a.x + a.width + gap / 2;
    const y = a.y + a.height / 2;
    const hit = await page.evaluate(([x, py]) => {
      const element = document.elementFromPoint(x, py);
      return { insideTile: Boolean(element?.closest('.task-button')), tag: element?.className ?? element?.tagName };
    }, [midX, y]);
    assert.equal(hit.insideTile, true, `pointer in the gap hits a tile, not the strip (hit ${hit.tag})`);

    // Real pointer: crossing a -> gap -> b fires at most one leave on tile A and the preview timer is never reset by the gap.
    await page.evaluate(() => {
      window.__leaves = 0;
      document.querySelectorAll('.task-button').forEach((button) => button.addEventListener('mouseleave', () => { window.__leaves += 1; }));
    });
    await page.mouse.move(a.x + a.width / 2, y);
    await page.mouse.move(midX, y);
    assert.equal(await page.evaluate(() => window.__leaves), 0, 'entering the gap does not leave tile A');
  });
});
