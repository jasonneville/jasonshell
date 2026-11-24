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
    for (let index = 0; index < 5; index++) {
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
