import assert from 'node:assert/strict';
import test from 'node:test';
import { useBrowser, withFixture } from '../support/harness.mjs';

// Renderer journey in tests/browser/quick-command-notifications/main.ts (mocked IPC, no Tauri/Windows shell).
// VIS-20b matrix: base-dark + base-light, with and without prefers-reduced-motion.
useBrowser();

for (const theme of ['base-dark', 'base-light']) {
  for (const motion of ['no-preference', 'reduce']) {
    test(`notification journey ${theme}/${motion}: hit target, live region, solid icon, pause/resume`, async () => {
      const label = `${theme}/${motion}`;
      await withFixture('quick-command-notifications', label, { contextOptions: { reducedMotion: motion, viewport: { width: 1100, height: 1000 } } }, async ({ page, base }) => {
        await page.goto(`${base}?theme=${theme}`);
        await page.waitForFunction("typeof window.runJourney === 'function'", undefined, { timeout: 15000 });
        await page.evaluate('window.runJourney()');

        // Real pointer hover pauses; real pointer leave resumes (idempotent, one pause/resume pair).
        const probe = await page.evaluate('window.beginHover()');
        assert.equal(probe.reducedMotion, motion === 'reduce');
        const actionsBefore = (await page.evaluate('window.hoverStatus()')).actions.length;
        await page.mouse.move(probe.over.x, probe.over.y);
        await page.mouse.move(probe.over.x + 2, probe.over.y);
        await page.waitForFunction('window.hoverStatus().paused', undefined, { timeout: 5000 });
        const hovering = await page.evaluate('window.hoverStatus()');
        assert.deepEqual(hovering.actions.slice(actionsBefore), ['pause'], `${label} hover must send exactly one pause`);
        if (motion === 'no-preference') assert.equal(hovering.ring, 'paused', `${label} ring must pause on hover`);
        else assert.equal(hovering.ring, null, `${label} reduced motion has no ring animation`);
        await page.mouse.move(probe.away.x, probe.away.y);
        await page.waitForFunction('!window.hoverStatus().paused', undefined, { timeout: 5000 });
        const left = await page.evaluate('window.hoverStatus()');
        assert.deepEqual(left.actions.slice(actionsBefore), ['pause', 'resume'], `${label} leave must send exactly one resume`);
        if (motion === 'no-preference') assert.equal(left.ring, 'running', `${label} ring must resume`);
        await page.evaluate('window.endHover()');
      });
    });
  }
}
