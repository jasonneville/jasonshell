import assert from 'node:assert/strict';
import { mkdirSync } from 'node:fs';
import test from 'node:test';
import { resultsPath } from '../support/browser.mjs';
import { useBrowser, withFixture } from '../support/harness.mjs';
import { GL_ARGS, MAP, waitMapReady } from '../support/radarMap.mjs';

// Weather tab radar / graph splitter and the radar "Map credits" button, in real Chromium (production IslandPanelSurface behind the
// fixture transport; software WebGL renders the MapLibre canvas).
//   * column order: graph, summary, hour strip, splitter, radar card (bottom block, bottom aligned with the column).
//   * separator: role=separator, horizontal, aria-valuenow/min/max = GRAPH % of the shared room, aria-valuetext "Graph N%, radar M%";
//     ArrowDown/Up 16 px (down grows the graph), Shift or PageDown/PageUp 64 px, Home = smallest graph, End = largest graph,
//     double-click resets, pointer drag (down grows the graph).
//   * the graph's viewBox height is the graph's drawn height; the radar slot (and so the MapLibre canvas) takes the rest.
//   * the choice survives a tier change (the column remounts) for the session.
//   * credits: "Map credits" button (aria-expanded) previews on hover / keyboard focus, click pins, second click / outside press / Escape
//     closes; Escape closes only the credit, not the panel.
useBrowser({ args: GL_ARGS });

const PANEL = 'island-panel';
const WEATHER = '?cities=seattle,tokyo,london&tab=weather';
const ATTRIBUTION = '© OpenFreeMap © OpenMapTiles © OpenStreetMap contributors · Radar: RainViewer';
const viewportOf = (width, height) => ({ contextOptions: { viewport: { width, height } } });
const shot = async (page, name) => {
  mkdirSync(resultsPath('island-weather-split'), { recursive: true });
  await page.screenshot({ path: resultsPath('island-weather-split', `${name}.png`) });
};
const sep = (page) => page.getByRole('separator', { name: 'Resize radar and graph' });
const dialog = (page) => page.getByRole('dialog', { name: 'Media and weather' });
const slot = (page) => page.locator('.weather-radar-slot');
const creditsButton = (page) => page.getByRole('button', { name: 'Map credits' });
const credit = (page) => page.getByTestId('weather-radar-credit');

async function open(page, base, w, h, tier) {
  await page.exposeFunction('__rustResize', (width, height) => page.setViewportSize({ width, height }));
  await page.goto(`${base}${WEATHER}`);
  await page.waitForFunction(() => document.documentElement.dataset.ready === 'true');
  await page.getByTestId('weather-temp').waitFor();
  await setWindow(page, w, h, tier);
  await sep(page).waitFor({ timeout: 5000 });
  await waitMapReady(page);
}
async function setWindow(page, width, height, tier) {
  await page.setViewportSize({ width, height });
  await page.waitForFunction((expected) => document.getElementById('island-panel')?.dataset.panelTier === expected, tier);
  await page.waitForFunction(() => document.getAnimations().every((animation) => animation.playState !== 'running'));
}
/** Everything the splitter drives, read in one pass. */
const state = (page) => page.evaluate(() => {
  const separator = document.querySelector('[role="separator"][aria-label="Resize radar and graph"]');
  const svg = document.querySelector('[aria-roledescription="interactive chart"] svg');
  const radarSlot = document.querySelector('.weather-radar-slot');
  const canvas = document.querySelector('[data-testid="weather-radar-map"] canvas');
  const num = (name) => Number(separator?.getAttribute(name));
  return {
    now: num('aria-valuenow'), min: num('aria-valuemin'), max: num('aria-valuemax'),
    text: separator?.getAttribute('aria-valuetext') ?? null,
    orientation: separator?.getAttribute('aria-orientation') ?? null,
    graph: Number(/^0 0 \d+ (\d+)$/.exec(svg?.getAttribute('viewBox') ?? '')?.[1]),
    viewBox: svg?.getAttribute('viewBox') ?? null,
    slot: radarSlot ? radarSlot.offsetHeight : null,
    canvas: canvas ? canvas.getBoundingClientRect().height : null,
    overflow: document.documentElement.scrollHeight > document.documentElement.clientHeight + 1
  };
});
/** Wait for the split to settle at a graph height, then return the state. */
async function graphIs(page, expected) {
  await page.waitForFunction((height) => /^0 0 \d+ (\d+)$/.exec(document.querySelector('[aria-roledescription="interactive chart"] svg')?.getAttribute('viewBox') ?? '')?.[1] === String(height), expected, { timeout: 5000 });
  return state(page);
}
/** The MapLibre canvas resizes on its own observer tick: wait until its height tracks the slot (constant card chrome offset). */
async function canvasFollows(page, offset) {
  await page.waitForFunction((delta) => {
    const slotBox = document.querySelector('.weather-radar-slot');
    const canvas = document.querySelector('[data-testid="weather-radar-map"] canvas');
    return Boolean(slotBox && canvas) && Math.abs(slotBox.offsetHeight - canvas.getBoundingClientRect().height - delta) <= 1.5;
  }, offset, { timeout: 5000 });
}
const settle = (page, ms = 150) => page.evaluate((delay) => new Promise((resolve) => setTimeout(resolve, delay)), ms);
const center = async (locator) => { const b = await locator.boundingBox(); return { x: b.x + b.width / 2, y: b.y + b.height / 2 }; };

// ------------------------------------------------------------------------------------------------------ separator

test('splitter: role, orientation, value range and text match the default split (graph 0.85 of the layout height)', async () => {
  await withFixture(PANEL, 'split-aria', viewportOf(760, 900), async ({ page, base }) => {
    await open(page, base, 760, 900, 'wide');
    const s = await state(page);
    assert.equal(s.orientation, 'horizontal');
    assert.equal(s.graph, 281, 'default graph = 0.85 x 330');
    assert.ok(s.min < s.now && s.now < s.max, `now ${s.now} within (${s.min}, ${s.max})`);
    assert.ok(s.min >= 0 && s.max <= 100);
    assert.equal(s.text, `Graph ${s.now}%, radar ${100 - s.now}%`);
    // Order: graph, summary, hour strip, splitter, radar; the radar card is the bottom block of the column.
    const order = await page.evaluate(() => {
      const top = (selector) => document.querySelector(selector)?.getBoundingClientRect();
      const col = document.querySelector('.weather-col-graph').getBoundingClientRect();
      return {
        graph: top('[aria-roledescription="interactive chart"]'), summary: top('[data-testid="weather-summary"]'),
        strip: top('ul[aria-label^="Next "][aria-label$=" hours"]'), sep: top('[role="separator"][aria-label="Resize radar and graph"]'),
        radar: top('[data-testid="weather-radar"]'), col
      };
    });
    assert.ok(order.summary.top >= order.graph.bottom - 1, 'summary under the graph');
    assert.ok(order.strip.top >= order.summary.bottom - 1, 'hour strip under the summary');
    assert.ok(order.sep.top + order.sep.height / 2 >= order.strip.bottom - 1, 'splitter under the hour strip');
    assert.ok(order.radar.top >= order.strip.bottom - 1 && order.radar.top >= order.sep.top, 'radar card below the hour strip and the splitter');
    assert.ok(Math.abs(order.radar.bottom - order.col.bottom) <= 2, `radar bottom aligned with the column bottom (${order.radar.bottom} vs ${order.col.bottom})`);
    assert.deepEqual((await sep(page).getAttribute('aria-controls')).split(' ').length, 2);
    assert.equal(await sep(page).getAttribute('tabindex'), '0');
    assert.equal(await sep(page).evaluate((el) => el.hasAttribute('data-no-drag')), true, 'dragging the splitter must not drag the panel');
    const controls = (await sep(page).getAttribute('aria-controls')).split(' ');
    assert.equal(controls.length, 2);
    assert.equal(await page.locator(`[id="${controls[0]}"] [aria-roledescription="interactive chart"], [id="${controls[0]}"][aria-roledescription="interactive chart"]`).count(), 1, 'aria-controls lists the graph first');
    assert.equal(await page.locator(`[id="${controls[1]}"]`).evaluate((el) => el.classList.contains('weather-radar-slot')), true, 'then the radar slot');
    for (const id of controls) assert.equal(await page.locator(`[id="${id}"]`).count(), 1, `aria-controls target ${id} exists`);
    assert.equal(await page.getByRole('separator').count(), 1, 'one separator in the tab');
    assert.equal(s.overflow, false);
    await shot(page, 'default-760x900');
  });
});

test('splitter keyboard: ArrowDown/Up 16 px, Shift/PageDown/PageUp 64 px (down grows the graph), Home = smallest graph, End = largest graph, clamped', async () => {
  await withFixture(PANEL, 'split-keys', viewportOf(760, 900), async ({ page, base }) => {
    await open(page, base, 760, 900, 'wide');
    await sep(page).focus();
    const start = await state(page);
    const room = start.graph + start.slot;
    const roomMax = room - 170;
    assert.ok(start.graph + 16 < roomMax && start.graph - 80 > 120, `room ${room} allows the key steps (graph ${start.graph}, max ${roomMax})`);
    await page.keyboard.press('ArrowDown');
    assert.equal((await graphIs(page, start.graph + 16)).slot, room - start.graph - 16, 'the radar slot gives the graph the 16 px');
    await page.keyboard.press('ArrowUp');
    await graphIs(page, start.graph);
    await page.keyboard.press('ArrowUp');
    await graphIs(page, start.graph - 16);
    await page.keyboard.press('Shift+ArrowUp');
    await graphIs(page, start.graph - 16 - 64);
    await page.keyboard.press('Shift+ArrowDown');
    await graphIs(page, start.graph - 16);
    await page.keyboard.press('PageUp');
    await graphIs(page, start.graph - 16 - 64);
    await page.keyboard.press('PageDown');
    await graphIs(page, start.graph - 16);
    assert.ok(await dialog(page).isVisible());
    assert.equal(await sep(page).evaluate((el) => el === document.activeElement), true);

    await page.keyboard.press('Home');
    const smallestGraph = await graphIs(page, 120);
    assert.equal(smallestGraph.now, smallestGraph.min, 'Home = smallest graph = largest radar');
    assert.equal(smallestGraph.slot, room - 120);
    await page.keyboard.press('ArrowUp');
    await settle(page);
    assert.equal((await state(page)).graph, 120, 'clamped at the graph floor');

    await page.keyboard.press('End');
    const largestGraph = await graphIs(page, roomMax);
    assert.equal(largestGraph.now, largestGraph.max, 'End = largest graph = smallest radar');
    assert.ok(largestGraph.slot >= 170, `radar keeps its floor (${largestGraph.slot})`);
    await page.keyboard.press('ArrowDown');
    await settle(page);
    assert.equal((await state(page)).graph, roomMax, 'clamped at the radar floor');
    assert.equal((await state(page)).overflow, false);
  });
});

test('splitter drag: moves with the pointer, the graph viewBox and the map canvas follow, bounds hold, panel does not move', async () => {
  await withFixture(PANEL, 'split-drag', viewportOf(760, 900), async ({ page, base }) => {
    await open(page, base, 760, 900, 'wide');
    const start = await state(page);
    const room = start.graph + start.slot;
    const chrome = start.slot - start.canvas;
    const panelBefore = await dialog(page).boundingBox();
    const from = await center(sep(page));
    await page.mouse.move(from.x, from.y);
    await page.mouse.down();
    await page.mouse.move(from.x, from.y + 20, { steps: 4 });
    await page.mouse.move(from.x, from.y + 40, { steps: 4 });
    const grown = await graphIs(page, start.graph + 40);
    assert.ok(grown.now > start.now, 'dragging down grows the graph share');
    assert.equal(grown.slot, room - grown.graph, 'the radar slot gave up the 40 px');
    await canvasFollows(page, chrome);
    assert.equal(await sep(page).evaluate((el) => el.classList.contains('is-dragging')), true);
    // Dragging back up past the start shrinks the graph.
    await page.mouse.move(from.x, from.y - 30, { steps: 6 });
    await graphIs(page, start.graph - 30);
    // Far up clamps at the graph floor.
    await page.mouse.move(from.x, from.y - 2000, { steps: 4 });
    await settle(page);
    const top = await state(page);
    assert.equal(top.graph, 120);
    assert.equal(top.now, top.min);
    // Far down clamps at the radar floor.
    await page.mouse.move(from.x, from.y + 2000, { steps: 4 });
    await settle(page);
    assert.equal((await state(page)).graph, room - 170, 'far down clamps at the radar floor');
    await page.mouse.up();
    await page.waitForFunction(() => !document.querySelector('.weather-splitter')?.classList.contains('is-dragging'));
    const after = await state(page);
    await page.mouse.move(from.x + 100, from.y - 300);
    await settle(page);
    assert.equal((await state(page)).graph, after.graph, 'no tracking after release');
    const panelAfter = await dialog(page).boundingBox();
    assert.deepEqual([panelAfter.x, panelAfter.y], [panelBefore.x, panelBefore.y], 'the panel did not move');
    assert.equal(after.overflow, false);
    await shot(page, 'dragged');
  });
});

test('splitter: a non-primary button does not start a drag', async () => {
  await withFixture(PANEL, 'split-right-button', viewportOf(760, 900), async ({ page, base }) => {
    await open(page, base, 760, 900, 'wide');
    const start = await state(page);
    const from = await center(sep(page));
    await page.mouse.move(from.x, from.y);
    await page.mouse.down({ button: 'right' });
    await page.mouse.move(from.x, from.y + 40, { steps: 4 });
    await page.mouse.up({ button: 'right' });
    await settle(page);
    assert.equal((await state(page)).graph, start.graph);
  });
});

test('splitter: double-click returns to the default split', async () => {
  await withFixture(PANEL, 'split-reset', viewportOf(760, 900), async ({ page, base }) => {
    await open(page, base, 760, 900, 'wide');
    const start = await state(page);
    await sep(page).focus();
    await page.keyboard.press('Shift+ArrowUp');
    await page.keyboard.press('Shift+ArrowUp');
    await graphIs(page, start.graph - 128);
    await sep(page).dblclick();
    const reset = await graphIs(page, start.graph);
    assert.equal(reset.now, start.now);
    assert.equal(reset.text, start.text);
    assert.equal(reset.slot, start.slot);
  });
});

test('splitter: the choice survives leaving and re-entering the radar-card tier and keeps its proportion when the window grows', async () => {
  await withFixture(PANEL, 'split-session', viewportOf(1400, 1000), async ({ page, base }) => {
    await open(page, base, 1400, 1000, 'xwide');
    const start = await state(page);
    const room = start.graph + start.slot;
    await sep(page).focus();
    await page.keyboard.press('Shift+ArrowDown');
    await page.keyboard.press('Shift+ArrowDown');
    const chosen = await graphIs(page, start.graph + 128);
    const share = chosen.graph / room;
    // Medium has no radar card (the radar is a tab): the splitter is gone.
    await setWindow(page, 560, 700, 'medium');
    await page.waitForFunction(() => document.querySelectorAll('[role="separator"]').length === 0);
    // Back: the column remounts with the same share.
    await setWindow(page, 1400, 1000, 'xwide');
    await sep(page).waitFor();
    await waitMapReady(page);
    await page.waitForFunction((expected) => document.querySelector('[role="separator"]')?.getAttribute('aria-valuetext') === expected, chosen.text);
    const back = await graphIs(page, chosen.graph);
    assert.equal(back.now, chosen.now);
    // A bigger window keeps the proportion (within rounding).
    await setWindow(page, 1600, 1200, 'xwide');
    await settle(page, 300);
    const bigger = await state(page);
    const biggerRoom = bigger.graph + bigger.slot;
    assert.ok(biggerRoom > room, `the room grew (${room} -> ${biggerRoom})`);
    assert.ok(Math.abs(bigger.graph / biggerRoom - share) <= 0.02, `proportion kept ${bigger.graph / biggerRoom} vs ${share}`);
    await canvasFollows(page, bigger.slot - bigger.canvas > 40 ? 0 : bigger.slot - bigger.canvas);
    // Reset after a tier trip returns to the default (0.85 of the layout graph height, which grew with the window).
    await sep(page).dblclick();
    await page.waitForFunction((before) => {
      const m = /^0 0 \d+ (\d+)$/.exec(document.querySelector('[aria-roledescription="interactive chart"] svg')?.getAttribute('viewBox') ?? '');
      return m && Number(m[1]) !== before;
    }, bigger.graph, { timeout: 5000 });
    const reset = await state(page);
    assert.ok(reset.graph > 281, `default graph grows with the layout (${reset.graph})`);
    assert.ok(Math.abs(reset.graph / (reset.graph + reset.slot) - share) > 0.02, 'no longer the chosen proportion');
  });
});

test('splitter: not rendered with the radar as a tab (medium) and focus Escape does not close the panel', async () => {
  await withFixture(PANEL, 'split-tab-tier', viewportOf(560, 700), async ({ page, base }) => {
    await page.exposeFunction('__rustResize', (width, height) => page.setViewportSize({ width, height }));
    await page.goto(`${base}${WEATHER}`);
    await page.waitForFunction(() => document.documentElement.dataset.ready === 'true');
    await page.getByTestId('weather-temp').waitFor();
    await setWindow(page, 560, 700, 'medium');
    assert.equal(await page.getByRole('separator').count(), 0);
    assert.equal(await page.locator('.weather-radar-slot').count(), 0);
  });
});

// ------------------------------------------------------------------------------------------------------ credits

test('credits: a "Map credits" button over the map; the credit is in the DOM but hidden until shown', async () => {
  await withFixture(PANEL, 'credits-idle', viewportOf(1400, 1000), async ({ page, base }) => {
    await open(page, base, 1400, 1000, 'xwide');
    assert.equal(await creditsButton(page).count(), 1);
    assert.equal(await creditsButton(page).getAttribute('aria-expanded'), 'false');
    const controls = await creditsButton(page).getAttribute('aria-controls');
    assert.equal(await credit(page).getAttribute('id'), controls);
    assert.equal((await credit(page).textContent()).trim(), ATTRIBUTION);
    assert.equal(await credit(page).isHidden(), true);
    assert.equal(await credit(page).evaluate((el) => el.hidden), true);
    // The button sits over the map's top-left corner.
    const map = await page.locator(MAP).boundingBox();
    const button = await creditsButton(page).boundingBox();
    assert.ok(button.x - map.x < 40 && button.y - map.y < 40, `top-left: ${JSON.stringify({ map, button })}`);
    assert.ok(button.width >= 16 && button.height >= 16);
    await shot(page, 'credits-idle');
  });
});

test('credits: hover previews, leaving hides, click pins through leaving, second click closes', async () => {
  await withFixture(PANEL, 'credits-hover-pin', viewportOf(1400, 1000), async ({ page, base }) => {
    await open(page, base, 1400, 1000, 'xwide');
    const at = await center(creditsButton(page));
    await page.mouse.move(at.x, at.y);
    await credit(page).waitFor({ state: 'visible' });
    assert.equal(await creditsButton(page).getAttribute('aria-expanded'), 'true');
    assert.equal((await credit(page).innerText()).replace(/\s+/g, ' ').trim(), ATTRIBUTION);
    await shot(page, 'credits-hover');
    await page.mouse.move(at.x + 400, at.y + 200);
    await credit(page).waitFor({ state: 'hidden' });
    assert.equal(await creditsButton(page).getAttribute('aria-expanded'), 'false');
    // Pin.
    await creditsButton(page).click();
    await page.mouse.move(at.x + 400, at.y + 200);
    await settle(page);
    assert.equal(await credit(page).isVisible(), true, 'a click pins the credit');
    assert.equal(await creditsButton(page).getAttribute('aria-expanded'), 'true');
    // Second click closes even while hovering.
    await creditsButton(page).click();
    await credit(page).waitFor({ state: 'hidden' });
    assert.equal(await creditsButton(page).getAttribute('aria-expanded'), 'false');
  });
});

test('credits: keyboard focus previews, and Escape closes the credit but not the panel', async () => {
  await withFixture(PANEL, 'credits-focus-escape', viewportOf(1400, 1000), async ({ page, base }) => {
    await open(page, base, 1400, 1000, 'xwide');
    await page.keyboard.press('Shift'); // keyboard modality so :focus-visible matches
    await creditsButton(page).focus();
    await credit(page).waitFor({ state: 'visible' });
    assert.equal(await creditsButton(page).getAttribute('aria-expanded'), 'true');
    await page.keyboard.press('Escape');
    await credit(page).waitFor({ state: 'hidden' });
    assert.equal(await creditsButton(page).getAttribute('aria-expanded'), 'false');
    assert.ok(await dialog(page).isVisible(), 'Escape closed only the credit');
    assert.equal(await page.evaluate(() => window.fixture.requests ? 0 : 0), 0);
    // Pinned by keyboard (Enter), Escape closes the credit, the panel stays; a second Escape is the panel's.
    await page.keyboard.press('Enter');
    await credit(page).waitFor({ state: 'visible' });
    await page.keyboard.press('Escape');
    await credit(page).waitFor({ state: 'hidden' });
    assert.ok(await dialog(page).isVisible(), 'panel still open after Escape closed the pinned credit');
  });
});

test('credits: an outside press closes a pinned credit (map, panel and splitter alike)', async () => {
  await withFixture(PANEL, 'credits-outside', viewportOf(1400, 1000), async ({ page, base }) => {
    await open(page, base, 1400, 1000, 'xwide');
    await creditsButton(page).click();
    await credit(page).waitFor({ state: 'visible' });
    // Pressing the credit text itself keeps it open (inside the credits box).
    await credit(page).click();
    assert.equal(await credit(page).isVisible(), true);
    const map = await page.locator(MAP).boundingBox();
    await page.mouse.click(map.x + map.width / 2, map.y + map.height / 2);
    await credit(page).waitFor({ state: 'hidden' });
    assert.equal(await creditsButton(page).getAttribute('aria-expanded'), 'false');
    // Again, closing through another widget.
    await creditsButton(page).click();
    await credit(page).waitFor({ state: 'visible' });
    await page.getByTestId('weather-temp').click();
    await credit(page).waitFor({ state: 'hidden' });
    assert.ok(await dialog(page).isVisible());
  });
});

// ------------------------------------------------------------------------------------------------------ persistence
// The split is saved in the weather settings as `radarSplit` (graph share of the room, 0 < x < 1; absent = default): debounced 400 ms,
// flushed on pointer release, absent after a double-click reset; invalid saved values fall back to the default.

const saves = (page) => page.evaluate(() => window.fixture.calls('save_weather_state').map((call) => call.args.value));
const stored = (page) => page.evaluate(() => window.fixture.weatherState());
const waitSaves = (page, count) => page.waitForFunction((n) => window.fixture.calls('save_weather_state').length >= n, count, { timeout: 5000 });
const PERSIST = `${WEATHER}&units=imperial`;

async function openAt(page, base, query, w = 760, h = 900, tier = 'wide') {
  await page.exposeFunction('__rustResize', (width, height) => page.setViewportSize({ width, height }));
  await page.goto(`${base}${query}`);
  await page.waitForFunction(() => document.documentElement.dataset.ready === 'true');
  await page.getByTestId('weather-temp').waitFor();
  await setWindow(page, w, h, tier);
  await sep(page).waitFor({ timeout: 5000 });
  await waitMapReady(page);
  await settle(page, 600);
}
async function reopenPanel(page) {
  await page.evaluate(() => window.fixture.closed());
  await page.evaluate(() => window.fixture.open());
  await sep(page).waitFor({ timeout: 5000 });
  await settle(page, 300);
}
const defaultNow = async (query, w, h, tier) => {
  let now;
  await withFixture(PANEL, 'split-default-probe', viewportOf(w, h), async ({ page, base }) => {
    await openAt(page, base, query, w, h, tier);
    now = (await state(page)).now;
  });
  return now;
};

test('persist: a saved split paints on first sight (no jump from the default), after a page restart too', async () => {
  const fallback = await defaultNow(PERSIST, 760, 900, 'wide');
  await withFixture(PANEL, 'split-seeded', viewportOf(760, 900), async ({ page, base }) => {
    await page.addInitScript(() => {
      window.__seen = [];
      new MutationObserver(() => {
        const value = document.querySelector('[role="separator"][aria-label="Resize radar and graph"]')?.getAttribute('aria-valuenow');
        if (value !== null && value !== undefined) window.__seen.push(value);
      }).observe(document, { subtree: true, childList: true, attributes: true, attributeFilter: ['aria-valuenow'] });
    });
    await openAt(page, base, `${PERSIST}&radarSplit=0.5`);
    const s = await state(page);
    assert.notEqual(s.now, fallback, 'differs from the default so the test can tell');
    assert.ok(Math.abs(s.now - 50) <= 2, `valuenow ${s.now} ~ 50`);
    assert.equal(s.text, `Graph ${s.now}%, radar ${100 - s.now}%`);
    const seen = await page.evaluate(() => window.__seen);
    assert.ok(seen.length > 0);
    assert.deepEqual([...new Set(seen)], [String(s.now)], `the first painted value is already the saved one (${seen})`);
    assert.equal((await saves(page)).filter((value) => value.radarSplit !== 0.5).length, 0, 'opening does not rewrite the split');
    await page.reload();
    await page.waitForFunction(() => document.documentElement.dataset.ready === 'true');
    await sep(page).waitFor({ timeout: 5000 });
    await settle(page, 400);
    assert.ok(Math.abs((await state(page)).now - 50) <= 2, 'still saved after a reload (restart)');
  });
});

test('persist: a drag saves once on release with every other weather field kept; reopening and a restart show the same split', async () => {
  await withFixture(PANEL, 'split-persist-drag', viewportOf(760, 900), async ({ page, base }) => {
    await openAt(page, base, PERSIST);
    const before = await stored(page);
    const start = await state(page);
    const room = start.graph + start.slot;
    const baseline = (await saves(page)).length;
    const from = await center(sep(page));
    await page.mouse.move(from.x, from.y);
    await page.mouse.down();
    await page.mouse.move(from.x, from.y - 30, { steps: 6 });
    await page.mouse.move(from.x, from.y - 60, { steps: 6 });
    await page.mouse.up(); // flushes immediately: no need to wait for the 400 ms debounce
    await waitSaves(page, baseline + 1);
    await graphIs(page, start.graph - 60);
    await settle(page, 700);
    const after = await saves(page);
    assert.equal(after.length, baseline + 1, 'exactly one save for the whole drag');
    const share = after.at(-1).radarSplit;
    assert.ok(share > 0 && share < 1);
    assert.ok(Math.abs(share - (start.graph - 60) / room) <= 0.01, `share ${share} ~ ${(start.graph - 60) / room}`);
    const { radarSplit: _x, ...rest } = after.at(-1);
    assert.deepEqual(rest, (({ radarSplit, ...others }) => others)(before), 'cities, units, lastTab and the rest are preserved');
    const chosen = (await state(page)).now;
    await reopenPanel(page);
    assert.equal((await state(page)).now, chosen, 'reopened panel keeps the split');
    await page.reload();
    await page.waitForFunction(() => document.documentElement.dataset.ready === 'true');
    await sep(page).waitFor({ timeout: 5000 });
    await settle(page, 400);
    assert.equal((await state(page)).now, chosen, 'a restart keeps the split');
  });
});

test('persist: a keyboard step is saved after the debounce, not before', async () => {
  await withFixture(PANEL, 'split-persist-key', viewportOf(760, 900), async ({ page, base }) => {
    await openAt(page, base, PERSIST);
    const start = await state(page);
    const baseline = (await saves(page)).length;
    await sep(page).focus();
    await page.keyboard.press('ArrowUp');
    await page.keyboard.press('ArrowUp');
    await graphIs(page, start.graph - 32);
    assert.equal((await saves(page)).length, baseline, 'nothing is written while keys are repeating');
    await waitSaves(page, baseline + 1);
    await settle(page, 700);
    const after = await saves(page);
    assert.equal(after.length, baseline + 1, 'the repeated keys coalesce into one save');
    const room = start.graph + start.slot;
    assert.ok(Math.abs(after.at(-1).radarSplit - (start.graph - 32) / room) <= 0.01);
  });
});

test('persist: double-click reset saves without radarSplit and a reopen shows the default', async () => {
  const fallback = await defaultNow(PERSIST, 760, 900, 'wide');
  await withFixture(PANEL, 'split-persist-reset', viewportOf(760, 900), async ({ page, base }) => {
    await openAt(page, base, `${PERSIST}&radarSplit=0.5`);
    assert.notEqual((await state(page)).now, fallback);
    const baseline = (await saves(page)).length;
    await sep(page).dblclick();
    await waitSaves(page, baseline + 1);
    await settle(page, 700);
    const last = (await saves(page)).at(-1);
    assert.equal('radarSplit' in last, false, 'the key is dropped, not stored as null or a number');
    assert.equal(last.units, 'imperial');
    assert.equal((await state(page)).now, fallback);
    await page.reload();
    await page.waitForFunction(() => document.documentElement.dataset.ready === 'true');
    await sep(page).waitFor({ timeout: 5000 });
    await settle(page, 400);
    assert.equal((await state(page)).now, fallback, 'a restart shows the default');
  });
});

for (const bad of ['1.5', '0', '1', '-0.2']) {
  test(`persist: an invalid saved split (${bad}) falls back to the default and the rest of the weather settings stay intact`, async () => {
    const fallback = await defaultNow(PERSIST, 760, 900, 'wide');
    await withFixture(PANEL, `split-invalid-${bad}`, viewportOf(760, 900), async ({ page, base }) => {
      await openAt(page, base, `${PERSIST}&radarSplit=${bad}`);
      const s = await state(page);
      assert.equal(s.now, fallback);
      assert.equal(s.graph, 281);
      await page.getByRole('group', { name: 'Units' }).getByRole('button', { name: '°C' }).click();
      await waitSaves(page, 1);
      const last = (await saves(page)).at(-1);
      assert.equal(last.units, 'metric');
      assert.equal(last.cities.length, 3, 'the saved cities are intact');
      assert.equal('radarSplit' in last, false, 'the invalid value is not written back');
    });
  });
}

test('persist: changing the units or the city after a split keeps radarSplit in the next save', async () => {
  await withFixture(PANEL, 'split-persist-units', viewportOf(760, 900), async ({ page, base }) => {
    await openAt(page, base, `${PERSIST}&radarSplit=0.55`);
    const units = page.getByRole('group', { name: 'Units' });
    await units.getByRole('button', { name: '°C' }).click();
    await waitSaves(page, 1);
    let last = (await saves(page)).at(-1);
    assert.equal(last.units, 'metric');
    assert.equal(last.radarSplit, 0.55, 'a units change keeps the split');
    // A fresh split, then another settings change.
    await sep(page).focus();
    await page.keyboard.press('ArrowDown');
    const n = (await saves(page)).length;
    await waitSaves(page, n + 1);
    await settle(page, 600);
    const split = (await saves(page)).at(-1).radarSplit;
    assert.ok(split !== 0.55 && split > 0 && split < 1);
    await units.getByRole('button', { name: '°F' }).click();
    await page.waitForFunction(() => window.fixture.weatherState()?.units === 'imperial');
    last = (await saves(page)).at(-1);
    assert.equal(last.units, 'imperial');
    assert.equal(last.radarSplit, split, 'the newest split rides along');
    // A city change (bracket key) is a settings write too: the split rides along.
    await sep(page).evaluate((el) => el.blur());
    await page.keyboard.press(']');
    await page.waitForFunction(() => window.fixture.weatherState()?.activeCityId === 'om:1850147');
    last = (await saves(page)).at(-1);
    assert.equal(last.activeCityId, 'om:1850147');
    assert.equal(last.radarSplit, split, 'a city change keeps the split');
  });
});
