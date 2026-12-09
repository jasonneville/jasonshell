import assert from 'node:assert/strict';
import test from 'node:test';
import { useBrowser, withFixture } from '../support/harness.mjs';

// Island panel header: the title group (tab icon + name + weather peek temp, the whole <h2>) must sit centred over the
// tab-switcher dots row below it and over the carousel content box, on every tab and layout tier. Offsets are in CSS px.
// Regression note: the outer grid tracks of `.island-carousel-header` were once unequal (grab dots vs the state chip), which
// offset the title 16-22px left of the tab row.
useBrowser();

const PANEL = 'island-panel';
const TOLERANCE = 2;
const SIZES = [
  { w: 380, h: 600, tier: 'compact' },
  { w: 560, h: 700, tier: 'medium' },
  { w: 800, h: 700, tier: 'wide' }
];

const centres = (page) => page.evaluate(() => {
  const mid = (rect) => rect.left + rect.width / 2;
  const title = document.querySelector('.island-carousel-title').getBoundingClientRect();
  const dots = [...document.querySelectorAll('.island-carousel-dots [role="tab"]')].map((el) => el.getBoundingClientRect());
  const left = Math.min(...dots.map((r) => r.left));
  const right = Math.max(...dots.map((r) => r.right));
  const box = document.querySelector('.island-carousel').getBoundingClientRect();
  const style = getComputedStyle(document.querySelector('.island-carousel'));
  const content = { left: box.left + parseFloat(style.paddingLeft), width: box.width - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight) };
  return { title: mid(title), dots: (left + right) / 2, content: mid(content), titleText: document.querySelector('.island-carousel-title').textContent.trim() };
});

for (const { w, h, tier } of SIZES) {
  for (const tab of ['weather', 'media']) {
    test(`header: the ${tab} title group is centred over the tab row and the content box (${w}px ${tier})`, async () => {
      await withFixture(PANEL, `header-centre-${tab}-${w}`, { contextOptions: { viewport: { width: w, height: h } } }, async ({ page, base }) => {
        await page.exposeFunction('__rustResize', (width, height) => page.setViewportSize({ width, height }));
        await page.goto(`${base}?cities=seattle,tokyo,london&tab=${tab}`);
        await page.waitForFunction(() => document.documentElement.dataset.ready === 'true');
        await page.setViewportSize({ width: w, height: h });
        await page.waitForFunction((expected) => document.getElementById('island-panel')?.dataset.panelTier === expected, tier);
        if (tab === 'weather') await page.getByTestId('weather-temp').waitFor();
        await page.waitForFunction((name) => document.querySelector(`.island-carousel-dots [role="tab"][aria-selected="true"]`)?.getAttribute('aria-label')?.includes(name), tab === 'weather' ? 'Weather' : 'Media');
        assert.ok(await page.locator('.island-carousel-title').textContent());
        const m = await centres(page);
        const vsDots = m.title - m.dots;
        const vsContent = m.title - m.content;
        assert.ok(Math.abs(vsDots) <= TOLERANCE, `title "${m.titleText}" centre is ${vsDots.toFixed(1)}px from the tab row centre (title ${m.title.toFixed(1)}, tabs ${m.dots.toFixed(1)})`);
        assert.ok(Math.abs(vsContent) <= TOLERANCE, `title centre is ${vsContent.toFixed(1)}px from the content centre (title ${m.title.toFixed(1)}, content ${m.content.toFixed(1)})`);
        assert.equal(await page.locator('.chip.state').count(), 0, 'no state chip in the island header (default)');
      });
    });
  }
}

test('header: no state chip after moving or resizing, or when a remembered placement is adjusted', async () => {
  await withFixture(PANEL, 'header-no-chip', { contextOptions: { viewport: { width: 560, height: 700 } } }, async ({ page, base }) => {
    await page.exposeFunction('__rustResize', (width, height) => page.setViewportSize({ width, height }));
    await page.goto(`${base}?cities=seattle,tokyo,london&tab=weather`);
    await page.waitForFunction(() => document.documentElement.dataset.ready === 'true');
    await page.evaluate(() => window.fixture.seedSaved({ width: 600, height: 700, centerX: 1800 }));
    await page.evaluate(() => window.fixture.setWorkArea(0, 1400));
    await page.evaluate(() => window.fixture.reopen());
    await page.waitForFunction(() => window.fixture.saved() !== undefined);
    await page.evaluate(() => new Promise((resolve) => setTimeout(resolve, 300)));
    assert.equal(await page.locator('.chip.state').count(), 0, 'adjusted: no chip');
    const header = page.getByTestId('island-carousel-header');
    const box = await header.boundingBox();
    await page.mouse.move(box.x + box.width / 2, box.y + 10);
    await page.mouse.down();
    await page.mouse.move(box.x + box.width / 2 - 120, box.y + 10, { steps: 8 });
    await page.mouse.up();
    await page.evaluate(() => new Promise((resolve) => setTimeout(resolve, 300)));
    assert.equal(await page.locator('.chip.state').count(), 0, 'moved and saved: no chip');
    const m = await centres(page);
    assert.ok(Math.abs(m.title - m.dots) <= TOLERANCE, `title ${(m.title - m.dots).toFixed(1)}px off the tab row after a move`);
  });
});
