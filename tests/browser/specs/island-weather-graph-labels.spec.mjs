import assert from 'node:assert/strict';
import test from 'node:test';
import { resultsPath } from '../support/browser.mjs';
import { useBrowser, withFixture } from '../support/harness.mjs';
import { GL_ARGS } from '../support/radarMap.mjs';

// Fix #8, real Chromium bounding boxes: the Weather tab graph labels are readable and collide with nothing.
//   * every metric (temp, precip, wind, uv, hum, aqi, cloud) at a compact, a medium and a wide panel, metric and units switched:
//     `.g-value`, `.g-ytick` (3 per graph), `.g-unit` (1), `.g-hour`, `.g-small` never intersect each other, never intersect a
//     `[data-wind-arrow]`, non-`is-inside` value labels never intersect a `.g-bar`, and all lie inside the svg rect (1 px tolerance);
//     the y ticks sit left of the first plot mark (the gutter).
useBrowser({ args: GL_ARGS });

const PANEL = 'island-panel';
const viewportOf = (width, height) => ({ contextOptions: { viewport: { width, height } } });
const METRICS = [['Temperature', 'temp'], ['Precipitation', 'precip'], ['Wind', 'wind'], ['UV index', 'uv'], ['Humidity', 'hum'], ['Air quality', 'aqi'], ['Cloud cover', 'cloud']];
const SIZES = [['compact', 380, 600], ['medium', 560, 700], ['wide', 760, 900]];
const graph = (page) => page.locator('[aria-roledescription="interactive chart"]');
const metricTab = (page, name) => page.getByRole('tablist', { name: 'Graph metric' }).getByRole('tab', { name });

async function open(page, base, w, h, units) {
  await page.exposeFunction('__rustResize', (width, height) => page.setViewportSize({ width, height }));
  await page.goto(`${base}?cities=seattle,tokyo,london&tab=weather&units=${units}`);
  await page.waitForFunction(() => document.documentElement.dataset.ready === 'true');
  await page.getByTestId('weather-temp').waitFor();
  await page.setViewportSize({ width: w, height: h });
  await graph(page).waitFor({ timeout: 5000 });
  await page.waitForFunction(() => document.getAnimations().every((animation) => animation.playState !== 'running'));
}

/** Every label / mark rect of the current graph, in svg-relative CSS px, read in one pass. */
const measure = (page) => page.evaluate(() => {
  const svg = document.querySelector('[aria-roledescription="interactive chart"] svg');
  const s = svg.getBoundingClientRect();
  const rect = (node) => { const r = node.getBoundingClientRect(); return { left: r.left - s.left, right: r.right - s.left, top: r.top - s.top, bottom: r.bottom - s.top }; };
  const all = (selector) => [...svg.querySelectorAll(selector)];
  const label = (node, kind) => ({ kind, text: (node.textContent ?? '').trim(), inside: node.classList.contains('is-inside'), ...rect(node) });
  return {
    width: s.width, height: s.height,
    labels: [
      ...all('text.g-value').map((n) => label(n, 'value')), ...all('text.g-ytick').map((n) => label(n, 'ytick')),
      ...all('text.g-unit').map((n) => label(n, 'unit')), ...all('text.g-hour').map((n) => label(n, 'hour')), ...all('text.g-small').map((n) => label(n, 'small'))
    ],
    arrows: all('[data-wind-arrow]').map(rect),
    bars: all('rect.g-bar').map(rect),
    marks: [...all('rect.g-bar'), ...all('path.g-line'), ...all('circle.g-dot')].map(rect)
  };
});
const hit = (a, b) => a.left < b.right - 0.01 && b.left < a.right - 0.01 && a.top < b.bottom - 0.01 && b.top < a.bottom - 0.01;
const name = (l) => `${l.kind} "${l.text}"`;

function check(m, where) {
  const T = 1;
  assert.equal(m.labels.filter((l) => l.kind === 'ytick').length, 3, `${where}: three y ticks`);
  assert.equal(m.labels.filter((l) => l.kind === 'unit').length, 1, `${where}: one unit label`);
  for (const l of m.labels) {
    assert.ok(l.right > l.left && l.bottom > l.top, `${where}: ${name(l)} has a real box`);
    assert.ok(l.left >= -T && l.top >= -T && l.right <= m.width + T && l.bottom <= m.height + T,
      `${where}: ${name(l)} lies inside the svg (${JSON.stringify(l)} in ${m.width}x${m.height})`);
    assert.ok(!/NaN|undefined/.test(l.text), `${where}: ${name(l)} text`);
  }
  for (let i = 0; i < m.labels.length; i += 1) {
    for (let j = i + 1; j < m.labels.length; j += 1) assert.ok(!hit(m.labels[i], m.labels[j]), `${where}: ${name(m.labels[i])} collides with ${name(m.labels[j])}`);
  }
  for (const a of m.arrows) for (const l of m.labels) assert.ok(!hit(a, l), `${where}: wind arrow collides with ${name(l)}`);
  for (const l of m.labels) {
    if (l.inside) continue;
    for (const b of m.bars) assert.ok(!hit(l, b), `${where}: ${name(l)} collides with a bar`);
  }
  const gutter = Math.min(...m.marks.map((r) => r.left));
  for (const l of m.labels.filter((x) => x.kind === 'ytick' || x.kind === 'unit')) {
    assert.ok(l.right <= gutter + T, `${where}: ${name(l)} sits left of the first plot mark (${l.right} vs ${gutter})`);
  }
}

for (const [sizeName, w, h] of SIZES) {
  for (const units of ['metric', 'imperial']) {
    test(`graph labels do not collide on any metric: ${sizeName} panel ${w}x${h}, ${units}`, async () => {
      await withFixture(PANEL, `labels-${sizeName}-${units}`, viewportOf(w, h), async ({ page, base }) => {
        await open(page, base, w, h, units);
        for (const [label, id] of METRICS) {
          await metricTab(page, label).click();
          await page.waitForFunction((expected) => document.querySelector('[aria-roledescription="interactive chart"]')?.getAttribute('aria-label')?.startsWith(expected), label);
          const m = await measure(page);
          await graph(page).screenshot({ path: resultsPath('island-weather-graph-labels', `${sizeName}-${units}-${id}.png`) });
          check(m, `${label} @${sizeName}/${units}`);
          if (id === 'wind') assert.ok(m.arrows.length > 0, 'wind draws arrows');
          if (['uv', 'aqi', 'cloud'].includes(id)) assert.ok(m.labels.some((l) => l.kind === 'value'), `${label}: has value labels`);
        }
      });
    });
  }
}

// Width sweep: one page, the window resized between widths (like dragging the panel rail), every bar / line / wind metric checked.
const SWEEP_METRICS = [['Temperature', 'temp'], ['Precipitation', 'precip'], ['Wind', 'wind'], ['UV index', 'uv'], ['Air quality', 'aqi'], ['Cloud cover', 'cloud']];
const stableViewBox = (page) => page.evaluate(() => new Promise((resolve) => {
  const read = () => document.querySelector('[aria-roledescription="interactive chart"] svg')?.getAttribute('viewBox');
  let previous = null; let same = 0;
  const tick = () => { const now = read(); same = now === previous ? same + 1 : 0; previous = now; if (same >= 3) resolve(now); else requestAnimationFrame(tick); };
  tick();
}));
test('width sweep 380..800 step 40: labels never collide with each other, arrows or bars and stay inside the svg', async () => {
  await withFixture(PANEL, 'labels-sweep', viewportOf(380, 700), async ({ page, base }) => {
    await open(page, base, 380, 700, 'metric');
    for (let w = 380; w <= 800; w += 40) {
      await page.setViewportSize({ width: w, height: 700 });
      await stableViewBox(page);
      for (const [label, id] of SWEEP_METRICS) {
        await metricTab(page, label).click();
        await page.waitForFunction((expected) => document.querySelector('[aria-roledescription="interactive chart"]')?.getAttribute('aria-label')?.startsWith(expected), label);
        await stableViewBox(page);
        check(await measure(page), `${label} @${w}px sweep`);
        if (id === 'wind' && w === 800) await graph(page).screenshot({ path: resultsPath('island-weather-graph-labels', 'sweep-wind-800.png') });
      }
    }
  });
});

test('unit label follows metric and units', async () => {
  await withFixture(PANEL, 'unit-text', viewportOf(380, 600), async ({ page, base }) => {
    await open(page, base, 380, 600, 'imperial');
    const unit = async () => (await measure(page)).labels.find((l) => l.kind === 'unit')?.text;
    assert.equal(await unit(), '°F');
    await metricTab(page, 'Wind').click();
    await page.waitForFunction(() => document.querySelector('[aria-roledescription="interactive chart"]')?.getAttribute('aria-label')?.startsWith('Wind'));
    assert.equal(await unit(), 'mph');
    await metricTab(page, 'UV index').click();
    await page.waitForFunction(() => document.querySelector('[aria-roledescription="interactive chart"]')?.getAttribute('aria-label')?.startsWith('UV'));
    assert.equal(await unit(), 'UV');
  });
});

test('a keyboard or hover cursor does not break the layout (labels stay clear after moving the cursor to the last hour)', async () => {
  await withFixture(PANEL, 'cursor-end', viewportOf(380, 600), async ({ page, base }) => {
    await open(page, base, 380, 600, 'metric');
    await graph(page).focus();
    await page.keyboard.press('End');
    check(await measure(page), 'Temperature cursor at End');
  });
});
