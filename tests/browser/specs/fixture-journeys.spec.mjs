import assert from 'node:assert/strict';
import test from 'node:test';
import { useBrowser, withFixture } from '../support/harness.mjs';

// In-page acceptance journeys. These fixtures mount production surfaces against deterministic IPC substitutes and
// keep every assertion inside their main.ts journeys (checks throw on failure). The specs drive each journey in a
// real browser and require PASS, replacing the hand-started "click Run, read #result" procedures.
useBrowser();

const waitResult = (page, selector, timeout = 60_000) => page.waitForFunction(
  (sel) => { const text = document.querySelector(sel)?.textContent ?? ''; return text !== 'Running' && !text.startsWith('Ready') ? text : false; },
  selector, { timeout },
).then((handle) => handle.jsonValue());

for (const journey of ['git', 'editor', 'viewport', 'push']) {
  test(`stack-mouse ${journey} journey passes`, async () => {
    await withFixture('stack-mouse', journey, {}, async ({ page, base }) => {
      await page.goto(base);
      await page.waitForFunction('window.stackMouse && typeof window.stackMouse.run === "function"', undefined, { timeout: 30_000 });
      const result = await page.evaluate((name) => window.stackMouse.run(name), journey);
      assert.equal(result.passed, true, `${journey}: ${result.error}`);
    });
  });
}

for (const [fixture, buttons] of [
  ['stack-git-refresh', [['#run', '#result'], ['#review-run', '#review-result']]],
  ['stack-external-refresh', [['#run', '#result'], ['#run-review', '#review-result']]],
]) {
  for (const [button, output] of buttons) {
    test(`${fixture} journey ${button} passes`, async () => {
      await withFixture(fixture, button.replace('#', ''), {}, async ({ page, base }) => {
        await page.goto(base);
        await page.locator(button).click();
        const text = await waitResult(page, output);
        assert.equal(text, 'PASS', `${fixture} ${button}: ${text}`);
      });
    });
  }
}

test('task-preview-inset matrix has zero failed assertions', async () => {
  await withFixture('task-preview-inset', 'matrix', {}, async ({ page, base }) => {
    await page.goto(base);
    await page.waitForFunction('window.previewReady === true', undefined, { timeout: 30_000 });
    const result = await page.evaluate('window.previewFixture.run().then((r) => ({ failures: r.failures, scenarios: r.evidence.length }))');
    assert.deepEqual(result.failures, []);
    assert.ok(result.scenarios > 0);
  });
});
