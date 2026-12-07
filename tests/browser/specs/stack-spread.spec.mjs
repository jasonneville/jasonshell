import test from 'node:test';
import assert from 'node:assert/strict';
import { useBrowser, withFixture } from '../support/harness.mjs';

// Stack Browser Spread view: real keyboard + pointer journey in Chromium (real layout, column-major flow,
// column virtualization, marquee, live filter). Fixture: tests/browser/stack-spread (41 entries: 3 folders + 38 files;
// `?count=N` overrides the file count). Hook contract is documented in tests/components/stack-spread-view.test.ts.
useBrowser();

const options = { contextOptions: { viewport: { width: 1400, height: 900 } } };
const CELL = '.stack-spread-cell[data-stack-entry-path]';

async function boot({ page, base }, query = '') {
  await page.goto(`${base}${query}`);
  await page.waitForFunction(() => window.fixture && document.querySelector('[data-stack-entry-path]'));
  return {
    cells: () => page.$$eval(CELL, (nodes) => nodes.map((n) => n.dataset.stackEntryPath.split('\\').pop())),
    selected: () => page.$$eval(`${CELL}[aria-selected="true"]`, (nodes) => nodes.map((n) => n.dataset.stackEntryPath.split('\\').pop())),
    pressed: () => page.$$eval('[role="group"][aria-label="Folder view"] button[aria-pressed="true"]', (nodes) => nodes.map((n) => n.getAttribute('aria-label') ?? n.textContent.trim())),
    cell: (name) => page.locator(`${CELL}[data-stack-entry-path$="\\\\${name}"]`),
    search: () => page.getByRole('textbox', { name: 'Search current folder' }),
    path: () => page.getByRole('textbox', { name: 'Current folder path' }).inputValue(),
    rowsPerColumn: () => page.getByRole('grid', { name: 'Folder items' }).getAttribute('aria-rowcount').then(Number),
  };
}

test('stack spread: Auto opens a small folder as Spread with a column-major flow and no hint legend', async () => {
  await withFixture('stack-spread', 'auto-default', options, async (fixture) => {
    const ui = await boot(fixture);
    const { page } = fixture;
    assert.equal(await page.getByRole('grid', { name: 'Folder items' }).count(), 1);
    assert.equal(await page.getByRole('grid', { name: 'Folder details' }).count(), 0);
    assert.deepEqual(await ui.pressed(), ['Auto view']);
    const names = await ui.cells();
    assert.equal(names.length, 41);
    // geometry: cell i is at (row i % rows, column floor(i / rows)); tops repeat, lefts step per column
    const rows = await ui.rowsPerColumn();
    assert.ok(rows >= 5 && rows < 41, `rows per column ${rows}`);
    const boxes = await page.$$eval(CELL, (nodes) => nodes.map((n) => { const r = n.getBoundingClientRect(); return [Math.round(r.left), Math.round(r.top)]; }));
    for (let i = 1; i < boxes.length; i++) {
      if (i % rows === 0) { assert.ok(boxes[i][0] > boxes[i - 1][0], `column break at ${i}`); assert.equal(boxes[i][1], boxes[0][1]); }
      else { assert.equal(boxes[i][0], boxes[i - 1][0]); assert.ok(boxes[i][1] > boxes[i - 1][1]); }
    }
    // >= 24px target size for the view toggle and cells; no legend text
    for (const label of ['Auto view', 'Spread view', 'Details view']) {
      const box = await page.getByRole('button', { name: label }).boundingBox();
      assert.ok(box.width >= 24 && box.height >= 24, `${label} target ${box.width}x${box.height}`);
    }
    assert.ok((await page.$eval(CELL, (n) => n.getBoundingClientRect().height)) >= 24);
    const text = await page.evaluate(() => document.body.innerText);
    for (const forbidden of ['jump a column', 'refines the filter', 'next/previous match']) assert.ok(!text.includes(forbidden), forbidden);
    // folders are visually distinct from files (computed style differs) and the inspector is present
    const [folderBg, fileBg] = await Promise.all(['Archive', 'report-0001.md'].map((n) => ui.cell(n).evaluate((el) => getComputedStyle(el).backgroundColor + '|' + getComputedStyle(el).fontWeight)));
    assert.notEqual(folderBg, fileBg);
    assert.equal(await page.locator('.stack-spread-inspector').count(), 1);
  });
});

test('stack spread: keyboard journey - arrows, column jumps, Home/End, Page keys, Shift range, focus follows', async () => {
  await withFixture('stack-spread', 'keyboard', options, async (fixture) => {
    const ui = await boot(fixture);
    const { page } = fixture;
    const names = await ui.cells();
    const rows = await ui.rowsPerColumn();
    await ui.cell(names[0]).click();
    assert.deepEqual(await ui.selected(), [names[0]]);
    await page.keyboard.press('ArrowDown');
    assert.deepEqual(await ui.selected(), [names[1]]);
    await page.keyboard.press('ArrowRight');
    assert.deepEqual(await ui.selected(), [names[1 + rows]]);
    assert.equal(await page.evaluate(() => document.activeElement?.getAttribute('data-stack-entry-path')?.split('\\').pop()), names[1 + rows]);
    await page.keyboard.press('ArrowLeft');
    assert.deepEqual(await ui.selected(), [names[1]]);
    await page.keyboard.press('PageDown');
    assert.deepEqual(await ui.selected(), [names[1 + rows]]);
    await page.keyboard.press('PageUp');
    assert.deepEqual(await ui.selected(), [names[1]]);
    await page.keyboard.press('End');
    assert.deepEqual(await ui.selected(), [names.at(-1)]);
    await page.keyboard.press('Home');
    assert.deepEqual(await ui.selected(), [names[0]]);
    await page.keyboard.press('Shift+ArrowRight');
    assert.deepEqual((await ui.selected()).sort(), names.slice(0, rows + 1).sort());
    // exactly one tab stop in the grid
    const stops = await page.evaluate(() => [...document.querySelectorAll('.stack-spread-cell')].filter((c) => c.tabIndex >= 0).length);
    assert.equal(stops, 1);
  });
});

test('stack spread: typing filters live, highlights, counts; Backspace/Escape edit then clear; Enter opens the lead', async () => {
  await withFixture('stack-spread', 'live-filter', options, async (fixture) => {
    const ui = await boot(fixture);
    const { page } = fixture;
    const names = await ui.cells();
    await ui.cell('report-0003.md').click();
    await page.keyboard.type('notes');
    assert.equal(await ui.search().inputValue(), 'notes');
    const expected = names.filter((n) => n.toLowerCase().includes('notes'));
    assert.deepEqual(await ui.cells(), expected);
    assert.ok(expected.length > 1);
    assert.deepEqual(await ui.selected(), [expected[0]]); // old lead filtered out -> first match
    assert.deepEqual(await page.$$eval(`${CELL} mark`, (marks) => [...new Set(marks.map((m) => m.textContent.toLowerCase()))]), ['notes']);
    assert.match(await page.locator('[role="status"]').allInnerTexts().then((t) => t.join(' ')), new RegExp(`${expected.length} of 41 items`));
    assert.equal(await page.evaluate(() => document.activeElement?.closest('[role="grid"]')?.getAttribute('aria-label')), 'Folder items');
    await page.keyboard.press('Backspace');
    assert.equal(await ui.search().inputValue(), 'note');
    assert.equal(await ui.path(), 'C:\\fixture');
    await page.keyboard.press('Escape');
    assert.equal(await ui.search().inputValue(), '');
    assert.equal((await ui.cells()).length, 41);
    assert.equal(await page.evaluate(() => fixture.ledger.filter((e) => e.command === 'hide_stack_popup').length), 0);
    // Enter opens the lead folder
    await page.keyboard.type('doc');
    assert.deepEqual(await ui.cells(), ['Docs']);
    await page.keyboard.press('Enter');
    await page.waitForFunction(() => document.querySelector('input[aria-label="Current folder path"]').value === 'C:\\fixture\\Docs');
    assert.deepEqual(await ui.cells(), ['inner-a.txt', 'inner-b.txt']);
  });
});

test('stack spread: view switching keeps selection and search; Details keeps rows and type-to-select', async () => {
  await withFixture('stack-spread', 'switch', options, async (fixture) => {
    const ui = await boot(fixture);
    const { page } = fixture;
    await ui.cell('Data').click();
    await page.keyboard.press('Control+a');
    const all = await ui.selected();
    assert.equal(all.length, 41);
    await page.getByRole('button', { name: 'Details view' }).click();
    assert.equal(await page.getByRole('grid', { name: 'Folder details' }).count(), 1);
    assert.equal((await page.$$('[role="row"][aria-selected="true"][data-stack-entry-path]')).length, 41);
    await page.getByRole('button', { name: 'Spread view' }).click();
    assert.equal((await ui.selected()).length, 41);
    await ui.cell('Data').click();
    await page.getByRole('button', { name: 'Details view' }).click();
    await page.locator('[role="row"][data-stack-entry-path$="\\\\Docs"]').click();
    await page.keyboard.type('rep');
    assert.equal(await ui.search().inputValue(), ''); // Details: type-to-select, not filter
    assert.match(await page.locator('[role="row"][aria-selected="true"]').first().getAttribute('data-stack-entry-path'), /report-/);
  });
});

test('stack spread: marquee selects cells in 2D across columns and Ctrl adds', async () => {
  await withFixture('stack-spread', 'marquee', options, async (fixture) => {
    const ui = await boot(fixture);
    const { page } = fixture;
    const names = await ui.cells();
    assert.equal(await page.locator('.stack-spread-body').count(), 1, 'Spread body missing');
    const rows = await ui.rowsPerColumn();
    const body = await page.locator('.stack-spread-body').boundingBox();
    const first = await ui.cell(names[0]).boundingBox();
    const target = await ui.cell(names[rows + 1]).boundingBox(); // column 1, row 1
    // start in empty space to the right of every column, drag back over columns 0..1, rows 0..1
    const startX = body.x + body.width - 12;
    const startY = body.y + 6;
    await page.mouse.move(startX, startY);
    await page.mouse.down();
    await page.mouse.move(target.x + target.width / 2, target.y + target.height / 2, { steps: 8 });
    await page.mouse.move(first.x + 4, first.y + 4, { steps: 8 });
    await page.mouse.up();
    const hit = await ui.selected();
    assert.ok(hit.includes(names[0]) && hit.includes(names[rows]), `both columns hit: ${hit}`);
    assert.ok(!hit.includes(names.at(-1)));
    const columnsHit = await page.$$eval(`${CELL}[aria-selected="true"]`, (nodes) => new Set(nodes.map((n) => n.getAttribute('aria-colindex'))).size);
    assert.ok(columnsHit >= 2);
    await page.keyboard.down('Control');
    await page.mouse.move(startX, startY);
    await page.mouse.down();
    await page.mouse.move(startX - 4, startY + 4, { steps: 2 });
    await page.mouse.up();
    await page.keyboard.up('Control');
    assert.ok((await ui.selected()).length >= hit.length);
  });
});

test('stack spread: explicit Spread over 3000 files stays bounded and scrolls horizontally with the wheel', async () => {
  await withFixture('stack-spread', 'large', options, async (fixture) => {
    const ui = await boot(fixture, '?count=3000');
    const { page } = fixture;
    assert.equal(await page.getByRole('grid', { name: 'Folder details' }).count(), 1); // Auto -> Details (overflow)
    await page.getByRole('button', { name: 'Spread view' }).click({ timeout: 3000 });
    await page.waitForSelector(CELL, { timeout: 3000 });
    assert.ok((await ui.cells()).length < 400, 'bounded cell count');
    const before = (await ui.cells())[0];
    const body = page.locator('.stack-spread-body');
    const box = await body.boundingBox();
    await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
    await page.mouse.wheel(0, 6000);
    await page.waitForFunction((b) => document.querySelector('.stack-spread-body').scrollLeft > 0, before);
    assert.notEqual((await ui.cells())[0], before);
    assert.ok((await ui.cells()).length < 400);
    await page.keyboard.press('End');
    await page.waitForFunction(() => document.querySelector('.stack-spread-cell[aria-selected="true"]')?.dataset.stackEntryPath.endsWith('-2999.md') || document.querySelector('.stack-spread-cell[aria-selected="true"]')?.dataset.stackEntryPath.endsWith('-2999.txt'));
  });
});


test('stack spread: sort bar - visible targets as large as the view toggle, Size reorders cells, active toggles direction, Enter/Space sort without filtering, Auto stays Spread', async () => {
  await withFixture('stack-spread', 'sort-bar', options, async (fixture) => {
    const ui = await boot(fixture);
    const { page } = fixture;
    const group = page.getByRole('group', { name: 'Sort by' });
    assert.equal(await group.count(), 1);
    const sortBtn = (label) => group.getByRole('button', { name: new RegExp(`^${label}\\b`) });
    const viewBox = await page.getByRole('button', { name: 'Spread view' }).boundingBox();
    for (const label of ['Name', 'Type', 'Size', 'Modified']) {
      assert.equal(await sortBtn(label).isVisible(), true, `${label} visible`);
      const box = await sortBtn(label).boundingBox();
      assert.ok(box.width >= 24 && box.height >= 24, `${label} target ${box.width}x${box.height}`);
      assert.ok(box.height >= viewBox.height - 1, `${label} height ${box.height} >= view toggle ${viewBox.height}`);
    }
    assert.equal(await sortBtn('Name').getAttribute('aria-pressed'), 'true');
    const before = await ui.cells();
    await sortBtn('Size').click();
    assert.equal(await sortBtn('Size').getAttribute('aria-pressed'), 'true');
    assert.equal(await page.getByRole('grid', { name: 'Folder items' }).count(), 1, 'Auto stays Spread after size sort');
    assert.equal(await page.getByRole('grid', { name: 'Folder details' }).count(), 0);
    const asc = await ui.cells();
    assert.deepEqual(asc.slice(0, 3), before.slice(0, 3)); // folders first
    const files = (list) => list.filter((n) => /\.(md|txt)$/.test(n));
    assert.notDeepEqual(asc, before); // fixture sizes rise with the index while names tie-break differently
    await sortBtn('Size').click();
    assert.deepEqual(files(await ui.cells()), files(asc).reverse());
    assert.match(await sortBtn('Size').innerText(), /\u2193/);
    // real keyboard: Enter / Space on a focused sort button sort; typing never writes the search query or opens entries
    await sortBtn('Type').focus();
    await page.keyboard.press('Enter');
    assert.equal(await sortBtn('Type').getAttribute('aria-pressed'), 'true');
    await sortBtn('Modified').focus();
    await page.keyboard.press('Space');
    assert.equal(await sortBtn('Modified').getAttribute('aria-pressed'), 'true');
    await page.keyboard.type('zz');
    assert.equal(await ui.search().inputValue(), '');
    assert.equal(await ui.path(), 'C:\\fixture');
    // Spread cells keep exactly one tab stop
    assert.equal(await page.evaluate(() => [...document.querySelectorAll('.stack-spread-cell')].filter((c) => c.tabIndex >= 0).length), 1);
    // shared state: Details header reflects the sort
    await page.getByRole('button', { name: 'Details view' }).click();
    assert.equal(await page.locator('[role="columnheader"][aria-sort="ascending"], [role="columnheader"][aria-sort="descending"]').count(), 1);
    assert.match(await page.locator('[role="columnheader"][aria-sort="ascending"], [role="columnheader"][aria-sort="descending"]').innerText(), /Modified/);
  });
});

test('stack spread: hover card - one shared non-interactive card near the hovered cell, in viewport, not covering it; hides on leave, press, Escape; no native title', async () => {
  await withFixture('stack-spread', 'hover-card', options, async (fixture) => {
    const ui = await boot(fixture);
    const { page } = fixture;
    const CARD = '.stack-spread-hovercard';
    assert.equal(await page.locator(CARD).count(), 0);
    assert.equal(await page.locator(`${CELL}[title]`).count(), 0, 'cells carry no native title');
    const target = ui.cell('report-0003.md');
    await target.hover();
    await page.waitForSelector(CARD, { timeout: 3000 });
    assert.equal(await page.locator(CARD).count(), 1);
    const card = page.locator(CARD);
    assert.equal(await card.getAttribute('aria-hidden'), 'true');
    assert.equal(await card.evaluate((n) => getComputedStyle(n).pointerEvents), 'none');
    assert.equal(await card.evaluate((n) => !!n.closest('[role="grid"]')), false);
    const text = await card.innerText();
    assert.ok(text.includes('report-0003.md'), text);
    assert.ok(text.includes('File'), text);
    const [cb, cellBox, vp] = [await card.boundingBox(), await target.boundingBox(), page.viewportSize()];
    assert.ok(cb.x >= 0 && cb.y >= 0 && cb.x + cb.width <= vp.width && cb.y + cb.height <= vp.height, `card in viewport ${JSON.stringify(cb)}`);
    const overlapW = Math.min(cb.x + cb.width, cellBox.x + cellBox.width) - Math.max(cb.x, cellBox.x);
    const overlapH = Math.min(cb.y + cb.height, cellBox.y + cellBox.height) - Math.max(cb.y, cellBox.y);
    assert.ok(!(overlapW > 1 && overlapH > 1), 'card must not cover the hovered cell');
    const dx = Math.max(0, cb.x - (cellBox.x + cellBox.width), cellBox.x - (cb.x + cb.width));
    const dy = Math.max(0, cb.y - (cellBox.y + cellBox.height), cellBox.y - (cb.y + cb.height));
    assert.ok(dx + dy <= 48, `card adjacent to cell (gap ${dx},${dy})`);
    // swap to another cell
    await ui.cell('report-0004.txt').hover();
    await page.waitForFunction(() => document.querySelector('.stack-spread-hovercard')?.textContent.includes('report-0004.txt'), null, { timeout: 3000 });
    assert.equal(await page.locator(CARD).count(), 1);
    // press hides
    await page.mouse.down();
    await page.waitForSelector(CARD, { state: 'detached', timeout: 3000 });
    await page.mouse.up();
    // leave hides
    await ui.cell('report-0003.md').hover();
    await page.waitForSelector(CARD, { timeout: 3000 });
    await page.mouse.move(2, 2);
    await page.waitForSelector(CARD, { state: 'detached', timeout: 3000 });
    // Escape hides
    await ui.cell('report-0003.md').hover();
    await page.waitForSelector(CARD, { timeout: 3000 });
    await page.keyboard.press('Escape');
    await page.waitForSelector(CARD, { state: 'detached', timeout: 3000 });
    // Details never has it
    await page.getByRole('button', { name: 'Details view' }).click();
    await page.locator('[role="row"][data-stack-entry-path$="\\\\Docs"]').hover();
    await page.waitForTimeout(700);
    assert.equal(await page.locator(CARD).count(), 0);
  });
});
