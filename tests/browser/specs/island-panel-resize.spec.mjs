import assert from 'node:assert/strict';
import { mkdirSync } from 'node:fs';
import test from 'node:test';
import { resultsPath } from '../support/browser.mjs';
import { useBrowser, withFixture } from '../support/harness.mjs';

// Resizable island panel + the responsive Weather layout in real Chromium: the PRODUCTION IslandPanelSurface behind the real
// @tauri-apps/api transport (fixture tests/browser/island-panel/main.ts). Rust is stood in for by the spec: the harness validates
// every `resize_island_panel { request }` like Rust (range, whole numbers) and calls window.__rustResize(w, h), which the spec binds
// to page.setViewportSize, so the panel really changes size and its ResizeObserver / container queries really react.
// Pinned (see also tests/components/island-panel-resize.test.ts and tests/islandPanelLayout.test.mjs):
//   * grip: bottom-right 24x24 button "Resize panel, <W> by <H>. Arrow keys resize, Shift for larger steps, Home resets.",
//     drag (screen deltas: width + 2*dx, height + dy), arrows 20 / Shift 100, Home or double-click 380x600, End 760x900,
//     test id island-size-tag (opacity 0 when idle, visible while hovered / focused / dragging).
//   * layout tiers by content box: < 518 compact, 518..677 medium, >= 678 wide (data-panel-tier on the dialog).
//   * everything fits with no scrolling at every size 380x600..760x900; no radar anywhere.
//   * interactive graph: hover / keyboard cursor (test id weather-graph-cursor, present and displayed only while a cursor
//     exists), readout (weather-graph-readout), arrows, metric tabs; hour strip, summary (weather-summary), AQI / feels tiles.
useBrowser();

const PANEL = 'island-panel';
const WEATHER = '?cities=seattle,tokyo,london&tab=weather';
const viewportOf = (width, height) => ({ contextOptions: { viewport: { width, height } } });
const flat = (value) => value.replace(/\s+/g, ' ').trim();
const settle = (page, ms = 120) => page.evaluate((delay) => new Promise((resolve) => setTimeout(resolve, delay)), ms);
const shot = async (page, name) => {
  mkdirSync(resultsPath('island-panel-resize'), { recursive: true });
  await page.screenshot({ path: resultsPath('island-panel-resize', `${name}.png`) });
};
const dialog = (page) => page.getByRole('dialog', { name: 'Media and weather' });
const grip = (page) => page.getByRole('button', { name: /^Resize panel, \d+ by \d+\./ });
const graph = (page) => page.locator('[aria-roledescription="interactive chart"]');
const metricTab = (page, name) => page.getByRole('tablist', { name: 'Graph metric' }).getByRole('tab', { name });
const readout = async (page) => flat(await page.getByTestId('weather-graph-readout').innerText());
const resizes = (page) => page.evaluate(() => window.fixture.resizes());
const viewport = (page) => page.evaluate(() => ({ width: window.innerWidth, height: window.innerHeight }));
const tierOf = (page) => dialog(page).getAttribute('data-panel-tier');

async function open(page, base, query = WEATHER) {
  // Stand-in for Rust applying the requested window size (before the first navigation so the binding exists).
  await page.exposeFunction('__rustResize', (width, height) => page.setViewportSize({ width, height }));
  await page.goto(`${base}${query}`);
  await page.waitForFunction("document.documentElement.dataset.ready === 'true'");
}
const openWeather = async (page, base, query = WEATHER) => {
  await open(page, base, query);
  await page.getByTestId('weather-temp').waitFor();
  await graph(page).waitFor({ timeout: 5000 });
};
/** Put the window at `width` x `height` the way Rust would (the page only sees its own size change). */
async function setWindow(page, width, height, tier) {
  await page.setViewportSize({ width, height });
  if (tier) await page.waitForFunction((expected) => document.getElementById('island-panel')?.dataset.panelTier === expected, tier);
  await settle(page, 80);
  await page.waitForFunction(() => document.getAnimations().every((animation) => animation.playState !== 'running'));
}
const metricSelected = (page, name) => page.waitForFunction((expected) => document.querySelector('[role="tablist"][aria-label="Graph metric"] [aria-selected="true"]')?.getAttribute('aria-label') === expected, name);

// ----------------------------------------------------------------------------------------------- expected layouts

// window size -> panelLayout(window - 2): see tests/islandPanelLayout.test.mjs for the formulas.
const LAYOUTS = [
  { w: 380, h: 600, tier: 'compact', days: 5, tiles: 4, strip: 0, graph: [346, 104] },
  { w: 440, h: 640, tier: 'compact', days: 5, tiles: 4, strip: 0, graph: [406, 120] },
  { w: 519, h: 600, tier: 'compact', days: 5, tiles: 4, strip: 0, graph: [485, 104] },
  { w: 520, h: 600, tier: 'medium', days: 5, tiles: 6, strip: 0, graph: [486, 104] },
  { w: 520, h: 700, tier: 'medium', days: 7, tiles: 6, strip: 0, graph: [486, 144] },
  { w: 600, h: 800, tier: 'medium', days: 7, tiles: 6, strip: 0, graph: [566, 184] },
  { w: 679, h: 700, tier: 'medium', days: 7, tiles: 6, strip: 0, graph: [645, 144] },
  { w: 680, h: 600, tier: 'wide', days: 5, tiles: 6, strip: 1, graph: [328, 240] },
  { w: 680, h: 700, tier: 'wide', days: 7, tiles: 6, strip: 1, graph: [328, 270] },
  { w: 760, h: 600, tier: 'wide', days: 5, tiles: 6, strip: 1, graph: [373, 240] },
  { w: 760, h: 900, tier: 'wide', days: 7, tiles: 6, strip: 2, graph: [373, 330] },
  { w: 380, h: 900, tier: 'compact', days: 7, tiles: 4, strip: 0, graph: [346, 224] }
];

/** One measurement pass: everything that must hold at every size. */
const probe = (page) => page.evaluate(() => {
  const root = document.documentElement;
  const panel = document.getElementById('island-panel');
  const vw = window.innerWidth;
  const vh = window.innerHeight;
  const rect = (element) => { const r = element.getBoundingClientRect(); return { left: r.left, top: r.top, right: r.right, bottom: r.bottom, width: r.width, height: r.height }; };
  const outside = [];
  const clipped = [];
  const ids = [...document.querySelectorAll('[data-testid^="weather-"]')]
    .filter((element) => !['weather-sky', 'weather-city-scrim', 'weather-graph-cursor'].includes(element.dataset.testid) && element.getBoundingClientRect().width > 0);
  for (const element of ids) {
    const r = rect(element);
    if (r.right > vw + 0.5 || r.bottom > vh + 0.5 || r.left < -0.5 || r.top < -0.5) outside.push([element.dataset.testid, Math.round(r.left), Math.round(r.top), Math.round(r.right), Math.round(r.bottom)]);
    if (element.scrollWidth > element.clientWidth + 1 && getComputedStyle(element).overflowX !== 'visible') clipped.push([element.dataset.testid, 'x']);
  }
  const days = [...document.querySelectorAll('[data-testid="weather-day"]')].map(rect);
  const tileIds = ['wind', 'uv', 'sun', 'humidity', 'aqi', 'feels'].map((id) => document.querySelector(`[data-testid="weather-tile-${id}"]`)).filter(Boolean);
  const tiles = tileIds.map(rect);
  const svg = document.querySelector('[aria-roledescription="interactive chart"] svg');
  const group = document.querySelector('[aria-roledescription="interactive chart"]');
  const strip = document.querySelector('ul[aria-label^="Next "][aria-label$=" hours"]');
  const gripEl = document.querySelector('button[aria-label^="Resize panel"]');
  const tabpanel = document.querySelector('[role="tabpanel"]');
  const summary = document.querySelector('[data-testid="weather-summary"]');
  const dayList = document.querySelector('ul[aria-label$="-day forecast"]');
  return {
    tier: panel.dataset.panelTier,
    panel: rect(panel),
    pageOverflowX: root.scrollWidth > root.clientWidth + 1,
    pageOverflowY: root.scrollHeight > root.clientHeight + 1,
    tabpanelOverflow: tabpanel ? tabpanel.scrollHeight > tabpanel.clientHeight + 1 || tabpanel.scrollWidth > tabpanel.clientWidth + 1 : null,
    outside, clipped, days, tiles,
    tileTops: new Set(tiles.map((r) => Math.round(r.top))).size,
    tileLefts: new Set(tiles.map((r) => Math.round(r.left))).size,
    svgViewBox: svg?.getAttribute('viewBox') ?? null,
    svg: svg ? rect(svg) : null,
    group: group ? rect(group) : null,
    stripLabel: strip?.getAttribute('aria-label') ?? null,
    stripItems: strip ? [...strip.children].map(rect) : [],
    stripRect: strip ? rect(strip) : null,
    grip: gripEl ? rect(gripEl) : null,
    footer: ['weather-updated'].map((id) => document.querySelector(`[data-testid="${id}"]`)).filter(Boolean).map(rect),
    unitButtons: [...document.querySelectorAll('[role="group"][aria-label="Units"] button')].map(rect),
    hero: { temp: rect(document.querySelector('[data-testid="weather-temp"]')), city: rect(document.querySelector('[data-testid="weather-city"]')) },
    tablist: rect(document.querySelector('[role="tablist"][aria-label="Graph metric"]')),
    summary: summary ? rect(summary) : null,
    dayList: dayList ? rect(dayList) : null,
    text: panel.innerText
  };
});
const overlaps = (a, b) => a.left < b.right - 0.5 && a.right > b.left + 0.5 && a.top < b.bottom - 0.5 && a.bottom > b.top + 0.5;

// ----------------------------------------------------------------------------------------------- harness self-check

test('harness: the fake resize_island_panel validates like Rust and moves the window like set_size (guards the other specs)', async () => {
  await withFixture(PANEL, 'harness-resize', viewportOf(380, 600), async ({ page, base }) => {
    await open(page, base, '');
    const invoke = (request) => page.evaluate((payload) => window.__TAURI_INTERNALS__.invoke('resize_island_panel', { request: payload }).then(() => 'ok', (error) => error?.code ?? String(error)), request);
    assert.equal(await invoke({ width: 500, height: 700, commit: false }), 'ok');
    await page.waitForFunction(() => window.innerWidth === 500 && window.innerHeight === 700);
    for (const bad of [{ width: 379, height: 600, commit: false }, { width: 761, height: 600, commit: false }, { width: 380, height: 599, commit: false }, { width: 380, height: 901, commit: false }, { width: 400.5, height: 700, commit: false }, { width: 400, height: 700 }, { width: '400', height: 700, commit: true }]) {
      assert.equal(await invoke(bad), 'invalid', JSON.stringify(bad));
    }
    assert.deepEqual(await resizes(page), [{ width: 500, height: 700, commit: false }]);
    assert.equal((await page.evaluate(() => window.fixture.resizeRejected())).length, 7);
    assert.deepEqual(await viewport(page), { width: 500, height: 700 });
  });
});

// ----------------------------------------------------------------------------------------------- multi-size layout

for (const layout of LAYOUTS) {
  test(`layout ${layout.w}x${layout.h}: ${layout.tier}, ${layout.days} days, ${layout.tiles} tiles, hour strip ${layout.strip}, graph ${layout.graph.join('x')}, nothing overflows`, async () => {
    await withFixture(PANEL, `layout-${layout.w}x${layout.h}`, viewportOf(layout.w, layout.h), async ({ page, base }) => {
      await openWeather(page, base);
      await setWindow(page, layout.w, layout.h, layout.tier);
      const m = await probe(page);
      assert.equal(m.tier, layout.tier);
      assert.deepEqual([Math.round(m.panel.width), Math.round(m.panel.height)], [layout.w, layout.h], 'the panel box is the window');
      assert.equal(m.pageOverflowX, false, 'no horizontal scroll');
      assert.equal(m.pageOverflowY, false, 'no vertical scroll');
      assert.equal(m.tabpanelOverflow, false, 'the tab panel itself does not scroll');
      assert.deepEqual(m.outside, [], 'every weather element lies inside the window');
      assert.deepEqual(m.clipped, [], 'no clipped text');
      assert.equal(m.days.length, layout.days, 'day rows');
      assert.equal(m.tiles.length, layout.tiles, 'tiles');
      assert.equal(m.svgViewBox, `0 0 ${layout.graph[0]} ${layout.graph[1]}`, 'graph box');
      assert.ok(Math.abs(m.svg.width - layout.graph[0]) <= 1.5, `the graph is drawn at its measured width (${m.svg.width})`);
      assert.ok(m.svg.left >= m.group.left - 1 && m.svg.right <= m.group.right + 1, 'the svg stays inside the interactive area');
      assert.equal(m.stripLabel, layout.strip === 0 ? null : `Next ${8 * layout.strip} hours`, 'hour strip');
      assert.equal(m.stripItems.length, 8 * layout.strip);
      assert.doesNotMatch(m.text, /radar|NaN|undefined|Infinity/i);
      assert.ok(Math.abs(m.grip.right - layout.w) <= 1.5 && Math.abs(m.grip.bottom - layout.h) <= 1.5, 'the grip sits in the bottom-right corner');
      for (const control of [...m.unitButtons, ...m.footer]) assert.equal(overlaps(m.grip, control), false, 'the grip never covers the footer controls');
      for (const row of m.days) assert.ok(row.height > 8, 'day rows are not squashed to nothing');
      if (layout.tier === 'wide') {
        assert.ok(m.hero.temp.right <= m.tablist.left + 1, 'wide: hero column left of the metric column');
        assert.ok(m.dayList.right <= m.group.left + 1, 'wide: day rows in the left column, graph in the right');
        assert.equal(m.tileLefts, 3, 'wide: tiles in 3 columns');
        assert.equal(m.tileTops, 2, 'wide: tiles in 2 rows');
        assert.ok(m.summary && m.summary.top >= m.group.bottom - 1, 'wide: "Next 24 h" summary under the graph');
        assert.ok(m.stripRect.top >= m.summary.bottom - 1 && m.stripRect.left >= m.dayList.right - 1, 'wide: hour strip under the summary in the right column');
        assert.equal(new Set(m.stripItems.map((r) => Math.round(r.top))).size, layout.strip, 'strip rows');
        for (const item of m.stripItems) assert.ok(item.right <= m.stripRect.right + 1 && item.left >= m.stripRect.left - 1, 'strip items stay in the strip');
      } else {
        assert.ok(m.group.top >= m.hero.temp.bottom - 1, `${layout.tier}: one column, graph below the hero`);
        assert.ok(m.dayList.top >= m.group.bottom - 1, `${layout.tier}: day rows below the graph`);
        assert.equal(m.tileTops, 1, `${layout.tier}: tiles in one row`);
        assert.equal(m.tileLefts, layout.tiles);
        const sorted = [...m.tiles].sort((a, b) => a.left - b.left);
        for (let i = 1; i < sorted.length; i += 1) assert.ok(sorted[i].left >= sorted[i - 1].right - 1, 'tiles do not overlap');
        assert.equal(m.summary, null, 'the "Next 24 h" summary line is wide-only');
      }
      await shot(page, `weather-${layout.w}x${layout.h}`);
    });
  });
}

test('layout: sweeping the window through every tier in one session keeps the panel fitted (live re-measure)', async () => {
  await withFixture(PANEL, 'sweep', viewportOf(380, 600), async ({ page, base }) => {
    await openWeather(page, base);
    for (const [w, h, tier] of [[760, 900, 'wide'], [560, 700, 'medium'], [380, 600, 'compact'], [680, 640, 'wide'], [520, 900, 'medium'], [380, 900, 'compact'], [760, 600, 'wide']]) {
      await setWindow(page, w, h, tier);
      const m = await probe(page);
      assert.deepEqual([m.pageOverflowX, m.pageOverflowY, m.tabpanelOverflow], [false, false, false], `${w}x${h}`);
      assert.deepEqual(m.outside, [], `${w}x${h}`);
      assert.doesNotMatch(m.text, /NaN|undefined|Infinity/);
    }
  });
});

test('layout: the wide tier reads like the V3 mockup (hero, 7 days with chances, 3x2 tiles | metrics, graph, summary, strip)', async () => {
  await withFixture(PANEL, 'wide-content', viewportOf(760, 900), async ({ page, base }) => {
    await openWeather(page, base);
    await setWindow(page, 760, 900, 'wide');
    assert.match(flat(await page.getByTestId('weather-summary').innerText()), /^Next 24 h: from 20° now, high 21°, low 10°\.$/);
    const rows = (await page.getByTestId('weather-day').allInnerTexts()).map(flat);
    assert.equal(rows.length, 7);
    assert.match(rows[0], /90%/);
    assert.doesNotMatch(rows[6], /%|null|NaN/);
    assert.equal(await page.getByRole('list', { name: '7-day forecast' }).count(), 1);
    assert.match(flat(await page.getByTestId('weather-tile-aqi').innerText()), /Air quality.*41.*Good/);
    assert.match(flat(await page.getByTestId('weather-tile-feels').innerText()), /Feels like.*18°.*Wind chill/);
    const strip = page.getByRole('list', { name: 'Next 16 hours' });
    assert.match(flat(await strip.getByRole('listitem').first().innerText()), /\d{1,2}(AM|PM)\s*21°\s*70%/);
    assert.equal(await page.getByRole('tablist', { name: 'Graph metric' }).getByRole('tab').count(), 7);
    await shot(page, 'wide-760x900');
  });
});

test('layout: with air quality missing the AQI tile shows a dash and the metric is absent (medium)', async () => {
  await withFixture(PANEL, 'no-aqi', viewportOf(560, 700), async ({ page, base }) => {
    await openWeather(page, base, `${WEATHER}&aqi=null`);
    await setWindow(page, 560, 700, 'medium');
    const tile = flat(await page.getByTestId('weather-tile-aqi').innerText());
    assert.match(tile, /[–-]/);
    assert.doesNotMatch(tile, /NaN|null|undefined/);
    assert.equal(await page.getByRole('tablist', { name: 'Graph metric' }).getByRole('tab').count(), 6);
    assert.equal(await metricTab(page, 'Air quality').count(), 0);
  });
});

// ----------------------------------------------------------------------------------------------- grip: pointer

test('grip: a 24x24 button in the bottom-right corner of the window, on both tabs, with the size tag only while engaged', async () => {
  await withFixture(PANEL, 'grip-shape', viewportOf(380, 600), async ({ page, base }) => {
    await openWeather(page, base);
    for (const tab of ['Weather', 'Media']) {
      if (tab === 'Media') { await page.keyboard.press('1'); await page.getByTestId('island-ring-cpu').waitFor(); }
      const box = await grip(page).boundingBox();
      assert.ok(Math.abs(box.width - 24) <= 1 && Math.abs(box.height - 24) <= 1, `${tab}: 24x24 (${box.width}x${box.height})`);
      assert.ok(Math.abs(box.x + box.width - 380) <= 1.5 && Math.abs(box.y + box.height - 600) <= 1.5, `${tab}: bottom-right corner`);
      assert.equal(await grip(page).getAttribute('aria-label'), 'Resize panel, 380 by 600. Arrow keys resize, Shift for larger steps, Home resets.');
      assert.equal(await page.evaluate(() => getComputedStyle(document.querySelector('button[aria-label^="Resize panel"]')).cursor), 'nwse-resize');
    }
    const tagOpacity = () => page.evaluate(() => {
      const tag = document.querySelector('[data-testid="island-size-tag"]');
      if (!tag) return 0;
      const style = getComputedStyle(tag);
      return style.visibility === 'hidden' || style.display === 'none' ? 0 : Number(style.opacity);
    });
    assert.equal(await tagOpacity(), 0, 'hidden while idle');
    await grip(page).focus();
    await page.waitForFunction(() => {
      const tag = document.querySelector('[data-testid="island-size-tag"]');
      return !!tag && Number(getComputedStyle(tag).opacity) > 0.5;
    });
    assert.match(flat(await page.getByTestId('island-size-tag').innerText()), /^380\s*[×x]\s*600$/);
  });
});

test('grip: a real mouse drag resizes live, the width grows by twice the pointer travel, one commit on release', async () => {
  await withFixture(PANEL, 'drag', viewportOf(380, 600), async ({ page, base }) => {
    await openWeather(page, base);
    const box = await grip(page).boundingBox();
    const x = box.x + box.width / 2;
    const y = box.y + box.height / 2;
    await page.mouse.move(x, y);
    await page.mouse.down();
    await page.mouse.move(x + 30, y + 20, { steps: 6 });
    await page.waitForFunction(() => window.innerWidth === 440 && window.innerHeight === 620);
    await page.mouse.move(x + 100, y + 100, { steps: 10 });
    await page.waitForFunction(() => window.innerWidth === 580 && window.innerHeight === 700);
    assert.equal(await tierOf(page), 'medium', 'the layout follows live, mid-drag');
    assert.deepEqual((await resizes(page)).filter((request) => request.commit), [], 'nothing is committed while dragging');
    await page.mouse.up();
    await page.waitForFunction(() => window.fixture.resizes().some((request) => request.commit));
    const all = await resizes(page);
    assert.deepEqual(all.filter((request) => request.commit), [{ width: 580, height: 700, commit: true }]);
    assert.ok(all.length >= 3, 'several live steps were sent');
    assert.equal(all.at(-1).commit, true, 'the commit is the last request');
    for (const request of all) assert.ok(request.width >= 380 && request.width <= 760 && request.height >= 600 && request.height <= 900);
    assert.deepEqual(await page.evaluate(() => window.fixture.resizeRejected()), []);
    assert.match(await grip(page).getAttribute('aria-label'), /^Resize panel, 580 by 700\./);
    const m = await probe(page);
    assert.deepEqual([m.pageOverflowX, m.pageOverflowY, m.tabpanelOverflow], [false, false, false]);
    assert.deepEqual(m.outside, []);
    await shot(page, 'drag-580x700');
  });
});

test('grip: dragging far past the screen edges clamps to 760x900 and 380x600 and never asks Rust for an invalid size', async () => {
  await withFixture(PANEL, 'drag-clamp', viewportOf(380, 600), async ({ page, base }) => {
    await openWeather(page, base);
    const box = await grip(page).boundingBox();
    await page.mouse.move(box.x + 12, box.y + 12);
    await page.mouse.down();
    await page.mouse.move(box.x + 12 + 3000, box.y + 12 + 3000, { steps: 8 });
    await page.waitForFunction(() => window.innerWidth === 760 && window.innerHeight === 900);
    assert.equal(await tierOf(page), 'wide');
    await page.mouse.move(-3000, -3000, { steps: 8 });
    await page.waitForFunction(() => window.innerWidth === 380 && window.innerHeight === 600);
    await page.mouse.up();
    await page.waitForFunction(() => window.fixture.resizes().some((request) => request.commit));
    assert.deepEqual(await page.evaluate(() => window.fixture.resizeRejected()), [], 'no out-of-range request');
    assert.deepEqual((await resizes(page)).filter((request) => request.commit), [{ width: 380, height: 600, commit: true }]);
    assert.equal(await tierOf(page), 'compact');
  });
});

test('grip: a click without movement, and a drag that ends where it started, send nothing', async () => {
  await withFixture(PANEL, 'drag-none', viewportOf(380, 600), async ({ page, base }) => {
    await openWeather(page, base);
    const box = await grip(page).boundingBox();
    await page.mouse.click(box.x + 12, box.y + 12);
    await page.mouse.move(box.x + 12, box.y + 12);
    await page.mouse.down();
    await page.mouse.move(box.x - 40, box.y - 40, { steps: 4 });
    await page.mouse.move(box.x + 12, box.y + 12, { steps: 4 });
    await page.mouse.up();
    await settle(page, 600);
    assert.deepEqual((await resizes(page)).filter((request) => request.commit), [], 'no commit when the size is unchanged');
    assert.deepEqual(await viewport(page), { width: 380, height: 600 });
  });
});

test('grip: dragging does not select text, scroll the page or open anything, and the tab does not change', async () => {
  await withFixture(PANEL, 'drag-side-effects', viewportOf(380, 600), async ({ page, base }) => {
    await openWeather(page, base);
    const box = await grip(page).boundingBox();
    await page.mouse.move(box.x + 12, box.y + 12);
    await page.mouse.down();
    await page.mouse.move(box.x + 80, box.y + 80, { steps: 6 });
    await page.mouse.up();
    await page.waitForFunction(() => window.fixture.resizes().some((request) => request.commit));
    assert.equal(await page.evaluate(() => String(window.getSelection())), '', 'no text selected');
    assert.deepEqual(await page.evaluate(() => [window.scrollX, window.scrollY]), [0, 0]);
    assert.equal(await page.getByRole('tab', { name: /^Weather/ }).getAttribute('aria-selected'), 'true');
    assert.equal(await page.getByRole('dialog', { name: 'Saved cities' }).count(), 0);
  });
});

// ----------------------------------------------------------------------------------------------- grip: keyboard

test('grip keyboard: arrows step 20 (Shift 100), a burst commits once, End = 760x900, Home = 380x600, the carousel does not react', async () => {
  await withFixture(PANEL, 'grip-keys', viewportOf(380, 600), async ({ page, base }) => {
    await openWeather(page, base);
    await grip(page).focus();
    for (let i = 0; i < 3; i += 1) await page.keyboard.press('ArrowRight');
    await page.waitForFunction(() => window.innerWidth === 440);
    assert.match(await grip(page).getAttribute('aria-label'), /^Resize panel, 440 by 600\./);
    await page.keyboard.press('ArrowDown');
    await page.keyboard.press('Shift+ArrowDown');
    await page.waitForFunction(() => window.innerHeight === 720);
    await page.keyboard.press('ArrowLeft');
    await page.waitForFunction(() => window.innerWidth === 420);
    await page.waitForFunction(() => window.fixture.resizes().some((request) => request.commit));
    await settle(page, 700);
    assert.deepEqual((await resizes(page)).filter((request) => request.commit), [{ width: 420, height: 720, commit: true }], 'one trailing commit with the final size');
    assert.equal(await page.getByRole('tab', { name: /^Weather/ }).getAttribute('aria-selected'), 'true', 'ArrowLeft/Right on the grip never switch the carousel tab');

    await page.keyboard.press('End');
    await page.waitForFunction(() => window.innerWidth === 760 && window.innerHeight === 900);
    assert.equal(await tierOf(page), 'wide');
    assert.equal(await page.evaluate(() => document.activeElement?.getAttribute('aria-label')?.startsWith('Resize panel')), true, 'focus stays on the grip while it resizes');
    await page.keyboard.press('Home');
    await page.waitForFunction(() => window.innerWidth === 380 && window.innerHeight === 600);
    await page.waitForFunction(() => window.fixture.resizes().at(-1)?.commit === true);
    await settle(page, 700);
    assert.deepEqual((await resizes(page)).at(-1), { width: 380, height: 600, commit: true });
    assert.equal((await resizes(page)).filter((request) => request.commit && request.width === 760).length, 0, 'the End step was superseded by Home');
    assert.deepEqual(await page.evaluate(() => window.fixture.resizeRejected()), []);
    assert.equal(await tierOf(page), 'compact');
  });
});

test('grip keyboard: a double-click resets to 380x600 and commits', async () => {
  await withFixture(PANEL, 'grip-dblclick', viewportOf(380, 600), async ({ page, base }) => {
    await openWeather(page, base);
    await grip(page).focus();
    await page.keyboard.press('Shift+ArrowRight');
    await page.keyboard.press('Shift+ArrowDown');
    await page.waitForFunction(() => window.innerWidth === 480 && window.innerHeight === 700);
    await grip(page).dblclick();
    await page.waitForFunction(() => window.innerWidth === 380 && window.innerHeight === 600);
    await page.waitForFunction(() => window.fixture.resizes().at(-1)?.commit === true);
    assert.deepEqual((await resizes(page)).at(-1), { width: 380, height: 600, commit: true });
  });
});

test('large panel: the city slide-over stays inside it, the manager is capped at 480px, Escape closes only the manager', async () => {
  await withFixture(PANEL, 'large-interactions', viewportOf(760, 900), async ({ page, base }) => {
    await openWeather(page, base);
    await setWindow(page, 760, 900, 'wide');
    await page.getByRole('button', { name: /Change city/ }).click();
    const picker = page.getByRole('dialog', { name: 'Saved cities' });
    await picker.waitFor();
    await page.waitForFunction(() => { const d = document.querySelector('[role="dialog"][aria-label="Saved cities"]'); return d && d.getAnimations({ subtree: true }).every((a) => a.playState !== 'running'); });
    const box = await picker.boundingBox();
    assert.ok(box.x >= -0.5 && box.x + box.width <= 760.5 && box.y + box.height <= 900.5, 'the slide-over stays inside the large panel');
    await picker.getByRole('button', { name: /^Manage cities/ }).click();
    const manager = page.getByRole('dialog', { name: 'Manage cities' });
    await manager.waitFor();
    const m = await manager.boundingBox();
    assert.ok(m.width <= 480.5, `the manager is capped at 480px (${m.width})`);
    assert.ok(m.x >= -0.5 && m.x + m.width <= 760.5 && m.y >= -0.5 && m.y + m.height <= 900.5, 'inside the panel');
    await page.keyboard.press('Escape');
    await manager.waitFor({ state: 'detached' });
    assert.equal(await dialog(page).count(), 1, 'Escape closed only the manager');
    await shot(page, 'manager-760x900');
  });
});

// ----------------------------------------------------------------------------------------------- graph

const cursorState = (page) => page.evaluate(() => {
  const cursor = document.querySelector('[data-testid="weather-graph-cursor"]');
  if (!cursor) return { shown: false, x: null };
  const style = getComputedStyle(cursor);
  const r = cursor.getBoundingClientRect();
  const shown = style.display !== 'none' && style.visibility !== 'hidden' && !cursor.hasAttribute('hidden') && r.width + r.height > 0;
  return { shown, x: r.left + r.width / 2 };
});
/** Page x of hour `index` on the drawn graph (viewBox -> pixels, inset 12, 24 hours). */
const hourX = (page, index) => page.evaluate((i) => {
  const svg = document.querySelector('[aria-roledescription="interactive chart"] svg');
  const r = svg.getBoundingClientRect();
  const [, , vw] = svg.getAttribute('viewBox').split(' ').map(Number);
  const step = (vw - 24) / 23;
  return { x: r.left + ((12 + i * step) / vw) * r.width, y: r.top + r.height * 0.5, step: (step / vw) * r.width };
}, index);

for (const [w, h] of [[380, 600], [760, 900]]) {
  test(`graph ${w}x${h}: hover shows a crosshair and the readout of the nearest hour, leaving restores Now`, async () => {
    await withFixture(PANEL, `graph-hover-${w}`, viewportOf(w, h), async ({ page, base }) => {
      await openWeather(page, base);
      await setWindow(page, w, h, w === 380 ? 'compact' : 'wide');
      assert.equal(await readout(page), 'Now 20° · Feels 18° · Rain');
      assert.equal((await cursorState(page)).shown, false, 'no cursor before any pointer or key');
      const at12 = await hourX(page, 12);
      await page.mouse.move(at12.x, at12.y, { steps: 4 });
      await page.waitForFunction(() => !document.querySelector('[data-testid="weather-graph-readout"]').textContent.trim().startsWith('Now'));
      assert.match(await readout(page), /^\S+ 13° · Feels 11° · Cloudy$/);
      const cursor = await cursorState(page);
      assert.equal(cursor.shown, true);
      assert.ok(Math.abs(cursor.x - at12.x) <= at12.step, `the crosshair snaps to hour 12 (${cursor.x} vs ${at12.x})`);
      const near = await hourX(page, 7);
      await page.mouse.move(near.x + near.step * 0.3, near.y);
      await page.waitForFunction(() => /\b16°/.test(document.querySelector('[data-testid="weather-graph-readout"]').textContent));
      const last = await hourX(page, 23);
      await page.mouse.move(last.x + 60, last.y);
      assert.match(await readout(page), /^\S+ 10° · Feels 8° · Cloudy$/, 'clamped to the last hour');
      const first = await hourX(page, 0);
      await page.mouse.move(Math.max(2, first.x - 8), first.y);
      await page.waitForFunction(() => document.querySelector('[data-testid="weather-graph-readout"]').textContent.trim().startsWith('Now'));
      await page.mouse.move(5, 5);
      await page.waitForFunction(() => {
        const cursorEl = document.querySelector('[data-testid="weather-graph-cursor"]');
        return !cursorEl || getComputedStyle(cursorEl).display === 'none';
      });
      assert.equal(await readout(page), 'Now 20° · Feels 18° · Rain');
      await shot(page, `graph-hover-${w}x${h}`);
    });
  });
}

test('graph keyboard: arrows move the cursor, Shift 3 h, Home/End, Escape clears; [ ] still cycle cities', async () => {
  await withFixture(PANEL, 'graph-keys', viewportOf(560, 700), async ({ page, base }) => {
    await openWeather(page, base);
    await setWindow(page, 560, 700, 'medium');
    await graph(page).focus();
    assert.equal(await readout(page), 'Now 20° · Feels 18° · Rain');
    await page.keyboard.press('ArrowRight');
    assert.match(await readout(page), /^\S+ 21° · Feels 19° · Rain$/);
    assert.equal((await cursorState(page)).shown, true);
    await page.keyboard.press('Shift+ArrowRight');
    assert.match(await readout(page), /^\S+ 19° · Feels 17° · Cloudy$/, 'hour 4');
    await page.keyboard.press('End');
    assert.match(await readout(page), /^\S+ 10° · Feels 8° · Cloudy$/);
    await page.keyboard.press('Home');
    assert.equal(await readout(page), 'Now 20° · Feels 18° · Rain');
    await page.keyboard.press('ArrowRight');
    await page.keyboard.press('Escape');
    assert.equal(await readout(page), 'Now 20° · Feels 18° · Rain');
    assert.equal(await dialog(page).count(), 1);
    assert.equal(await page.evaluate(() => window.fixture.calls('hide_island_panel').length), 0, 'Escape cleared the cursor and did not hide the panel');
    await page.keyboard.press(']');
    await page.waitForFunction(() => /Tokyo/.test(document.querySelector('[data-testid="weather-city"]').textContent));
    assert.equal(await tierOf(page), 'medium');
  });
});

test('graph metrics: every metric draws, reads and fits at the smallest and the largest size; the carousel steps and does not wrap', async () => {
  for (const [w, h, tier] of [[380, 600, 'compact'], [760, 900, 'wide']]) {
    await withFixture(PANEL, `metrics-${w}`, viewportOf(w, h), async ({ page, base }) => {
      await openWeather(page, base);
      await setWindow(page, w, h, tier);
      const names = ['Temperature', 'Precipitation', 'Wind', 'UV index', 'Humidity', 'Air quality', 'Cloud cover'];
      const seen = new Set();
      for (const name of names) {
        await metricTab(page, name).click();
        await metricSelected(page, name);
        assert.match(await page.getByRole('heading', { level: 3 }).innerText(), new RegExp(name));
        assert.match(await graph(page).getAttribute('aria-label'), new RegExp(`^${name}, next 24 hours: `));
        seen.add(await graph(page).locator('svg').innerHTML());
        const text = await readout(page);
        assert.doesNotMatch(text, /NaN|undefined|Infinity|null/, `${name}: ${text}`);
        assert.ok(text.length > 4);
        const m = await probe(page);
        assert.deepEqual([m.pageOverflowX, m.pageOverflowY, m.tabpanelOverflow], [false, false, false], `${name} @ ${w}x${h}`);
        assert.deepEqual(m.outside, [], `${name} @ ${w}x${h}`);
      }
      assert.equal(seen.size, 7, 'each metric draws a different graph');
      await shot(page, `metrics-${w}x${h}`);
      assert.equal(await page.getByRole('button', { name: /^Next metric/ }).count(), 0, 'no wrap past the last metric');
      await page.getByRole('button', { name: 'Previous metric: Air quality' }).click();
      await metricSelected(page, 'Air quality');
    });
  }
});

test('graph metrics: the tablist is keyboard operable (roving tabindex, arrows select, Home/End) and keys do not switch the panel tab', async () => {
  await withFixture(PANEL, 'metric-keys', viewportOf(520, 700), async ({ page, base }) => {
    await openWeather(page, base);
    await setWindow(page, 520, 700, 'medium');
    await metricTab(page, 'Temperature').focus();
    await page.keyboard.press('ArrowRight');
    await page.waitForFunction(() => document.activeElement?.getAttribute('aria-label') === 'Precipitation' && document.activeElement.getAttribute('aria-selected') === 'true');
    await page.keyboard.press('End');
    await page.waitForFunction(() => document.activeElement?.getAttribute('aria-label') === 'Cloud cover');
    await page.keyboard.press('ArrowRight');
    assert.equal(await page.evaluate(() => document.activeElement?.getAttribute('aria-label')), 'Cloud cover');
    await page.keyboard.press('Home');
    await page.waitForFunction(() => document.activeElement?.getAttribute('aria-label') === 'Temperature');
    assert.equal(await page.getByRole('tab', { name: /^Weather/ }).getAttribute('aria-selected'), 'true');
    const tabindexes = await page.getByRole('tablist', { name: 'Graph metric' }).getByRole('tab').evaluateAll((tabs) => tabs.map((tab) => tab.tabIndex));
    assert.deepEqual(tabindexes, [0, -1, -1, -1, -1, -1, -1]);
  });
});

test('graph metrics: units switch the graph text without a refetch; the metric resets to Temperature on reopen', async () => {
  await withFixture(PANEL, 'metric-units', viewportOf(760, 900), async ({ page, base }) => {
    await openWeather(page, base);
    await setWindow(page, 760, 900, 'wide');
    const fetches = await page.evaluate(() => window.fixture.calls('weather_forecast').length);
    await page.getByRole('group', { name: 'Units' }).getByRole('button', { name: '°F' }).click();
    await page.waitForFunction(() => /from 68° now, high 70°, low 50°/.test(document.querySelector('[data-testid="weather-summary"]').textContent));
    await metricTab(page, 'Wind').click();
    await page.waitForFunction(() => /mph/.test(document.querySelector('[data-testid="weather-summary"]').textContent));
    assert.equal(await page.evaluate(() => window.fixture.calls('weather_forecast').length), fetches, 'no refetch');
    await page.evaluate(() => window.fixture.closed());
    await page.evaluate(() => window.fixture.open());
    await metricSelected(page, 'Temperature');
  });
});

test('graph: stays interactive and correctly sized while the window is resized under it', async () => {
  await withFixture(PANEL, 'graph-live-resize', viewportOf(380, 600), async ({ page, base }) => {
    await openWeather(page, base);
    await graph(page).focus();
    await page.keyboard.press('Shift+ArrowRight');
    const before = await readout(page);
    assert.match(before, /^\S+ 20° /, 'Shift from no cursor reads hour 3');
    await setWindow(page, 760, 900, 'wide');
    assert.equal((await probe(page)).svgViewBox, '0 0 373 330');
    assert.equal(await readout(page), before, 'the chosen hour survives the re-layout');
    await setWindow(page, 380, 600, 'compact');
    assert.equal((await probe(page)).svgViewBox, '0 0 346 104');
    const at = await hourX(page, 23);
    await page.mouse.move(at.x, at.y);
    assert.match(await readout(page), /^\S+ 10° · Feels 8°/);
  });
});

// ----------------------------------------------------------------------------------------------- media tab at large sizes

test('media at 760x900: one centred column, a larger art tile (<= 176px), the waveform inside the column, the rings pinned to the bottom', async () => {
  await withFixture(PANEL, 'media-large', viewportOf(380, 600), async ({ page, base }) => {
    await open(page, base, '?art=1');
    await page.getByTestId('island-ring-cpu').waitFor();
    const measure = () => page.evaluate(() => {
      const rect = (id) => { const r = document.querySelector(`[data-testid="${id}"]`).getBoundingClientRect(); return { left: r.left, right: r.right, top: r.top, bottom: r.bottom, width: r.width, height: r.height, center: (r.left + r.right) / 2 }; };
      const root = document.documentElement;
      return { art: rect('island-art'), wave: rect('island-waveform'), cpu: rect('island-ring-cpu'), ram: rect('island-ring-ram'), overflow: root.scrollWidth > root.clientWidth + 1 || root.scrollHeight > root.clientHeight + 1 };
    });
    await page.waitForFunction(() => document.getAnimations().every((animation) => animation.playState !== 'running'));
    const small = await measure();
    assert.equal(small.overflow, false);
    await setWindow(page, 760, 900, 'wide');
    const large = await measure();
    assert.equal(large.overflow, false, 'no scrolling at 760x900');
    assert.ok(large.art.width > small.art.width + 20, `the art grows (${small.art.width} -> ${large.art.width})`);
    assert.ok(large.art.width <= 176.5, `the art is capped at 176px (${large.art.width})`);
    assert.ok(small.art.width >= 111.5, `the art never drops below 112px (${small.art.width})`);
    for (const [name, item] of [['art', large.art], ['waveform', large.wave], ['cpu ring', large.cpu], ['ram ring', large.ram]]) {
      assert.ok(item.left >= 0 && item.right <= 760.5, `${name} inside the window`);
    }
    assert.ok(Math.abs(large.art.center - 380) <= 2, `art centred (${large.art.center})`);
    assert.ok(Math.abs(large.wave.center - 380) <= 2, `waveform centred (${large.wave.center})`);
    assert.ok(large.wave.width <= 26 * 16 + 1, `the column is capped at 26rem (waveform ${large.wave.width})`);
    assert.ok(large.wave.width >= small.wave.width - 1, 'the waveform fills the column');
    assert.ok(large.cpu.bottom <= 900.5 && large.ram.bottom <= 900.5 && large.cpu.bottom >= 900 - 90 && large.ram.bottom >= 900 - 90, `rings pinned low (cpu ${large.cpu.bottom}, ram ${large.ram.bottom})`);
    assert.ok(large.wave.bottom < large.cpu.top, 'the waveform is above the rings');
    await shot(page, 'media-760x900');
  });
});

test('media: every size from 380x600 to 760x900 fits without scrolling and keeps the transport usable', async () => {
  await withFixture(PANEL, 'media-sweep', viewportOf(380, 600), async ({ page, base }) => {
    await open(page, base, '');
    await page.getByTestId('island-ring-cpu').waitFor();
    for (const [w, h] of [[380, 600], [520, 640], [680, 800], [760, 600], [380, 900], [760, 900]]) {
      await setWindow(page, w, h);
      const m = await page.evaluate(() => {
        const root = document.documentElement;
        const buttons = ['Previous track', 'Pause', 'Next track'].map((label) => {
          const r = document.querySelector(`button[aria-label="${label}"]`)?.getBoundingClientRect();
          return r ? { right: r.right, bottom: r.bottom, left: r.left, top: r.top } : null;
        });
        return { overflow: root.scrollWidth > root.clientWidth + 1 || root.scrollHeight > root.clientHeight + 1, buttons, vw: window.innerWidth, vh: window.innerHeight };
      });
      assert.equal(m.overflow, false, `${w}x${h}`);
      for (const b of m.buttons) assert.ok(b && b.left >= 0 && b.right <= m.vw + 0.5 && b.top >= 0 && b.bottom <= m.vh + 0.5, `transport inside at ${w}x${h}`);
    }
  });
});

// ----------------------------------------------------------------------------------------------- misc

test('no key sequence on the grip ever sends an out-of-range or fractional size', async () => {
  await withFixture(PANEL, 'no-invalid', viewportOf(380, 600), async ({ page, base }) => {
    await openWeather(page, base);
    await grip(page).focus();
    for (const key of ['End', 'ArrowRight', 'ArrowDown', 'Shift+ArrowRight', 'Shift+ArrowDown', 'Home', 'ArrowLeft', 'ArrowUp', 'Shift+ArrowUp', 'Shift+ArrowLeft', 'ArrowRight']) await page.keyboard.press(key);
    await settle(page, 700);
    assert.deepEqual(await page.evaluate(() => window.fixture.resizeRejected()), []);
    for (const request of await resizes(page)) {
      assert.ok(Number.isInteger(request.width) && Number.isInteger(request.height));
      assert.ok(request.width >= 380 && request.width <= 760 && request.height >= 600 && request.height <= 900);
    }
  });
});

test('reduced motion: resizing and metric changes swap without running animations at 760x900', async () => {
  await withFixture(PANEL, 'reduced-motion-large', { contextOptions: { viewport: { width: 380, height: 600 }, reducedMotion: 'reduce' } }, async ({ page, base }) => {
    await openWeather(page, base);
    await setWindow(page, 760, 900, 'wide');
    await metricTab(page, 'Wind').click();
    await metricSelected(page, 'Wind');
    const running = await page.evaluate(() => document.getAnimations().filter((animation) => animation.playState === 'running').length);
    assert.equal(running, 0);
    const m = await probe(page);
    assert.deepEqual([m.pageOverflowX, m.pageOverflowY], [false, false]);
  });
});

test('forced colors: the graph line, the grip mark and the metric tabs remain visible at 760x900', async () => {
  await withFixture(PANEL, 'forced-colors-large', { contextOptions: { viewport: { width: 760, height: 900 }, forcedColors: 'active' } }, async ({ page, base }) => {
    await openWeather(page, base);
    await setWindow(page, 760, 900, 'wide');
    const m = await page.evaluate(() => {
      const paths = [...document.querySelectorAll('[aria-roledescription="interactive chart"] svg path')];
      const gripEl = document.querySelector('button[aria-label^="Resize panel"]');
      const after = getComputedStyle(gripEl, '::after');
      return {
        strokes: paths.map((path) => getComputedStyle(path).stroke),
        gripMark: `${after.borderRightWidth} ${after.borderRightStyle}`,
        tabs: [...document.querySelectorAll('[role="tablist"][aria-label="Graph metric"] [role="tab"]')].map((tab) => tab.getBoundingClientRect().width)
      };
    });
    assert.ok(m.strokes.some((stroke) => stroke && stroke !== 'none' && !/rgba\(0, 0, 0, 0\)/.test(stroke)), `a graph line stays stroked (${m.strokes.join(' | ')})`);
    assert.doesNotMatch(m.gripMark, /^0px|none/, 'the grip mark is drawn');
    assert.ok(m.tabs.length === 7 && m.tabs.every((width) => width > 8));
  });
});
