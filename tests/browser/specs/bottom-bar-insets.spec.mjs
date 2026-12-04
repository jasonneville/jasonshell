import assert from 'node:assert/strict';
import test from 'node:test';
import { useBrowser, withFixture } from '../support/harness.mjs';

// Production BottomBar.css/app.css geometry on test-owned static markup: native height preserved, insets, connected
// state, motion and focus. Converted from the agent-browser runner; all assertions live in checks.js and are required.
useBrowser();

test('bottom bar insets, motion and focus checks all pass (dark, then light + reduced motion)', async () => {
  await withFixture('bottom-bar-insets', 'insets', { contextOptions: { colorScheme: 'dark' } }, async ({ page, base }) => {
    await page.goto(`${base}index.html`);
    await page.waitForFunction('typeof window.checkBottomBarInsets === "function"');
    const report = await page.evaluate('window.checkBottomBarInsets()');
    await page.emulateMedia({ colorScheme: 'light', reducedMotion: 'reduce' });
    // Let the media-query switch finish its CSS transitions (width of the busy cue) before measuring.
    await page.waitForFunction('document.getAnimations({ subtree: true }).every((animation) => animation.playState === "finished" || animation.playState === "idle")');
    // Four tab stops remain (Quick Launch, active tile, capsule, attention tile): the Process Manager launcher moved to the top bar.
    for (let index = 0; index < 4; index++) {
      await page.keyboard.press('Tab');
      const next = await page.evaluate('window.checkBottomBarMotionAndFocus()');
      report.total += next.total;
      report.failed.push(...next.failed);
      report.results.push(...next.results);
    }
    assert.ok(Array.isArray(report.failed), 'results present');
    assert.ok(report.total > 0, 'checks ran');
    assert.deepEqual(report.failed, []);
  });
});

test('bar text renders at 11px and hovering a tile changes its fill without an outline', async () => {
  await withFixture('bottom-bar-insets', 'text-and-hover', { contextOptions: { reducedMotion: 'reduce' } }, async ({ page, base }) => {
    await page.goto(`${base}index.html`);
    for (const selector of ['.task-button-active', '.task-capsule', '.task-count', '.quick-launch-button', '.taskbar-overflow-status']) {
      assert.equal(await page.$eval(selector, (el) => getComputedStyle(el).fontSize), '11px', selector);
    }
    const chrome = (selector) => page.$eval(selector, async (el) => {
      await Promise.all(el.getAnimations().map((animation) => animation.finished));
      const style = getComputedStyle(el);
      return { border: style.borderLeftColor, shadow: style.boxShadow, fill: style.backgroundColor };
    });
    // The disabled neighbour never takes hover, so it is the neutral border reference.
    const { border: neutral } = await chrome('.task-button:disabled');
    for (const selector of ['.task-button-active', '.task-capsule']) {
      await page.mouse.move(0, 200);
      const rest = await chrome(selector);
      await page.hover(selector);
      const hovered = await chrome(selector);
      assert.equal(rest.border, neutral, `${selector} resting border`);
      assert.equal(hovered.border, neutral, `${selector} hovered border`);
      assert.equal(hovered.shadow, rest.shadow, `${selector} hover adds no ring`);
      assert.notEqual(hovered.fill, rest.fill, `${selector} hover changes the fill`);
    }
    await page.hover('.task-button-active');
    const { fill: activeHover } = await chrome('.task-button-active');
    await page.hover('.task-capsule');
    assert.notEqual(activeHover, (await chrome('.task-capsule')).fill, 'hovered active tile keeps its accent fill');
  });
});

test('forced colours: hovered tiles use the Highlight fill with readable text', async () => {
  await withFixture('bottom-bar-insets', 'forced-hover', { contextOptions: { forcedColors: 'active', reducedMotion: 'reduce' } }, async ({ page, base }) => {
    await page.goto(`${base}index.html`);
    const paint = (selector) => page.$eval(selector, async (el) => {
      await Promise.all(el.getAnimations().map((animation) => animation.finished));
      const label = el.querySelector('.task-label');
      return { fill: getComputedStyle(el).backgroundColor, text: getComputedStyle(label).color };
    });
    // The fixture's active tile has no aria-current; production sets it, and app.css keys Highlight on it.
    await page.$eval('.task-button-active', (el) => el.setAttribute('aria-current', 'true'));
    const resting = await paint('.task-button-active');
    for (const selector of ['.task-button-active', '.task-capsule']) {
      await page.hover(selector);
      const hovered = await paint(selector);
      assert.equal(hovered.fill, resting.fill, `${selector} hover fill is Highlight`);
      assert.equal(hovered.text, resting.text, `${selector} hover text is HighlightText`);
      assert.notEqual(hovered.fill, hovered.text, `${selector} text stays readable`);
    }
    assert.equal(await page.$eval('.task-capsule', (el) => getComputedStyle(el.querySelector('.task-count')).color), resting.text, 'count follows the hovered text colour');
  });
});
