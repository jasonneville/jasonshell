import assert from 'node:assert/strict';
import test from 'node:test';
import { useBrowser, withFixture } from '../support/harness.mjs';

// FE-53 journey: a real right-click in Chromium. Editable text targets keep the native edit menu
// (event not default-prevented); buttons, rows, non-text inputs stay suppressed; a component that
// prevents default itself stays prevented.
useBrowser();

const allowed = ['text', 'search', 'area', 'readonly', 'editable', 'plain'];
const suppressed = ['button', 'checkbox', 'range', 'row', 'own'];

test('right-click keeps native menu only in editable text targets', async () => {
  await withFixture('context-menu-policy', 'right-click', {}, async ({ page, base }) => {
    await page.goto(base);
    await page.waitForFunction("document.documentElement.dataset.ready === 'true'");
    for (const id of [...allowed, ...suppressed]) await page.click(`#${id}`, { button: 'right' });
    const log = await page.evaluate('window.__ctxLog');
    for (const id of allowed) assert.equal(log[id], false, `#${id} native context menu must NOT be prevented`);
    for (const id of suppressed) assert.equal(log[id], true, `#${id} context menu must stay prevented`);
  });
});

test('right-click on selected text in an input does not prevent the native copy menu', async () => {
  await withFixture('context-menu-policy', 'selection', {}, async ({ page, base }) => {
    await page.goto(base);
    await page.waitForFunction("document.documentElement.dataset.ready === 'true'");
    await page.fill('#text', 'hello world');
    await page.locator('#text').selectText();
    await page.click('#text', { button: 'right' });
    assert.equal(await page.evaluate('window.__ctxLog.text'), false);
  });
});
