import assert from 'node:assert/strict';
import { mkdirSync } from 'node:fs';
import test from 'node:test';
import { resultsPath } from '../support/browser.mjs';
import { useBrowser, withFixture } from '../support/harness.mjs';

// Movable + symmetric-resizable panel in real Chromium (mockup concept #1 "whole header is the handle"): the PRODUCTION
// MovablePanelController, chrome and stylesheet around a neutral host panel (fixture tests/browser/movable-panel/main.ts) behind the
// real @tauri-apps/api transport. Rust is stood in for by tests/browser/support/fakePanelGeometry.ts: it clamps like the contract,
// records every accepted `set_panel_geometry` request, saves commits, and resizes the "window" through page.setViewportSize.
// Fixture geometry: work area 0..1920, dock under "Commands" at x=960, default 460x420, min 416x320, max 1200x900, margin 8.
// Pinned: cursors (grab / grabbing / ew / ns / nesw / nwse), header tabs and close never move the panel, amber wall hits, live
// symmetric rails with min/max/edge flags, Escape restores, double-click on a rail resets, the keyboard map with one commit 400 ms
// after the last key, chip and readout texts, flush on close, reopen -> `Adjusted`.
useBrowser();

const PANEL = 'movable-panel';
const VIEW = { contextOptions: { viewport: { width: 460, height: 420 } } };
const MINUS = '−';

const flat = (value) => value.replace(/\s+/g, ' ').trim();
const root = (page) => page.locator('.js-movable-panel');
const header = (page) => page.getByTestId('header');
const title = (page) => page.getByTestId('title');
const chip = (page) => page.locator('.chip.state');
// Segments joined by one space: <b>/<em> spacing is CSS, not content.
const readoutText = (page) => page.locator('.readout').evaluate((el) => [...el.childNodes].map((node) => (node.textContent ?? '').replace(/\s+/g, ' ').trim()).filter(Boolean).join(' '));
const settle = (page, ms = 150) => page.evaluate((delay) => new Promise((resolve) => setTimeout(resolve, delay)), ms);
const announce = async (page) => ((await page.locator('.sr').textContent()) ?? '').trim();
const requests = (page) => page.evaluate(() => window.fixture.requests());
const rejected = (page) => page.evaluate(() => window.fixture.rejected());
const saved = (page) => page.evaluate(() => window.fixture.saved());
const viewport = (page) => page.evaluate(() => ({ width: window.innerWidth, height: window.innerHeight }));
const commits = async (page) => (await requests(page)).filter((request) => request.commit);
const cursorOf = (page, selector) => page.evaluate((target) => getComputedStyle(document.querySelector(target)).cursor, selector);
const shot = async (page, name) => {
  mkdirSync(resultsPath('movable-panel'), { recursive: true });
  await page.screenshot({ path: resultsPath('movable-panel', `${name}.png`) });
};

async function open(page, base) {
  await page.exposeFunction('__rustResize', (width, height) => page.setViewportSize({ width, height }));
  await page.goto(base);
  await page.waitForFunction("document.documentElement.dataset.ready === 'true'");
  await chip(page).waitFor();
}
const waitSize = (page, width, height) => page.waitForFunction(([w, h]) => window.innerWidth === w && window.innerHeight === h, [width, height]);
const waitCommit = (page, count = 1) => page.waitForFunction((expected) => window.fixture.requests().filter((request) => request.commit).length >= expected, count);
const waitChip = (page, text) => page.waitForFunction((expected) => document.querySelector('.chip.state')?.textContent?.trim() === expected, text);
async function center(locator) {
  const box = await locator.boundingBox();
  assert.ok(box, 'element is visible');
  return { x: box.x + box.width / 2, y: box.y + box.height / 2, box };
}
/** Press at `from`, then move to `to` in a few steps, leaving the button down. */
async function dragStart(page, from, to, steps = 6) {
  await page.mouse.move(from.x, from.y);
  await page.mouse.down();
  await page.mouse.move(to.x, to.y, { steps });
}
const rail = (page, dir) => page.locator(`.h.h-${dir}`);

// ------------------------------------------------------------------------------------------------------ chrome

test('chrome: grab dots, a Default chip, five rails and the right cursor on every zone', async () => {
  await withFixture(PANEL, 'chrome', VIEW, async ({ page, base }) => {
    await open(page, base);
    assert.equal(flat(await chip(page).innerText()), 'Default');
    assert.equal(await chip(page).locator('svg').count(), 0, 'Default carries no disk icon');
    const dots = page.locator('.grab-dots');
    assert.equal(await dots.getAttribute('aria-hidden'), 'true');
    const dotBox = await dots.boundingBox();
    assert.ok(dotBox && dotBox.width > 4 && dotBox.height > 4, 'grab dots are drawn');
    assert.equal(await cursorOf(page, '[data-testid="title"]'), 'grab', 'the whole header is a grab handle');
    assert.notEqual(await cursorOf(page, '[role="tab"]'), 'grab', 'tabs keep their own cursor');
    assert.equal(await page.locator('.readout').getAttribute('aria-hidden'), 'true');
    for (const [dir, cursor] of [['l', 'ew-resize'], ['r', 'ew-resize'], ['b', 'ns-resize'], ['bl', 'nesw-resize'], ['br', 'nwse-resize']]) {
      assert.equal(await cursorOf(page, `.h.h-${dir}`), cursor, `${dir} rail`);
      assert.equal(await rail(page, dir).getAttribute('aria-hidden'), 'true');
      assert.equal(await page.evaluate((d) => getComputedStyle(document.querySelector(`.h.h-${d}`)).pointerEvents, dir), 'auto');
    }
    assert.equal(await page.evaluate(() => getComputedStyle(document.querySelector('.h').parentElement).pointerEvents), 'none', 'the chrome overlay never blocks the panel');
    const left = await rail(page, 'l').boundingBox();
    const hdr = await header(page).boundingBox();
    assert.ok(left.x <= 1 && left.width <= 14, 'the left rail hugs the left edge');
    assert.ok(Math.abs(left.y - (hdr.y + hdr.height)) <= 3, 'side rails start under the header so they never cover its controls');
    assert.equal(await rail(page, 'br').evaluate((el) => { const r = el.getBoundingClientRect(); return r.right >= window.innerWidth - 1 && r.bottom >= window.innerHeight - 1; }), true, 'the corner rail sits in the corner');
    await shot(page, 'chrome');
  });
});

test('chrome: hovering the header tints it with a background image (the colour stays the surface own)', async () => {
  await withFixture(PANEL, 'hover-tint', VIEW, async ({ page, base }) => {
    await open(page, base);
    const before = await header(page).evaluate((el) => getComputedStyle(el).backgroundImage);
    const at = await center(title(page));
    await page.mouse.move(at.x, at.y);
    const after = await header(page).evaluate((el) => getComputedStyle(el).backgroundImage);
    assert.notEqual(after, before);
    assert.match(after, /gradient/);
  });
});

// ------------------------------------------------------------------------------------------------------ move

test('move: a real header drag moves the centre live, reads "x N · +D from Commands", commits once, saves the absolute centre', async () => {
  await withFixture(PANEL, 'move', VIEW, async ({ page, base }) => {
    await open(page, base);
    const from = await center(title(page));
    await dragStart(page, from, { x: from.x + 100, y: from.y });
    assert.equal(await root(page).evaluate((el) => el.classList.contains('moving')), true, 'moving state while dragging');
    assert.equal(await page.evaluate(() => document.documentElement.style.cursor || getComputedStyle(document.documentElement).cursor), 'grabbing');
    await page.waitForFunction(() => window.fixture.requests().some((request) => request.centerX === 1060));
    assert.equal(await readoutText(page), 'x 1060 · +100 from Commands');
    assert.deepEqual(await commits(page), [], 'nothing is committed while dragging');
    assert.equal(await page.evaluate(() => window.getSelection()?.toString() ?? ''), '', 'dragging selects no text');
    await page.mouse.up();
    await waitCommit(page);
    assert.deepEqual(await commits(page), [{ centerX: 1060, width: 460, height: 420, commit: true }]);
    assert.deepEqual(await saved(page), { width: 460, height: 420, centerX: 1060 }, 'the centre is stored as an absolute x');
    assert.deepEqual(await viewport(page), { width: 460, height: 420 }, 'a move never resizes');
    assert.equal(await chip(page).evaluate((el) => el.classList.contains('flash')), true);
    assert.equal(flat(await chip(page).innerText()), 'Saved');
    await waitChip(page, 'Moved · x 1060');
    assert.equal(await chip(page).locator('svg path').getAttribute('d'), 'M1.5 1.5h5.5l1.5 1.5v5.5h-7z M3 1.5v2.5h3.5V1.5');
    assert.deepEqual(await rejected(page), []);
    await shot(page, 'moved');
  });
});

test('move: 3 px is a click, 4 px is a move; vertical travel never moves; the header double-click does nothing', async () => {
  await withFixture(PANEL, 'threshold', VIEW, async ({ page, base }) => {
    await open(page, base);
    const from = await center(title(page));
    await dragStart(page, from, { x: from.x + 3, y: from.y + 2 }, 3);
    await page.mouse.up();
    assert.deepEqual(await requests(page), [], 'under the threshold nothing is sent');
    assert.equal((await page.evaluate(() => window.fixture.clicks())).header, 1, 'it was a click');
    await dragStart(page, from, { x: from.x, y: from.y + 120 }, 4);
    await page.mouse.up();
    assert.deepEqual(await requests(page), [], 'vertical travel alone never starts a move');
    await title(page).dblclick();
    assert.deepEqual(await requests(page), []);
    await dragStart(page, from, { x: from.x + 4, y: from.y }, 1);
    await page.waitForFunction(() => window.fixture.requests().length > 0);
    await page.mouse.up();
    await waitCommit(page);
  });
});

test('move: tabs and the close button stay clickable and never grab the panel', async () => {
  await withFixture(PANEL, 'controls', VIEW, async ({ page, base }) => {
    await open(page, base);
    const tab = page.getByRole('tab', { name: 'General' });
    const from = await center(tab);
    await dragStart(page, from, { x: from.x + 150, y: from.y });
    await page.mouse.up();
    assert.deepEqual(await requests(page), [], 'dragging from a tab moves nothing');
    await tab.click();
    await page.getByRole('button', { name: 'Close panel' }).click();
    const clicks = await page.evaluate(() => window.fixture.clicks());
    assert.equal(clicks.tab, 1);
    assert.equal(clicks.close, 1);
    assert.deepEqual(await requests(page), [], 'clicks do not move or save anything');
  });
});

test('move: pushing past a wall clamps 8 px inside, flags the edge in amber and clears it on release', async () => {
  await withFixture(PANEL, 'walls', VIEW, async ({ page, base }) => {
    await open(page, base);
    const from = await center(title(page));
    await dragStart(page, from, { x: from.x + 40, y: from.y }, 4);
    await page.waitForFunction(() => window.fixture.requests().some((request) => request.centerX === 1000));
    const moving = await root(page).evaluate((el) => getComputedStyle(el).boxShadow);
    await page.mouse.move(from.x - 3000, from.y, { steps: 8 });
    await page.waitForFunction(() => document.querySelector('.js-movable-panel')?.getAttribute('data-hitx') === 'left');
    assert.match(await readoutText(page), /^x 238 · .* from Commands edge$/);
    assert.match(await readoutText(page), new RegExp(`${MINUS}722 from Commands`));
    const hit = await root(page).evaluate((el) => getComputedStyle(el).boxShadow);
    assert.match(hit, /inset/, 'the wall hit is an inset ring (no outer shadow outside the window)');
    assert.notEqual(hit, moving, 'the hit ring differs from the plain moving ring');
    assert.equal((await requests(page)).at(-1).centerX, 238, '8 px margin + half the width');
    await page.mouse.up();
    assert.equal(await root(page).getAttribute('data-hitx'), null);
    await waitCommit(page);
    assert.equal((await commits(page))[0].centerX, 238);
    await page.mouse.move(0, 0);
    await dragStart(page, await center(title(page)), { x: 5000, y: 200 }, 8);
    await page.waitForFunction(() => document.querySelector('.js-movable-panel')?.getAttribute('data-hitx') === 'right');
    await page.mouse.up();
    await waitCommit(page, 2);
    assert.equal((await commits(page)).at(-1).centerX, 1920 - 8 - 230, 'right wall: work right - margin - half the width');
    assert.deepEqual(await rejected(page), []);
  });
});

// ------------------------------------------------------------------------------------------------------ symmetric resize

test('chrome: a hovered resize rail is drawn in the muted neutral token, not the accent', async () => {
  await withFixture(PANEL, 'rail-colour', VIEW, async ({ page, base }) => {
    await open(page, base);
    const resolved = (token) => page.evaluate((name) => {
      const probe = document.createElement('i');
      probe.style.color = `var(${name})`;
      document.body.append(probe);
      const color = getComputedStyle(probe).color;
      probe.remove();
      return color;
    }, token);
    const muted = await resolved('--js-color-text-muted');
    const accent = await resolved('--js-color-accent');
    assert.notEqual(muted, accent, 'the fixture theme distinguishes muted from accent');
    for (const dir of ['r', 'l', 'b']) {
      const c = await center(rail(page, dir));
      await page.mouse.move(c.x, c.y);
      await page.waitForFunction((d) => parseFloat(getComputedStyle(document.querySelector(`.h.h-${d}`), '::after').opacity) === 1, dir);
      const style = await page.evaluate((d) => { const after = getComputedStyle(document.querySelector(`.h.h-${d}`), '::after'); return { bg: after.backgroundColor }; }, dir);
      assert.equal(style.bg, muted, `${dir} rail background`);
    }
    for (const dir of ['bl', 'br']) {
      const c = await center(rail(page, dir));
      await page.mouse.move(c.x, c.y);
      await page.waitForFunction((d) => parseFloat(getComputedStyle(document.querySelector(`.h.h-${d}`), '::after').opacity) === 1, dir);
      const border = await page.evaluate((d) => { const after = getComputedStyle(document.querySelector(`.h.h-${d}`), '::after'); return [after.borderBottomColor, after[d === 'bl' ? 'borderLeftColor' : 'borderRightColor']]; }, dir);
      assert.deepEqual(border, [muted, muted], `${dir} corner borders`);
    }
  });
});

test('resize: the right rail grows both edges (width + 2 dx) live, centre unchanged, one commit on release', async () => {
  await withFixture(PANEL, 'rail-r', VIEW, async ({ page, base }) => {
    await open(page, base);
    const start = await center(rail(page, 'r'));
    await dragStart(page, start, { x: start.x + 60, y: start.y });
    await waitSize(page, 580, 420);
    assert.equal(await readoutText(page), '580 × 420 center 960');
    assert.equal(await root(page).evaluate((el) => el.classList.contains('sym-hover')), true);
    assert.deepEqual(await commits(page), []);
    assert.equal(await page.evaluate(() => document.documentElement.style.cursor || getComputedStyle(document.documentElement).cursor), 'ew-resize', 'the resize cursor sticks while dragging');
    await page.mouse.up();
    await waitCommit(page);
    assert.deepEqual(await commits(page), [{ centerX: 960, width: 580, height: 420, commit: true }]);
    assert.deepEqual(await saved(page), { width: 580, height: 420 }, 'docked: no centre is stored');
    assert.equal(await root(page).evaluate((el) => el.classList.contains('sym-hover')), false);
    await waitChip(page, 'Remembered');
    await shot(page, 'resized');
  });
});

test('resize: left rail inward narrows both edges, bottom rail changes only the height, corners change both', async () => {
  await withFixture(PANEL, 'rails', VIEW, async ({ page, base }) => {
    await open(page, base);
    let r = await center(rail(page, 'l'));
    await dragStart(page, r, { x: r.x + 22, y: r.y }, 4);
    await page.mouse.up();
    await waitSize(page, 416, 420);
    assert.equal((await requests(page)).at(-1).centerX, 960, 'symmetric: the centre does not move');
    r = await center(rail(page, 'b'));
    await dragStart(page, r, { x: r.x + 200, y: r.y + 50 }, 4);
    await page.mouse.up();
    await waitSize(page, 416, 470);
    r = await center(rail(page, 'br'));
    await dragStart(page, r, { x: r.x + 30, y: r.y + 30 }, 4);
    await page.mouse.up();
    await waitSize(page, 476, 500);
    r = await center(rail(page, 'bl'));
    await dragStart(page, r, { x: r.x - 20, y: r.y + 20 }, 4);
    await page.mouse.up();
    await waitSize(page, 516, 520);
    await waitCommit(page, 4);
    assert.deepEqual((await commits(page)).map(({ width, height }) => [width, height]), [[416, 420], [416, 470], [476, 500], [516, 520]]);
    assert.ok((await commits(page)).every((request) => request.centerX === 960));
    assert.deepEqual(await rejected(page), []);
  });
});

test('resize: min and max are flagged on the readout and as data-hitw / data-hith, clamped by Rust and the controller', async () => {
  await withFixture(PANEL, 'limits', VIEW, async ({ page, base }) => {
    await open(page, base);
    let r = await center(rail(page, 'r'));
    await dragStart(page, r, { x: r.x + 900, y: r.y }, 8);
    await waitSize(page, 1200, 420);
    await page.waitForFunction(() => document.querySelector('.js-movable-panel')?.getAttribute('data-hitw') === 'max');
    assert.equal(await readoutText(page), '1200 × 420 max center 960');
    await page.mouse.move(2, r.y, { steps: 10 });
    await waitSize(page, 416, 420);
    await page.waitForFunction(() => document.querySelector('.js-movable-panel')?.getAttribute('data-hitw') === 'min');
    assert.match(await readoutText(page), /^416 × 420 min center 960$/);
    await page.mouse.up();
    assert.equal(await root(page).getAttribute('data-hitw'), null, 'hit flags clear on release');
    r = await center(rail(page, 'b'));
    await dragStart(page, r, { x: r.x, y: r.y + 3000 }, 10);
    await page.waitForFunction(() => document.querySelector('.js-movable-panel')?.getAttribute('data-hith') === 'max');
    await waitSize(page, 416, 900);
    await page.mouse.up();
    assert.deepEqual(await rejected(page), [], 'the controller clamps before it asks Rust');
  });
});

test('resize: near a wall the panel stops 8 px short and reports edge (a wall beats max)', async () => {
  await withFixture(PANEL, 'edge', VIEW, async ({ page, base }) => {
    await open(page, base);
    await page.evaluate(() => window.fixture.setWorkArea(0, 1000));
    await page.evaluate(() => window.fixture.reopen());
    await waitChip(page, 'Default');
    const from = await center(title(page));
    await dragStart(page, from, { x: from.x - 400, y: from.y }, 6);
    await page.mouse.up();
    await waitCommit(page);
    assert.equal((await commits(page))[0].centerX, 362, 'dock 762 (work right 1000 - 8 - 230) minus 400');
    const r = await center(rail(page, 'r'));
    await dragStart(page, r, { x: r.x + 900, y: r.y }, 8);
    await page.waitForFunction(() => document.querySelector('.js-movable-panel')?.getAttribute('data-hitw') === 'edge');
    assert.match(await readoutText(page), /^708 × 420 edge center 362$/);
    await page.mouse.up();
    await waitCommit(page, 2);
    assert.deepEqual((await commits(page)).at(-1), { centerX: 362, width: 708, height: 420, commit: true }, 'the left wall (8) limits the symmetric width');
  });
});

// ------------------------------------------------------------------------------------------------------ cancel and reset

test('Escape during a move restores the start spot with commit:false, reads "cancelled", saves nothing', async () => {
  await withFixture(PANEL, 'esc-move', VIEW, async ({ page, base }) => {
    await open(page, base);
    const from = await center(title(page));
    await dragStart(page, from, { x: from.x + 120, y: from.y });
    await page.waitForFunction(() => window.fixture.requests().some((request) => request.centerX === 1080));
    await page.keyboard.press('Escape');
    await page.waitForFunction(() => window.fixture.requests().at(-1)?.centerX === 960);
    assert.deepEqual((await requests(page)).at(-1), { centerX: 960, width: 460, height: 420, commit: false });
    assert.equal(await readoutText(page), 'cancelled');
    assert.equal(await root(page).evaluate((el) => el.classList.contains('moving')), false);
    await page.mouse.up();
    await settle(page);
    assert.deepEqual(await commits(page), []);
    assert.equal(await saved(page), null);
    assert.equal(flat(await chip(page).innerText()), 'Default');
  });
});

test('Escape during a resize restores the start size; Escape with nothing dragged still reaches the page', async () => {
  await withFixture(PANEL, 'esc-resize', VIEW, async ({ page, base }) => {
    await open(page, base);
    await page.evaluate(() => { window.escapes = 0; window.addEventListener('keydown', (event) => { if (event.key === 'Escape') window.escapes += 1; }); });
    const r = await center(rail(page, 'br'));
    await dragStart(page, r, { x: r.x + 80, y: r.y + 60 });
    await waitSize(page, 620, 480);
    await page.keyboard.press('Escape');
    await waitSize(page, 460, 420);
    assert.equal(await readoutText(page), 'cancelled');
    assert.equal(await page.evaluate(() => window.escapes), 0, 'the surface close handler never sees the drag-cancelling Escape');
    await page.mouse.up();
    assert.deepEqual(await commits(page), []);
    await page.keyboard.press('Escape');
    assert.equal(await page.evaluate(() => window.escapes), 1, 'Escape outside a drag passes through');
  });
});

test('double-clicking a rail resets to the default size and commits at once', async () => {
  await withFixture(PANEL, 'dblclick', VIEW, async ({ page, base }) => {
    await open(page, base);
    const r = await center(rail(page, 'r'));
    await dragStart(page, r, { x: r.x + 50, y: r.y }, 4);
    await page.mouse.up();
    await waitSize(page, 560, 420);
    await waitCommit(page);
    const target = await center(rail(page, 'br'));
    await page.mouse.dblclick(target.x, target.y);
    await waitSize(page, 460, 420);
    await waitCommit(page, 2);
    assert.deepEqual((await commits(page)).at(-1), { centerX: 960, width: 460, height: 420, commit: true });
    assert.equal(await readoutText(page), '460 × 420 DEFAULT SIZE');
    assert.equal(await announce(page), 'Width 460, height 420');
    await waitChip(page, 'Default');
  });
});

// ------------------------------------------------------------------------------------------------------ keyboard

test('keyboard: Alt+Shift+arrows move 20 px, a burst commits once ~400 ms after the last key, with announcement and Saved chip', async () => {
  await withFixture(PANEL, 'keys-move', VIEW, async ({ page, base }) => {
    await open(page, base);
    await root(page).focus();
    await page.keyboard.press('Alt+Shift+ArrowRight');
    await page.keyboard.press('Alt+Shift+ArrowRight');
    await page.waitForFunction(() => window.fixture.requests().some((request) => request.centerX === 1000));
    assert.deepEqual(await commits(page), [], 'no commit while keys are still arriving');
    assert.equal(await root(page).evaluate((el) => el.classList.contains('kbd-focus')), true, 'the focus ring shows for keyboard use');
    await waitCommit(page);
    assert.deepEqual(await commits(page), [{ centerX: 1000, width: 460, height: 420, commit: true }]);
    assert.equal(await announce(page), 'Center 1000, 40 right of Commands');
    assert.equal(flat(await chip(page).innerText()), 'Saved');
    await settle(page, 500);
    assert.equal((await commits(page)).length, 1, 'one commit for the whole burst');
    await waitChip(page, 'Moved · x 1000');
    await page.keyboard.press('Alt+Shift+ArrowLeft');
    await waitCommit(page, 2);
    assert.equal(await announce(page), 'Center 980, 20 right of Commands');
    assert.deepEqual(await rejected(page), []);
  });
});

test('keyboard: Alt+arrows resize symmetrically (width +-20, height +-20), Alt+Home resets now, Alt+Shift+Home re-docks now', async () => {
  await withFixture(PANEL, 'keys-size', VIEW, async ({ page, base }) => {
    await open(page, base);
    await root(page).focus();
    await page.keyboard.press('Alt+ArrowRight');
    await waitSize(page, 480, 420);
    await page.keyboard.press('Alt+ArrowDown');
    await waitSize(page, 480, 440);
    await page.keyboard.press('Alt+ArrowLeft');
    await page.keyboard.press('Alt+ArrowLeft');
    await waitSize(page, 440, 440);
    await page.keyboard.press('Alt+ArrowUp');
    await waitSize(page, 440, 420);
    await waitCommit(page);
    assert.deepEqual((await commits(page)).at(-1), { centerX: 960, width: 440, height: 420, commit: true });
    assert.equal(await announce(page), 'Width 440, height 420');
    await page.keyboard.press('Alt+Home');
    await waitSize(page, 460, 420);
    assert.equal(await readoutText(page), '460 × 420 DEFAULT SIZE');
    await waitCommit(page, 2);
    await page.keyboard.press('Alt+Shift+ArrowRight');
    await waitCommit(page, 3);
    await page.keyboard.press('Alt+Shift+Home');
    await page.waitForFunction(() => window.fixture.requests().at(-1)?.centerX === 960 && window.fixture.requests().at(-1)?.commit);
    assert.equal(await readoutText(page), 'DOCKED Commands');
    assert.equal(await announce(page), 'Center 960, docked under Commands');
    assert.deepEqual(await saved(page), { width: 460, height: 420 }, 'docked again: the stored centre is dropped');
    await waitChip(page, 'Default');
  });
});

test('keyboard: handled keys do not scroll or navigate; typing in an input is left alone', async () => {
  await withFixture(PANEL, 'keys-guard', VIEW, async ({ page, base }) => {
    await open(page, base);
    await page.getByLabel('Name').focus();
    await page.keyboard.press('Alt+Shift+ArrowRight');
    await page.keyboard.press('Alt+ArrowLeft');
    await settle(page, 600);
    assert.deepEqual(await requests(page), []);
    await page.locator('.xterm textarea').focus();
    await page.keyboard.press('Alt+Shift+ArrowRight');
    await settle(page, 500);
    assert.deepEqual(await requests(page), [], 'keys typed into the terminal never move the panel');
    await root(page).focus();
    const url = page.url();
    await page.keyboard.press('Alt+ArrowLeft');
    await waitSize(page, 440, 420);
    assert.equal(page.url(), url, 'Alt+Left resizes, it does not navigate back');
  });
});

test('closing the panel flushes a pending key commit immediately', async () => {
  await withFixture(PANEL, 'flush', VIEW, async ({ page, base }) => {
    await open(page, base);
    await root(page).focus();
    await page.keyboard.press('Alt+Shift+ArrowRight');
    await page.waitForFunction(() => window.fixture.requests().length === 1);
    await page.getByRole('button', { name: 'Close panel' }).click();
    await page.waitForFunction(() => window.fixture.saved() !== null, null, { timeout: 300 });
    assert.deepEqual(await saved(page), { width: 460, height: 420, centerX: 980 });
  });
});

// ------------------------------------------------------------------------------------------------------ reopen

test('reopen: a remembered spot that no longer fits is clamped and the chip reads Adjusted; a new gesture clears it', async () => {
  await withFixture(PANEL, 'reopen', VIEW, async ({ page, base }) => {
    await open(page, base);
    const from = await center(title(page));
    await dragStart(page, from, { x: from.x + 700, y: from.y }, 8);
    await page.mouse.up();
    await waitCommit(page);
    const farRight = (await commits(page))[0].centerX;
    assert.ok(farRight > 1500);
    await page.evaluate(() => window.fixture.setWorkArea(0, 1400));
    await page.evaluate(() => window.fixture.reopen());
    await waitChip(page, 'Adjusted');
    assert.equal(await chip(page).locator('svg').count(), 1, 'Adjusted shows the disk icon');
    assert.equal((await saved(page)).centerX, farRight, 'the clamped value is not written back');
    await page.evaluate(() => window.fixture.setWorkArea(0, 1920));
    await page.evaluate(() => window.fixture.reopen());
    await waitChip(page, `Moved · x ${farRight}`);
    const next = await center(title(page));
    await dragStart(page, next, { x: next.x - 60, y: next.y }, 4);
    await page.mouse.up();
    await waitCommit(page, 2);
  });
});

test('reopen: with nothing remembered the panel docks under its anchor and reads Default; a docked resize reads Remembered', async () => {
  await withFixture(PANEL, 'reopen-default', VIEW, async ({ page, base }) => {
    await open(page, base);
    await page.evaluate(() => window.fixture.reopen());
    await waitChip(page, 'Default');
    await page.evaluate(() => window.fixture.seedSaved({ width: 520, height: 420 }));
    await page.evaluate(() => window.fixture.reopen());
    await waitSize(page, 520, 420);
    await waitChip(page, 'Remembered');
  });
});
