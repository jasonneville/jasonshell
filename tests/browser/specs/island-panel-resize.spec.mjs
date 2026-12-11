import assert from 'node:assert/strict';
import { mkdirSync } from 'node:fs';
import test from 'node:test';
import { resultsPath } from '../support/browser.mjs';
import { useBrowser, withFixture } from '../support/harness.mjs';

// Movable, symmetric-resizable island panel + the responsive Weather layout in real Chromium: the PRODUCTION IslandPanelSurface behind
// the real @tauri-apps/api transport (fixture tests/browser/island-panel/main.ts). Rust is stood in for by tests/browser/support/
// fakePanelGeometry.ts: it clamps every `set_panel_geometry { request }` like the contract (380..1600 x 600..1200, margin 8, rejects
// malformed requests with `invalid`) and calls window.__rustResize(w, h), which the spec binds to page.setViewportSize, so the panel
// really changes size and its ResizeObserver / container queries really react.
// Pinned (see also tests/browser/specs/movable-panel.spec.mjs for the neutral-host journeys, tests/components/movable-panel-*.test.ts
// and tests/islandPanelLayout.test.mjs):
//   * the carousel header is the move handle (grab dots; no state chip); the old bottom-right grip, its size tag and the arrow/End keys
//     are gone; five symmetric rails resize live (width + 2 dx, height + dy; the centre stays), Alt keys 20 px, double-click resets.
//   * layout tiers by content box: < 518 compact, 518..677 medium, 678..1037 wide, >= 1038 xwide (three columns; data-panel-tier on the dialog).
//   * everything fits with no scrolling at every size 380x600..1600x1200; the radar is a card or the last metric tab; the Weather tab leaves no dead space
//     (<= 48 px under the last block of any column, <= 40 px between neighbouring blocks) at large sizes.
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
const dialog = (page) => page.getByRole('dialog', { name: 'Island hub' });
const handle = (page) => page.locator('.island-carousel-header');
const rail = (page, dir) => page.locator(`.h.h-${dir}`);
const chip = (page) => page.locator('.chip.state');
const graph = (page) => page.locator('[aria-roledescription="interactive chart"]');
const metricTab = (page, name) => page.getByRole('tablist', { name: 'Graph metric' }).getByRole('tab', { name });
const readout = async (page) => flat(await page.getByTestId('weather-graph-readout').innerText());
const requests = (page) => page.evaluate(() => window.fixture.requests());
const commits = async (page) => (await requests(page)).filter((request) => request.commit);
const rejected = (page) => page.evaluate(() => window.fixture.rejected());
const readoutText = (page) => page.locator('.readout').evaluate((el) => [...el.childNodes].map((node) => (node.textContent ?? '').replace(/\s+/g, ' ').trim()).filter(Boolean).join(' '));
const waitSize = (page, width, height) => page.waitForFunction(([w, h]) => window.innerWidth === w && window.innerHeight === h, [width, height]);
const waitCommit = (page, count = 1) => page.waitForFunction((expected) => window.fixture.requests().filter((request) => request.commit).length >= expected, count);
async function centerOf(locator) {
  const box = await locator.boundingBox();
  assert.ok(box, 'element is visible');
  return { x: box.x + box.width / 2, y: box.y + box.height / 2, box };
}
async function dragStart(page, from, to, steps = 6) {
  await page.mouse.move(from.x, from.y);
  await page.mouse.down();
  await page.mouse.move(to.x, to.y, { steps });
}
const viewport = (page) => page.evaluate(() => ({ width: window.innerWidth, height: window.innerHeight }));
const tierOf = (page) => dialog(page).getAttribute('data-panel-tier');

async function open(page, base, query = WEATHER) {
  // Stand-in for Rust applying the requested window size (before the first navigation so the binding exists).
  await page.exposeFunction('__rustResize', (width, height) => page.setViewportSize({ width, height }));
  await page.goto(`${base}${query}`);
  await page.waitForFunction(() => document.documentElement.dataset.ready === 'true');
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
  // wide / xwide (`flex`): the designer owns the exact numbers; days / strip / graph height are MINIMUMS (they grow with height) and
  // the graph width is whatever the column measures.
  { w: 680, h: 600, tier: 'wide', days: 5, tiles: 6, strip: 1, graph: [null, 240], flex: true },
  { w: 680, h: 700, tier: 'wide', days: 5, tiles: 6, strip: 1, graph: [null, 240], flex: true },
  { w: 760, h: 600, tier: 'wide', days: 5, tiles: 6, strip: 1, graph: [null, 240], flex: true },
  { w: 760, h: 900, tier: 'wide', days: 7, tiles: 6, strip: 2, graph: [null, 330], flex: true },
  { w: 1000, h: 1100, tier: 'wide', days: 7, tiles: 6, strip: 2, graph: [null, 330], flex: true },
  { w: 1039, h: 700, tier: 'wide', days: 5, tiles: 6, strip: 1, graph: [null, 240], flex: true },
  { w: 1040, h: 700, tier: 'xwide', days: 5, tiles: 6, strip: 1, graph: [null, 240], flex: true },
  { w: 1400, h: 1000, tier: 'xwide', days: 7, tiles: 6, strip: 2, graph: [null, 330], flex: true },
  { w: 1600, h: 1200, tier: 'xwide', days: 7, tiles: 6, strip: 2, graph: [null, 330], flex: true },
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
  const chipEl = document.querySelector('.island-carousel-header .chip.state');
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
    chip: chipEl ? rect(chipEl) : null,
    legacyGrip: document.querySelectorAll('button[aria-label^="Resize panel"]').length + document.querySelectorAll('[data-testid="island-size-tag"]').length,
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

test('harness: the fake set_panel_geometry clamps and rejects like Rust and moves the window like set_size (guards the other specs)', async () => {
  await withFixture(PANEL, 'harness-resize', viewportOf(380, 600), async ({ page, base }) => {
    await open(page, base, '');
    const invoke = (request) => page.evaluate((payload) => window.__TAURI_INTERNALS__.invoke('set_panel_geometry', { request: payload }).then((answer) => answer, (error) => error?.code ?? String(error)), request);
    const ok = await invoke({ centerX: 960, width: 500, height: 700, commit: false });
    assert.deepEqual([ok.width, ok.height, ok.centerX], [500, 700, 960]);
    await page.waitForFunction(() => window.innerWidth === 500 && window.innerHeight === 700);
    const clamped = await invoke({ centerX: 960, width: 5000, height: 10, commit: false });
    assert.deepEqual([clamped.width, clamped.height], [1600, 600], 'sizes are clamped, never rejected');
    const walled = await invoke({ centerX: -9000, width: 400, height: 600, commit: false });
    assert.equal(walled.centerX, 8 + 200, 'the centre keeps the 8 px margin');
    for (const bad of [{ centerX: Number.NaN, width: 400, height: 600, commit: false }, { centerX: 960, width: 400.5, height: 600, commit: false }, { centerX: 960, width: 400, height: 600 }, { centerX: 960, width: -1, height: 600, commit: true }]) {
      assert.equal(await invoke(bad), 'invalid', JSON.stringify(bad));
    }
    assert.equal((await rejected(page)).length, 4);
    assert.equal((await requests(page)).length, 3);
    assert.deepEqual(await viewport(page), { width: 400, height: 600 });
  });
});

// ----------------------------------------------------------------------------------------------- multi-size layout

for (const layout of LAYOUTS) {
  test(`layout ${layout.w}x${layout.h}: ${layout.tier}, ${layout.flex ? '>= ' : ''}${layout.days} days, ${layout.tiles} tiles, hour strip ${layout.flex ? '>= ' : ''}${layout.strip}, graph ${layout.graph.map((v) => v ?? 'auto').join('x')}, nothing overflows`, async () => {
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
      if (layout.flex) assert.ok(m.days.length >= layout.days && m.days.length <= 7, `day rows ${m.days.length} (>= ${layout.days}, <= 7)`);
      else assert.equal(m.days.length, layout.days, 'day rows');
      assert.equal(m.tiles.length, layout.tiles, 'tiles');
      const box = /^0 0 (\d+) (\d+)$/.exec(m.svgViewBox ?? '');
      assert.ok(box, `graph viewBox ${m.svgViewBox}`);
      if (layout.flex) {
        // With the radar card the default split gives the graph 0.85 of the layout height (radarSplit.ts SPLIT_DEFAULT_GRAPH_SCALE).
        const floor = Math.round(layout.graph[1] * 0.85);
        assert.ok(Number(box[2]) >= floor, `the graph is at least ${floor} tall (${box[2]})`);
      }
      else assert.equal(m.svgViewBox, `0 0 ${layout.graph[0]} ${layout.graph[1]}`, 'graph box');
      assert.ok(Math.abs(m.svg.width - Number(box[1])) <= 1.5, `the graph is drawn at its measured width (${m.svg.width} vs ${box[1]})`);
      assert.ok(m.svg.left >= m.group.left - 1 && m.svg.right <= m.group.right + 1, 'the svg stays inside the interactive area');
      const stripRows = m.stripItems.length / 8;
      if (layout.flex) {
        assert.ok(Number.isInteger(stripRows) && stripRows >= layout.strip && stripRows <= 4, `hour strip rows ${stripRows} (>= ${layout.strip}, <= 4)`);
        assert.equal(m.stripLabel, `Next ${8 * stripRows} hours`, 'hour strip label matches its items');
      } else {
        assert.equal(m.stripLabel, layout.strip === 0 ? null : `Next ${8 * layout.strip} hours`, 'hour strip');
        assert.equal(m.stripItems.length, 8 * layout.strip);
      }
      assert.doesNotMatch(m.text, /NaN|undefined|Infinity/i);
      assert.equal(m.legacyGrip, 0, 'the old grip and size tag are gone');
      assert.equal(m.chip, null, 'the island header renders no state chip at any size');
      for (const row of m.days) assert.ok(row.height > 8, 'day rows are not squashed to nothing');
      if (layout.tier === 'xwide') {
        assert.ok(m.hero.temp.right <= m.tablist.left + 1, 'xwide: hero column left of the metric column');
        assert.ok(m.dayList.right <= m.group.left + 1, 'xwide: day rows in the left column, graph in the middle');
        const tileLeft = Math.min(...m.tiles.map((r) => r.left));
        const tileRight = Math.max(...m.tiles.map((r) => r.right));
        assert.ok(tileLeft >= m.group.right - 1 && tileLeft >= m.stripRect.right - 1, 'xwide: the tiles grid is its own third column, right of the graph and the hour strip');
        assert.ok(tileRight <= layout.w + 0.5, 'xwide: the tiles column stays inside the window');
        assert.ok(m.tileLefts <= 3 && m.tileTops >= 2, 'xwide: a narrow tiles grid (<= 3 columns, >= 2 rows)');
        assert.ok(m.summary && m.summary.top >= m.group.bottom - 1, 'xwide: "Next 24 h" summary under the graph');
        assert.ok(m.stripRect.top >= m.summary.bottom - 1 && m.stripRect.left >= m.dayList.right - 1, 'xwide: hour strip under the summary in the middle column');
        for (const item of m.stripItems) assert.ok(item.right <= m.stripRect.right + 1 && item.left >= m.stripRect.left - 1, 'strip items stay in the strip');
      } else if (layout.tier === 'wide') {
        assert.ok(m.hero.temp.right <= m.tablist.left + 1, 'wide: hero column left of the metric column');
        assert.ok(m.dayList.right <= m.group.left + 1, 'wide: day rows in the left column, graph in the right');
        assert.equal(m.tileLefts, 3, 'wide: tiles in 3 columns');
        assert.equal(m.tileTops, 2, 'wide: tiles in 2 rows');
        assert.ok(m.summary && m.summary.top >= m.group.bottom - 1, 'wide: "Next 24 h" summary under the graph');
        assert.ok(m.stripRect.top >= m.summary.bottom - 1 && m.stripRect.left >= m.dayList.right - 1, 'wide: hour strip under the summary in the right column');
        assert.equal(new Set(m.stripItems.map((r) => Math.round(r.top))).size, stripRows, 'strip rows');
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
    for (const [w, h, tier] of [[760, 900, 'wide'], [1600, 1200, 'xwide'], [560, 700, 'medium'], [380, 600, 'compact'], [680, 640, 'wide'], [1040, 800, 'xwide'], [1039, 800, 'wide'], [520, 900, 'medium'], [1400, 1000, 'xwide'], [380, 900, 'compact'], [760, 600, 'wide']]) {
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
    const strip = page.locator('ul[aria-label^="Next "][aria-label$=" hours"]');
    assert.match(flat(await strip.getByRole('listitem').first().innerText()), /\d{1,2}(AM|PM)\s*21°\s*70%/);
    assert.equal(await page.getByRole('tablist', { name: 'Graph metric' }).getByRole('tab').count(), 7);
    await shot(page, 'wide-760x900');
  });
});

/**
 * Dead-space probe for the Weather tab. The content blocks (hero text, precip, day rows, tiles, metric tabs, graph, summary,
 * hour strip) are grouped into columns by horizontal overlap; per column the blocks are walked top to bottom.
 */
const deadSpace = (page) => page.evaluate(() => {
  const rect = (element) => { const r = element.getBoundingClientRect(); return { left: r.left, top: r.top, right: r.right, bottom: r.bottom, id: element.dataset?.testid ?? element.getAttribute('aria-label') ?? element.getAttribute('aria-roledescription') ?? element.tagName }; };
  const selectors = [
    '[data-testid="weather-city"]', '[data-testid="weather-temp"]', '[data-testid="weather-condition"]', '[data-testid="weather-precip"]',
    '[data-testid="weather-day"]', '[data-testid^="weather-tile-"]', '[role="tablist"][aria-label="Graph metric"]',
    '[aria-roledescription="interactive chart"]', '[data-testid="weather-summary"]', 'ul[aria-label^="Next "][aria-label$=" hours"]',
    '[data-testid="weather-radar"]'
  ];
  const blocks = selectors.flatMap((selector) => [...document.querySelectorAll(selector)]).map(rect).filter((r) => r.right - r.left > 0 && r.bottom - r.top > 0);
  const columns = [];
  for (const block of [...blocks].sort((a, b) => a.left - b.left)) {
    const hit = columns.find((column) => block.left < column.right - 0.5 && block.right > column.left + 0.5);
    if (hit) { hit.blocks.push(block); hit.left = Math.min(hit.left, block.left); hit.right = Math.max(hit.right, block.right); }
    else columns.push({ left: block.left, right: block.right, blocks: [block] });
  }
  const updated = document.querySelector('[data-testid="weather-updated"]');
  const footer = (updated?.closest('.weather-footer') ?? updated)?.getBoundingClientRect();
  return {
    footerTop: footer ? footer.top : null,
    columns: columns.map((column) => {
      const sorted = [...column.blocks].sort((a, b) => a.top - b.top);
      let reach = sorted[0].bottom;
      let worst = { gap: 0, between: '' };
      for (let i = 1; i < sorted.length; i += 1) {
        const gap = sorted[i].top - reach;
        if (gap > worst.gap) worst = { gap, between: `${sorted[i - 1].id} -> ${sorted[i].id}` };
        reach = Math.max(reach, sorted[i].bottom);
      }
      return { left: Math.round(column.left), right: Math.round(column.right), bottom: reach, count: sorted.length, worst };
    })
  };
});

for (const [w, h, tier, columns] of [[760, 900, 'wide', 2], [1000, 1100, 'wide', 2], [1400, 1000, 'xwide', 3], [1600, 1200, 'xwide', 3], [1040, 700, 'xwide', 3]]) {
  test(`dead space ${w}x${h} (${tier}): every column is filled (<= 40 px between blocks, <= 48 px above the footer), nothing overflows`, async () => {
    await withFixture(PANEL, `dead-space-${w}x${h}`, viewportOf(w, h), async ({ page, base }) => {
      await openWeather(page, base);
      await setWindow(page, w, h, tier);
      const m = await probe(page);
      assert.deepEqual([m.pageOverflowX, m.pageOverflowY, m.tabpanelOverflow], [false, false, false], 'no scrolling');
      assert.deepEqual(m.outside, [], 'nothing outside the window');
      assert.deepEqual(m.clipped, [], 'nothing clipped');
      const d = await deadSpace(page);
      assert.ok(d.footerTop !== null && d.footerTop > 0, 'the footer is measurable');
      assert.equal(d.columns.length, columns, `${columns} content columns, got ${JSON.stringify(d.columns.map((c) => [c.left, c.right]))}`);
      for (const column of d.columns) {
        assert.ok(column.worst.gap <= 40, `column ${column.left}..${column.right}: ${Math.round(column.worst.gap)} px hole between ${column.worst.between}`);
        const below = d.footerTop - column.bottom;
        assert.ok(below >= -1 && below <= 48, `column ${column.left}..${column.right}: ${Math.round(below)} px of empty space above the footer`);
      }
      await shot(page, `dead-space-${w}x${h}`);
    });
  });
}

test('dead space: the xwide tier keeps the day list, the graph column and the tiles column in that left-to-right order with the header chip clear', async () => {
  await withFixture(PANEL, 'xwide-order', viewportOf(1400, 1000), async ({ page, base }) => {
    await openWeather(page, base);
    await setWindow(page, 1400, 1000, 'xwide');
    assert.equal(await tierOf(page), 'xwide');
    const m = await probe(page);
    const tileLeft = Math.min(...m.tiles.map((r) => r.left));
    assert.ok(m.dayList.right <= m.group.left + 1 && m.group.right <= tileLeft + 1, 'days | graph | tiles');
    assert.equal(m.tiles.length, 6);
    assert.equal(m.days.length, 7);
    assert.ok(m.stripItems.length >= 16, 'a taller panel shows at least two hour-strip rows');
    assert.equal(m.chip, null, 'no header chip');
  });
});

test('layout: with air quality missing the AQI tile shows a dash and the metric is absent (medium)', async () => {
  await withFixture(PANEL, 'no-aqi', viewportOf(560, 700), async ({ page, base }) => {
    await openWeather(page, base, `${WEATHER}&aqi=null`);
    await setWindow(page, 560, 700, 'medium');
    const tile = flat(await page.getByTestId('weather-tile-aqi').innerText());
    assert.match(tile, /[–-]/);
    assert.doesNotMatch(tile, /NaN|null|undefined/);
    assert.equal(await page.getByRole('tablist', { name: 'Graph metric' }).getByRole('tab').count(), 7, '6 metrics + the Radar tab');
    assert.equal(await metricTab(page, 'Air quality').count(), 0);
  });
});

// ----------------------------------------------------------------------------------------------- movable: handle, rails, keys

test('handle: the carousel header is the grab handle with grab dots and no state chip; no grip, no size tag; five rails', async () => {
  await withFixture(PANEL, 'handle-shape', viewportOf(380, 600), async ({ page, base }) => {
    const check = async () => {
      assert.equal(await page.locator('.js-movable-panel').count(), 1);
      assert.equal(await handle(page).locator('.grab-dots').count(), 1, 'grab dots in the header');
      assert.equal(await handle(page).evaluate((el) => el.firstElementChild?.classList.contains('grab-dots')), true, 'grab dots come first');
      assert.equal(await chip(page).count(), 0, 'the island header has no state chip (default state)');
      assert.equal(await page.getByRole('button', { name: /^Resize panel/ }).count(), 0);
      assert.equal(await page.getByTestId('island-size-tag').count(), 0);
      assert.equal(await handle(page).locator('.ib.close, button[aria-label*="Close"]').count(), 0, 'the island has no close button');
      assert.equal(await page.locator('.h').count(), 5);
      assert.equal(await page.evaluate(() => getComputedStyle(document.querySelector('.island-carousel-header')).cursor), 'grab');
      assert.equal(await page.evaluate(() => getComputedStyle(document.querySelector('.h.h-r')).cursor), 'ew-resize');
    };
    await open(page, base, '');
    await check();
    await page.goto(base + WEATHER);
    await page.waitForFunction(() => document.documentElement.dataset.ready === 'true');
    await check();
  });
});

test('handle: the Media / Weather tabs still switch and never grab the panel', async () => {
  await withFixture(PANEL, 'handle-tabs', viewportOf(380, 600), async ({ page, base }) => {
    await open(page, base, '');
    const weather = page.getByRole('tab', { name: /^Weather/ });
    const from = await centerOf(weather);
    await dragStart(page, from, { x: from.x + 60, y: from.y }, 4);
    await page.mouse.up();
    assert.deepEqual((await requests(page)).filter((request) => request.commit), []);
    await weather.click();
    assert.equal(await weather.getAttribute('aria-selected'), 'true');
    assert.deepEqual(await rejected(page), []);
  });
});

test('move: dragging the header moves the panel (centre x), never resizes, commits once and saves the absolute centre', async () => {
  await withFixture(PANEL, 'move', viewportOf(380, 600), async ({ page, base }) => {
    await openWeather(page, base);
    const start = await centerOf(handle(page).locator('.grab-dots'));
    await dragStart(page, start, { x: start.x + 90, y: start.y });
    await page.waitForFunction(() => window.fixture.requests().some((request) => request.centerX === 1050));
    assert.match(await readoutText(page), /^x 1050 · \+90 from Island$/);
    await page.mouse.up();
    await waitCommit(page);
    assert.deepEqual(await commits(page), [{ centerX: 1050, width: 380, height: 600, commit: true }]);
    assert.deepEqual(await page.evaluate(() => window.fixture.saved()), { width: 380, height: 600, centerX: 1050 });
    assert.deepEqual(await viewport(page), { width: 380, height: 600 });
    assert.equal(await page.getByRole('tab', { name: /^Weather/ }).getAttribute('aria-selected'), 'true', 'a drag never switches the carousel tab');
    assert.deepEqual(await rejected(page), []);
  });
});

test('rails: a real right-rail drag resizes live (width + 2 dx), the centre stays, one commit on release', async () => {
  await withFixture(PANEL, 'rail-drag', viewportOf(380, 600), async ({ page, base }) => {
    await openWeather(page, base);
    const r = await centerOf(rail(page, 'r'));
    await dragStart(page, r, { x: r.x + 100, y: r.y });
    await waitSize(page, 580, 600);
    assert.equal(await readoutText(page), '580 × 600 center 960');
    assert.deepEqual(await commits(page), [], 'nothing is committed while dragging');
    await page.mouse.up();
    await waitCommit(page);
    assert.deepEqual(await commits(page), [{ centerX: 960, width: 580, height: 600, commit: true }]);
    await setWindow(page, 580, 600, 'medium');
    const b = await centerOf(rail(page, 'br'));
    await dragStart(page, b, { x: b.x + 40, y: b.y + 120 });
    await waitSize(page, 660, 720);
    await page.mouse.up();
    await waitCommit(page, 2);
    assert.deepEqual((await commits(page)).at(-1), { centerX: 960, width: 660, height: 720, commit: true });
    assert.deepEqual(await rejected(page), []);
  });
});

test('rails: dragging far past the limits clamps to 1600x1200 and 380x600 and never asks Rust for an invalid size', async () => {
  await withFixture(PANEL, 'rail-clamp', viewportOf(380, 600), async ({ page, base }) => {
    await openWeather(page, base);
    const b = await centerOf(rail(page, 'br'));
    await dragStart(page, b, { x: b.x + 2000, y: b.y + 2000 }, 8);
    await waitSize(page, 1600, 1200);
    assert.match(await readoutText(page), /^1600 × 1200 max center 960$/);
    await page.mouse.up();
    await waitCommit(page);
    assert.deepEqual((await commits(page)).at(-1), { centerX: 960, width: 1600, height: 1200, commit: true });
    const t = await centerOf(rail(page, 'br'));
    await dragStart(page, t, { x: t.x - 3000, y: t.y - 3000 }, 8);
    await waitSize(page, 380, 600);
    await page.mouse.up();
    await waitCommit(page, 2);
    assert.deepEqual((await commits(page)).at(-1), { centerX: 960, width: 380, height: 600, commit: true });
    assert.deepEqual(await rejected(page), []);
  });
});

test('rails: the width and height are not capped at 760x900 any more (a right-rail drag reaches 1180 wide, a bottom-rail drag 1100 tall)', async () => {
  await withFixture(PANEL, 'rail-uncapped', viewportOf(380, 600), async ({ page, base }) => {
    await openWeather(page, base);
    const r = await centerOf(rail(page, 'r'));
    await dragStart(page, r, { x: r.x + 400, y: r.y }, 8);
    await waitSize(page, 1180, 600);
    await page.mouse.up();
    await waitCommit(page);
    assert.deepEqual((await commits(page)).at(-1), { centerX: 960, width: 1180, height: 600, commit: true });
    assert.equal(await tierOf(page), 'xwide');
    const b = await centerOf(rail(page, 'b'));
    await dragStart(page, b, { x: b.x, y: b.y + 500 }, 8);
    await waitSize(page, 1180, 1100);
    await page.mouse.up();
    await waitCommit(page, 2);
    assert.deepEqual((await commits(page)).at(-1), { centerX: 960, width: 1180, height: 1100, commit: true });
    assert.deepEqual(await rejected(page), []);
  });
});

test('rails: a restored 1500x1100 size is applied (no clamp to the old 760x900) and renders the xwide tier fitted', async () => {
  await withFixture(PANEL, 'restore-large', viewportOf(380, 600), async ({ page, base }) => {
    await openWeather(page, base);
    const answer = await page.evaluate(() => window.__TAURI_INTERNALS__.invoke('set_panel_geometry', { request: { centerX: 960, width: 1500, height: 1100, commit: true } }));
    assert.deepEqual([answer.width, answer.height, answer.maxWidth, answer.maxHeight], [1500, 1100, 1600, 1200]);
    await waitSize(page, 1500, 1100);
    await page.waitForFunction(() => document.getElementById('island-panel')?.dataset.panelTier === 'xwide');
  });
});

test('rails: a click without movement and a drag that ends where it started send no commit', async () => {
  await withFixture(PANEL, 'rail-noop', viewportOf(380, 600), async ({ page, base }) => {
    await openWeather(page, base);
    const r = await centerOf(rail(page, 'r'));
    await page.mouse.click(r.x, r.y);
    await dragStart(page, r, { x: r.x + 40, y: r.y }, 3);
    await page.mouse.move(r.x, r.y, { steps: 3 });
    await page.mouse.up();
    await settle(page, 200);
    assert.deepEqual(await commits(page), []);
    assert.equal(await page.getByRole('tab', { name: /^Weather/ }).getAttribute('aria-selected'), 'true');
  });
});

test('keyboard: Alt+arrows resize 20 px symmetrically (a burst commits once), Alt+Home resets, the carousel does not react', async () => {
  await withFixture(PANEL, 'keys', viewportOf(380, 600), async ({ page, base }) => {
    await openWeather(page, base);
    await page.locator('.js-movable-panel').focus();
    await page.keyboard.press('Alt+ArrowRight');
    await page.keyboard.press('Alt+ArrowRight');
    await page.keyboard.press('Alt+ArrowDown');
    await waitSize(page, 420, 620);
    await waitCommit(page);
    assert.deepEqual(await commits(page), [{ centerX: 960, width: 420, height: 620, commit: true }], 'one trailing commit with the final size');
    assert.equal(await page.getByRole('tab', { name: /^Weather/ }).getAttribute('aria-selected'), 'true', 'Alt+arrows never switch the carousel tab');
    await page.keyboard.press('Alt+Shift+ArrowRight');
    await waitCommit(page, 2);
    assert.deepEqual((await commits(page)).at(-1), { centerX: 980, width: 420, height: 620, commit: true });
    await page.keyboard.press('Alt+Home');
    await waitSize(page, 380, 600);
    await page.keyboard.press('Alt+Shift+Home');
    await page.waitForFunction(() => { const last = window.fixture.requests().at(-1); return last?.commit && last.centerX === 960 && last.width === 380; });
    assert.deepEqual(await page.evaluate(() => window.fixture.saved()), { width: 380, height: 600 });
    assert.deepEqual(await rejected(page), []);
  });
});

test('rails: double-click resets to 380x600 with an immediate commit', async () => {
  await withFixture(PANEL, 'rail-dblclick', viewportOf(380, 600), async ({ page, base }) => {
    await openWeather(page, base);
    const r = await centerOf(rail(page, 'r'));
    await dragStart(page, r, { x: r.x + 50, y: r.y }, 4);
    await page.mouse.up();
    await waitSize(page, 480, 600);
    await waitCommit(page);
    const target = await centerOf(rail(page, 'br'));
    await page.mouse.dblclick(target.x, target.y);
    await waitSize(page, 380, 600);
    await waitCommit(page, 2);
    assert.deepEqual((await commits(page)).at(-1), { centerX: 960, width: 380, height: 600, commit: true });
  });
});

test('reopen: a restored size is applied by Rust and a remembered centre that no longer fits is adjusted silently (no chip)', async () => {
  await withFixture(PANEL, 'reopen', viewportOf(380, 600), async ({ page, base }) => {
    await open(page, base, '');
    await page.evaluate(() => window.fixture.seedSaved({ width: 600, height: 700, centerX: 1800 }));
    await page.evaluate(() => window.fixture.setWorkArea(0, 1400));
    await page.evaluate(() => window.fixture.reopen());
    await waitSize(page, 600, 700);
    await page.evaluate(() => new Promise((resolve) => setTimeout(resolve, 200)));
    assert.equal(await chip(page).count(), 0, 'an adjusted placement shows no chip on the island');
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
// Graph plot geometry (weatherChart.ts): the first hour sits at gutter 28 + 7 (max bar half-width), the last 12 px inside the right edge.
const PLOT_LEFT = 28 + 7;
const PLOT_RIGHT_INSET = 12;
/** Page x of hour `index` on the drawn graph (viewBox -> pixels, 24 hours). */
const hourX = (page, index) => page.evaluate(({ i, left, rightInset }) => {
  const svg = document.querySelector('[aria-roledescription="interactive chart"] svg');
  const r = svg.getBoundingClientRect();
  const [, , vw] = svg.getAttribute('viewBox').split(' ').map(Number);
  const step = (vw - left - rightInset) / 23;
  return { x: r.left + ((left + i * step) / vw) * r.width, y: r.top + r.height * 0.5, step: (step / vw) * r.width };
}, { i: index, left: PLOT_LEFT, rightInset: PLOT_RIGHT_INSET });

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
    await page.waitForFunction(() => document.activeElement?.getAttribute('aria-label') === 'Radar');
    await page.keyboard.press('ArrowRight');
    assert.equal(await page.evaluate(() => document.activeElement?.getAttribute('aria-label')), 'Radar', 'the Radar tab is last and the arrows do not wrap');
    await page.keyboard.press('Home');
    await page.waitForFunction(() => document.activeElement?.getAttribute('aria-label') === 'Temperature');
    assert.equal(await page.getByRole('tab', { name: /^Weather/ }).getAttribute('aria-selected'), 'true');
    const tabindexes = await page.getByRole('tablist', { name: 'Graph metric' }).getByRole('tab').evaluateAll((tabs) => tabs.map((tab) => tab.tabIndex));
    assert.deepEqual(tabindexes, [0, -1, -1, -1, -1, -1, -1, -1]);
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
    assert.equal((await probe(page)).svgViewBox, '0 0 373 281', 'wide with the radar card: 0.85 of the layout graph height');
    assert.equal(await readout(page), before, 'the chosen hour survives the re-layout');
    await setWindow(page, 380, 600, 'compact');
    assert.equal((await probe(page)).svgViewBox, '0 0 346 104');
    const at = await hourX(page, 23);
    await page.mouse.move(at.x, at.y);
    assert.match(await readout(page), /^\S+ 10° · Feels 8°/);
  });
});

// ----------------------------------------------------------------------------------------------- media tab at large sizes

test('media at 760x900: one centred column, a larger art tile (<= 176px), the waveform spanning the panel edge to edge, the seek column capped, the rings pinned to the bottom', async () => {
  await withFixture(PANEL, 'media-large', viewportOf(380, 600), async ({ page, base }) => {
    await open(page, base, '?art=1');
    await page.getByTestId('island-ring-cpu').waitFor();
    const measure = () => page.evaluate(() => {
      const rect = (id) => { const r = document.querySelector(`[data-testid="${id}"]`).getBoundingClientRect(); return { left: r.left, right: r.right, top: r.top, bottom: r.bottom, width: r.width, height: r.height, center: (r.left + r.right) / 2 }; };
      const root = document.documentElement;
      return { art: rect('island-art'), wave: rect('island-waveform'), seek: (() => { const r = document.querySelector('[role="slider"][aria-label="Seek"]').getBoundingClientRect(); return { width: r.width }; })(), cpu: rect('island-ring-cpu'), ram: rect('island-ring-ram'), overflow: root.scrollWidth > root.clientWidth + 1 || root.scrollHeight > root.clientHeight + 1 };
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
    assert.ok(Math.abs(large.wave.width - 760) <= 2, `the waveform spans the panel edge to edge (${large.wave.width} of 760)`);
    assert.ok(large.wave.width > 26 * 16 + 100, `the waveform is wider than the capped column (${large.wave.width})`);
    assert.ok(large.seek.width <= 26 * 16 + 1, `the seek column stays capped at 26rem (${large.seek.width})`);
    assert.ok(large.wave.width >= small.wave.width - 1, 'the waveform never shrinks');
    assert.ok(large.cpu.bottom <= 900.5 && large.ram.bottom <= 900.5 && large.cpu.bottom >= 900 - 90 && large.ram.bottom >= 900 - 90, `rings pinned low (cpu ${large.cpu.bottom}, ram ${large.ram.bottom})`);
    assert.ok(large.wave.bottom < large.cpu.top, 'the waveform is above the rings');
    await shot(page, 'media-760x900');
  });
});

test('media: every size from 380x600 to 1600x1200 fits without scrolling and keeps the transport usable', async () => {
  await withFixture(PANEL, 'media-sweep', viewportOf(380, 600), async ({ page, base }) => {
    await open(page, base, '');
    await page.getByTestId('island-ring-cpu').waitFor();
    for (const [w, h] of [[380, 600], [520, 640], [680, 800], [760, 600], [380, 900], [760, 900], [1000, 1100], [1040, 700], [1600, 1200], [1600, 600], [380, 1200]]) {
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

test('no key sequence ever sends an out-of-range or fractional size', async () => {
  await withFixture(PANEL, 'no-invalid', viewportOf(380, 600), async ({ page, base }) => {
    await openWeather(page, base);
    await page.locator('.js-movable-panel').focus();
    for (const key of ['Alt+ArrowRight', 'Alt+ArrowDown', 'Alt+Shift+ArrowRight', 'Alt+Home', 'Alt+ArrowLeft', 'Alt+ArrowUp', 'Alt+Shift+ArrowLeft', 'Alt+Shift+Home', 'Alt+ArrowRight']) await page.keyboard.press(key);
    await settle(page, 700);
    assert.deepEqual(await rejected(page), []);
    for (const request of await requests(page)) {
      assert.ok(Number.isInteger(request.width) && Number.isInteger(request.height), 'whole numbers only');
      assert.ok(Number.isFinite(request.centerX));
      assert.ok(request.width >= 380 && request.width <= 1600 && request.height >= 600 && request.height <= 1200);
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

test('forced colors: the graph line, the grab dots and the metric tabs remain visible at 760x900', async () => {
  await withFixture(PANEL, 'forced-colors-large', { contextOptions: { viewport: { width: 760, height: 900 }, forcedColors: 'active' } }, async ({ page, base }) => {
    await openWeather(page, base);
    await setWindow(page, 760, 900, 'wide');
    const m = await page.evaluate(() => {
      const paths = [...document.querySelectorAll('[aria-roledescription="interactive chart"] svg path')];
      const dots = getComputedStyle(document.querySelector('.island-carousel-header .grab-dots'));
      return {
        strokes: paths.map((path) => getComputedStyle(path).stroke),
        dots: { display: dots.display, visibility: dots.visibility },
        tabs: [...document.querySelectorAll('[role="tablist"][aria-label="Graph metric"] [role="tab"]')].map((tab) => tab.getBoundingClientRect().width)
      };
    });
    assert.ok(m.strokes.some((stroke) => stroke && stroke !== 'none' && !/rgba\(0, 0, 0, 0\)/.test(stroke)), `a graph line stays stroked (${m.strokes.join(' | ')})`);
    assert.notEqual(m.dots.display, 'none');
    assert.equal(m.dots.visibility, 'visible');
    assert.ok(m.tabs.length === 7 && m.tabs.every((width) => width > 8));
  });
});
