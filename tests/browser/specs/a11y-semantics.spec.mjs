import assert from 'node:assert/strict';
import test from 'node:test';
import { useBrowser, withFixture } from '../support/harness.mjs';

// Lane A accessibility journeys against the real Chromium accessibility tree (Playwright ariaSnapshot/getByRole):
//  VIS-15 calendar grid, VIS-16 sortable column headers, VIS-24 Stack details grid rows.
useBrowser();

const longDate = (date) => new Intl.DateTimeFormat('en-US', { weekday: 'long', month: 'long', day: 'numeric', year: 'numeric' }).format(date);

test('calendar: grid exposes rows and gridcells, full-date day names, aria-current today, selection, glyph nav names', async () => {
  await withFixture('a11y-semantics', 'calendar-grid', { contextOptions: { locale: 'en-US' } }, async ({ page, base }) => {
    await page.goto(`${base}index.html`);
    await page.waitForFunction("document.documentElement.dataset.ready === 'true'");
    const grid = page.getByRole('grid');
    await grid.waitFor();
    assert.ok((await grid.getByRole('row').count()) >= 5, 'grid must expose header + week rows');
    assert.ok((await grid.getByRole('gridcell').count()) >= 28, 'grid must expose gridcells');
    assert.equal(await grid.getByRole('columnheader').count(), 7);
    // Nested button must live inside a gridcell in the real accessibility tree.
    const snapshot = await grid.ariaSnapshot();
    assert.match(snapshot, /- row/, snapshot);
    assert.match(snapshot, /- gridcell/, snapshot);
    assert.match(snapshot, /- columnheader/, snapshot);
    const today = new Date();
    const todayButton = grid.getByRole('button', { name: longDate(today) });
    assert.equal(await todayButton.count(), 1, `a button named "${longDate(today)}" must exist`);
    assert.equal(await grid.locator('[aria-current="date"]').count(), 1);
    const selected = await page.evaluate(() => {
      const cell = document.querySelector('[aria-current="date"]');
      const scope = cell?.closest('[role="gridcell"]') ?? cell;
      return scope?.getAttribute('aria-selected') === 'true' || cell?.getAttribute('aria-pressed') === 'true' || cell?.getAttribute('aria-selected') === 'true';
    });
    assert.equal(selected, true, 'today starts selected');
    // Keyboard: Tab to a day and activate with Enter/Space moves selection.
    const next = new Date(today.getFullYear(), today.getMonth(), 1);
    next.setDate(today.getDate() === 1 ? 2 : 1);
    const target = grid.getByRole('button', { name: longDate(next) });
    await target.focus();
    await page.keyboard.press('Enter');
    const targetSelected = await target.evaluate((button) => (button.closest('[role="gridcell"]') ?? button).getAttribute('aria-selected') === 'true' || button.getAttribute('aria-pressed') === 'true');
    assert.equal(targetSelected, true, 'Enter on a day selects it');
    for (const name of ['Previous year', 'Previous month', 'Next month', 'Next year']) assert.equal(await page.getByRole('button', { name }).count(), 1, name);
    await page.getByRole('button', { name: 'Next month' }).click();
    assert.ok((await grid.getAttribute('aria-label')).length > 0);
  });
});

test('stack details: no button rows, valid grid ownership, aria-selected rows, sort header button, keyboard works', async () => {
  await withFixture('stack-drag', 'a11y-grid', { contextOptions: { viewport: { width: 900, height: 650 } } }, async ({ page, base }) => {
    await page.goto(base);
    await page.waitForSelector('[data-stack-entry-path$="beta.txt"]');
    const grid = page.getByRole('grid', { name: 'Folder details' });
    assert.equal(await page.locator('button[role="row"]').count(), 0, 'rows must not be <button role=row>');
    const structure = await page.evaluate(() => [...document.querySelectorAll('[role="row"][data-stack-entry-path]')].map((row) => ({ tag: row.tagName, cells: [...row.children].map((c) => c.getAttribute('role')).join(',') })));
    assert.ok(structure.length >= 3);
    for (const row of structure) {
      assert.notEqual(row.tag, 'BUTTON');
      assert.equal(row.cells, 'gridcell,gridcell,gridcell,gridcell');
    }
    const snapshot = await grid.ariaSnapshot();
    assert.match(snapshot, /- row/, snapshot);
    assert.match(snapshot, /- gridcell/, snapshot);
    // Header: columnheader wrapper with aria-sort wrapping a real button.
    const nameHeader = grid.getByRole('columnheader', { name: /Name/ });
    assert.equal(await nameHeader.evaluate((el) => el.tagName !== 'BUTTON' && !el.closest('button')), true);
    assert.equal(await nameHeader.getAttribute('aria-sort'), 'ascending');
    const sizeHeader = grid.getByRole('columnheader', { name: /Size/ });
    assert.equal(await sizeHeader.getAttribute('aria-sort'), 'none');
    const sizeButton = sizeHeader.getByRole('button');
    assert.equal(await sizeButton.count(), 1);
    await sizeButton.focus();
    await page.keyboard.press('Enter');
    await page.waitForFunction(() => document.querySelector('[role="columnheader"][aria-sort="ascending"]')?.textContent?.includes('Size'));
    assert.equal(await nameHeader.getAttribute('aria-sort'), 'none');
    // Selection: click -> aria-selected row; arrow keys move it.
    const alpha = page.locator('[data-stack-entry-path$="alpha.txt"]');
    await alpha.click();
    assert.equal(await alpha.getAttribute('aria-selected'), 'true');
    assert.equal(await grid.getByRole('row', { selected: true }).count(), 1);
    const before = await page.evaluate(() => document.querySelector('[role="row"][aria-selected="true"]')?.getAttribute('data-stack-entry-path'));
    await page.keyboard.press('ArrowDown');
    await page.waitForFunction((prior) => document.querySelector('[role="row"][aria-selected="true"]')?.getAttribute('data-stack-entry-path') !== prior, before);
    assert.equal(await grid.getByRole('row', { selected: true }).count(), 1);
  });
});

// Review follow-ups (Stack grid keyboard model), real Tab/arrow/Enter keys in Chromium.
const focusTarget = `(() => { const grid = document.querySelector('[role="grid"][aria-label="Folder details"]'); const id = grid.getAttribute('aria-activedescendant');
  const el = document.activeElement === grid && id ? document.getElementById(id) : document.activeElement; return el?.getAttribute('data-stack-entry-path') ?? null; })()`;

test('stack grid: exactly one body tab stop, Tab leaves the grid, and focus follows ArrowDown / type-to-select', async () => {
  await withFixture('stack-drag', 'a11y-single-tab-stop', { contextOptions: { viewport: { width: 900, height: 650 } } }, async ({ page, base }) => {
    await page.goto(base);
    await page.waitForSelector('[data-stack-entry-path$="beta.txt"]');
    await page.locator('input[aria-label="Search current folder"]').focus();
    const inGridBody = `(() => { const el = document.activeElement; const grid = document.querySelector('[role="grid"][aria-label="Folder details"]'); return !!el && grid.contains(el) && !el.closest('[role="columnheader"]') || el === grid; })()`;
    let bodyStops = 0; let entered = false; let left = false;
    for (let i = 0; i < 20 && !left; i++) {
      await page.keyboard.press('Tab');
      const inside = await page.evaluate(`(() => { const g = document.querySelector('[role="grid"][aria-label="Folder details"]'); return g.contains(document.activeElement); })()`);
      if (inside) { entered = true; if (await page.evaluate(inGridBody)) bodyStops++; } else if (entered) left = true;
    }
    assert.equal(left, true, 'Tab must eventually leave the grid');
    assert.equal(bodyStops, 1, `grid body must be exactly one Tab stop, saw ${bodyStops}`);
    // Focus follows selection.
    await page.locator('[data-stack-entry-path$="alpha.txt"]').click();
    const before = await page.evaluate(focusTarget);
    await page.keyboard.press('ArrowDown');
    await page.waitForFunction((prior) => document.querySelector('[role="row"][aria-selected="true"]')?.getAttribute('data-stack-entry-path') !== prior, before);
    const selectedPath = await page.evaluate(`document.querySelector('[role="row"][aria-selected="true"]').getAttribute('data-stack-entry-path')`);
    assert.equal(await page.evaluate(focusTarget), selectedPath, 'focus/activedescendant must be on the newly selected row');
    await page.keyboard.press('b');
    await page.waitForFunction(() => document.querySelector('[role="row"][aria-selected="true"]')?.getAttribute('data-stack-entry-path')?.endsWith('beta.txt'));
    assert.match(await page.evaluate(focusTarget), /beta\.txt$/, 'focus follows type-to-select');
  });
});

test('stack grid: Enter and Space on a sort-header button sort and never activate the selected folder', async () => {
  await withFixture('stack-drag', 'a11y-header-keys', { contextOptions: { viewport: { width: 900, height: 650 } } }, async ({ page, base }) => {
    await page.goto(base);
    await page.waitForSelector('[data-stack-entry-path$="Dest"]');
    await page.locator('[data-stack-entry-path$="Dest"]').click();
    const reads = () => page.evaluate(`fixture.ledger.filter((e) => e.command === 'read_stack_folder').length`);
    const readsBefore = await reads();
    const grid = page.getByRole('grid', { name: 'Folder details' });
    const sizeHeader = grid.getByRole('columnheader', { name: /Size/ });
    await sizeHeader.getByRole('button').focus();
    await page.keyboard.press('Enter');
    await page.waitForFunction(() => document.querySelector('[role="columnheader"][aria-sort="ascending"]')?.textContent?.includes('Size'));
    await sizeHeader.getByRole('button').focus();
    await page.keyboard.press('Space');
    await page.waitForFunction(() => document.querySelector('[role="columnheader"][aria-sort="descending"]')?.textContent?.includes('Size'));
    assert.equal(await reads(), readsBefore, 'no folder navigation from header keys');
    assert.equal(await page.locator('[data-stack-entry-path$="alpha.txt"]').count(), 1, 'still in the original folder');
  });
});
