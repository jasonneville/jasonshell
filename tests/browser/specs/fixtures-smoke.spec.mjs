import assert from 'node:assert/strict';
import test from 'node:test';
import { useBrowser, withFixture } from '../support/harness.mjs';

// Every browser fixture must still load and mount its production surfaces without uncaught exceptions or
// failed module requests. This keeps fixtures that have no dedicated spec (yet) from silently rotting.
useBrowser();

const fixtures = [
  { name: 'close-parity', path: 'index.html?panel=calendar&theme=dark' },
  { name: 'custom-themes', path: '?surface=settings' },
  { name: 'forced-colors-focus', path: '' },
  { name: 'graceful-exit', path: '?surface=control' },
  { name: 'quick-command-notifications', path: '' },
  { name: 'settings-overhaul', path: '' },
  { name: 'stack-drag', path: '' },
  { name: 'stack-external-refresh', path: '' },
  { name: 'stack-git-refresh', path: '' },
  { name: 'stack-mouse', path: '' },
  { name: 'stack-open-with', path: '' },
  { name: 'system-info', path: '' },
  { name: 'task-gallery', path: '' },
  { name: 'task-preview-inset', path: '' },
  { name: 'ui-audit', path: 'index.html?surface=calendar-panel' },
  { name: 'ui-audit-panels', path: '?surface=audio-panel&theme=dark' },
];

for (const { name, path } of fixtures) {
  test(`fixture ${name} loads without page errors or failed module requests`, async () => {
    await withFixture(name, 'smoke', {}, async ({ page, base }) => {
      const failedRequests = [];
      page.on('requestfailed', (request) => failedRequests.push(`${request.url()} ${request.failure()?.errorText}`));
      page.on('response', (response) => { if (response.status() >= 400) failedRequests.push(`${response.status()} ${response.url()}`); });
      const response = await page.goto(`${base}${path}`, { waitUntil: 'load' });
      assert.ok(response?.ok(), `${name}: fixture page did not load (${response?.status()})`);
      await page.waitForFunction("document.body && document.body.children.length > 0", undefined, { timeout: 15_000 });
      await page.waitForTimeout(400);
      assert.deepEqual(failedRequests.filter((entry) => !/favicon/.test(entry)), [], `${name}: failed requests`);
    });
  });
}
