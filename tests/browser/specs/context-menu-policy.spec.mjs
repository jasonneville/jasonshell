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

// Stack editor Preview: selected text in the markdown preview region keeps the native Copy menu.
test('markdown preview text is user-selectable', async () => {
  await withFixture('context-menu-policy', 'preview-select', {}, async ({ page, base }) => {
    await page.goto(base);
    await page.waitForFunction("document.documentElement.dataset.ready === 'true'");
    const styles = await page.evaluate(() => {
      const p = document.querySelector('.markdown-preview p');
      const h = document.querySelector('.markdown-preview h1');
      const outside = document.querySelector('#outside');
      const read = (el) => getComputedStyle(el).userSelect || getComputedStyle(el).webkitUserSelect;
      return { p: read(p), h: read(h), outside: read(outside) };
    });
    assert.equal(styles.p, 'text');
    assert.equal(styles.h, 'text');
    assert.equal(styles.outside, 'none', 'rest of the app stays unselectable');
  });
});

test('right-click on a real selection in markdown preview keeps native menu; without one it is suppressed', async () => {
  await withFixture('context-menu-policy', 'preview-ctx', {}, async ({ page, base }) => {
    await page.goto(base);
    await page.waitForFunction("document.documentElement.dataset.ready === 'true'");
    const para = page.locator('.markdown-preview p').first();
    // No selection: suppressed (WebView2 would otherwise show Back/Refresh/Print).
    await page.evaluate('window.getSelection().removeAllRanges()');
    await para.click({ button: 'right' });
    assert.equal(await page.evaluate("window.__ctxLog.P"), true, 'no selection must stay suppressed');
    // Real selection via triple-click selects the paragraph; right-click on it.
    await para.click({ clickCount: 3 });
    assert.match(await page.evaluate('window.getSelection().toString()'), /First paragraph words here/);
    await para.click({ button: 'right' });
    assert.equal(await page.evaluate("window.__ctxLog.P"), false, 'selection in preview keeps native Copy menu');
  });
});

test('selection outside the preview does not unlock the native menu inside it', async () => {
  await withFixture('context-menu-policy', 'preview-foreign-selection', {}, async ({ page, base }) => {
    await page.goto(base);
    await page.waitForFunction("document.documentElement.dataset.ready === 'true'");
    await page.evaluate(() => {
      const t = document.querySelector('#outside').firstChild;
      window.getSelection().setBaseAndExtent(t, 0, t, 7);
    });
    await page.locator('.markdown-preview p').first().click({ button: 'right' });
    assert.equal(await page.evaluate('window.__ctxLog.P'), true);
  });
});
