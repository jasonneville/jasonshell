import assert from 'node:assert/strict';
import test from 'node:test';
import { resultsPath } from '../support/browser.mjs';
import { useBrowser, withFixture } from '../support/harness.mjs';

// Tier 3 item 3 (U1) E2E: the Ctrl+K action panel journey with TRUSTED keyboard input in a real browser.
// Production SearchPanelSurface + app.css behind the typed mock IPC (tests/browser/search-actions/main.ts); an in-page stand-in for
// Rust answers action lists and the top bar's run. Native shell behaviour (real HWNDs, WM_CLOSE) is NOT covered here.
useBrowser();

const matrix = [
  ['base-dark', 'no-preference', { width: 1100, height: 800 }],
  ['base-light', 'reduce', { width: 420, height: 700 }]
];

async function open(page, base, theme) {
  await page.goto(`${base}index.html`);
  await page.evaluate((id) => { document.documentElement.dataset.theme = id; }, theme);
  await page.waitForFunction('window.searchActionsFixture !== undefined', undefined, { timeout: 30_000 });
  const missing = await page.evaluate('window.searchActionsFixture.missingCommands');
  assert.deepEqual(missing, [], `generated bindings lack ${missing.join(', ')}: run npm run bindings:generate after adding the commands`);
  const input = page.getByRole('combobox', { name: 'Search Everything' });
  await input.waitFor();
  await page.locator('#search-results [role="option"]').first().waitFor();
  await input.focus();
  return input;
}

const ledger = (page) => page.evaluate('window.searchActionsFixture.ledger.map((entry) => `${entry.kind}:${entry.name}`)');
const relayed = (page, name) => page.evaluate((event) => window.searchActionsFixture.ledger.filter((entry) => entry.kind === 'relay' && entry.name === event).map((entry) => entry.payload), name);
const dialogOf = (page) => page.getByRole('dialog', { name: 'Result actions' });

for (const [theme, motion, viewport] of matrix) {
  test(`Ctrl+K journey ${theme}/${motion}/${viewport.width}px: open, filter, arrows, run, Esc layering`, async () => {
    await withFixture('search-actions', `${theme}-${motion}`, { contextOptions: { reducedMotion: motion, viewport } }, async ({ page, base }) => {
      const input = await open(page, base, theme);

      // Ctrl+K opens the dialog and moves real focus to the filter.
      await page.keyboard.press('Control+k');
      const dialog = dialogOf(page);
      await dialog.waitFor();
      const filter = dialog.getByRole('combobox', { name: 'Filter actions' });
      await page.waitForFunction(() => document.activeElement?.getAttribute('aria-label') === 'Filter actions');
      await dialog.getByRole('option').first().waitFor();
      assert.equal(await dialog.getByRole('option').count(), 4);
      await page.screenshot({ path: resultsPath(`search-actions-${theme}-${motion}`, 'open.png') }).catch(() => undefined);

      // Layout and legibility: fits the panel, no horizontal scroll, >= 12px text, >= 24px targets.
      const metrics = await page.evaluate(() => {
        const panel = document.querySelector('.search-panel').getBoundingClientRect();
        const box = document.querySelector('[role="dialog"][aria-label="Result actions"]');
        const rect = box.getBoundingClientRect();
        const options = [...box.querySelectorAll('[role="option"]')].map((option) => ({
          height: option.getBoundingClientRect().height,
          font: parseFloat(getComputedStyle(option).fontSize)
        }));
        return { inside: rect.left >= panel.left - 1 && rect.right <= panel.right + 1 && rect.top >= panel.top - 1 && rect.bottom <= panel.bottom + 1,
          overflow: document.documentElement.scrollWidth > document.documentElement.clientWidth, options,
          running: document.getAnimations().filter((animation) => animation.playState === 'running').length };
      });
      assert.ok(metrics.inside, 'action dialog stays inside the search panel');
      assert.equal(metrics.overflow, false, 'no horizontal page scroll');
      for (const option of metrics.options) {
        assert.ok(option.height >= 24, `target ${option.height}px < 24px`);
        assert.ok(option.font >= 12, `text ${option.font}px < 12px`);
      }
      if (motion === 'reduce') assert.equal(metrics.running, 0, 'reduced motion leaves nothing animating');

      // Typing filters; the active option follows via aria-activedescendant.
      await page.keyboard.type('loc');
      await dialog.getByRole('option').first().waitFor();
      assert.equal(await dialog.getByRole('option').count(), 1);
      assert.match(await dialog.getByRole('option').first().innerText(), /Open file location/);
      const active = await filter.getAttribute('aria-activedescendant');
      assert.equal(await dialog.getByRole('option').first().getAttribute('id'), active);

      // Esc closes only the action panel: the search stays, focus returns, nothing hid.
      await page.keyboard.press('Escape');
      await dialog.waitFor({ state: 'detached' });
      await page.waitForFunction(() => document.activeElement?.getAttribute('aria-label') === 'Search Everything');
      assert.equal((await ledger(page)).includes('native:hide_search_panel'), false);
      assert.equal(await page.getByRole('listbox', { name: 'Search results' }).isVisible(), true);

      // Arrow + Enter runs the second action with the row identity and the current sequence.
      await page.keyboard.press('Control+k');
      await dialog.waitFor();
      await dialog.getByRole('option').nth(1).waitFor();
      await page.keyboard.press('ArrowDown');
      await page.keyboard.press('Enter');
      await page.waitForFunction(() => window.searchActionsFixture.ledger.some((entry) => entry.name === 'openFileLocation:everything:report'));
      await dialog.waitFor({ state: 'detached' });
      const runs = await relayed(page, 'search-panel:action');
      assert.equal(runs.length, 1);
      assert.deepEqual({ ...runs[0], requestId: typeof runs[0].requestId }, { requestId: 'string', resultId: 'everything:report', recordKey: 'file:report', sequence: 7, actionId: 'openFileLocation' });

      // A second Esc now behaves as before and hides the panel.
      await input.focus();
      await page.keyboard.press('Escape');
      await page.waitForFunction(() => window.searchActionsFixture.ledger.some((entry) => entry.name === 'hide_search_panel'));
    });
  });
}

test('danger action needs a second Enter and fires exactly one native close', async () => {
  await withFixture('search-actions', 'danger', {}, async ({ page, base }) => {
    await open(page, base, 'base-dark');
    await page.keyboard.press('ArrowDown'); // select the window row
    await page.waitForFunction(() => document.querySelector('#search-results [role="option"][aria-selected="true"]')?.textContent?.includes('Notes - Editor'));
    await page.keyboard.press('Control+k');
    const dialog = dialogOf(page);
    await dialog.waitFor();
    await dialog.getByRole('option').nth(5).waitFor();
    await page.keyboard.press('End');
    await page.keyboard.press('Enter');
    await dialog.getByRole('status').filter({ hasText: 'Press Enter again to confirm' }).waitFor();
    assert.equal((await ledger(page)).filter((entry) => entry.startsWith('native:requestClose')).length, 0, 'the first Enter closes nothing');
    assert.equal(await dialog.locator('[data-confirming="true"]').count(), 1);

    // Any other key cancels; Enter then runs the newly active action (not the close).
    await page.keyboard.press('ArrowUp');
    await dialog.locator('[data-confirming="true"]').waitFor({ state: 'detached' });
    await page.keyboard.press('Enter');
    await page.waitForFunction(() => window.searchActionsFixture.ledger.some((entry) => entry.name === 'snapRight:window:4660'));
    assert.equal((await ledger(page)).filter((entry) => entry.startsWith('native:requestClose')).length, 0);

    // Full two-step: End, Enter, Enter.
    await page.keyboard.press('Control+k');
    await dialog.waitFor();
    await dialog.getByRole('option').nth(5).waitFor();
    await page.keyboard.press('End');
    await page.keyboard.press('Enter');
    await dialog.getByRole('status').filter({ hasText: 'Press Enter again to confirm' }).waitFor();
    await page.keyboard.press('Enter');
    await page.waitForFunction(() => window.searchActionsFixture.ledger.some((entry) => entry.name === 'requestClose:window:4660'));
    assert.equal((await ledger(page)).filter((entry) => entry.startsWith('native:requestClose')).length, 1, 'exactly one close request');
    const confirmed = (await relayed(page, 'search-panel:action')).at(-1);
    assert.match(confirmed.confirmationToken, /^token-/);
  });
});

test('Escape during a pending confirmation closes the panel and never closes the window', async () => {
  await withFixture('search-actions', 'danger-escape', {}, async ({ page, base }) => {
    await open(page, base, 'base-dark');
    await page.keyboard.press('ArrowDown');
    await page.waitForFunction(() => document.querySelector('#search-results [role="option"][aria-selected="true"]')?.textContent?.includes('Notes - Editor'));
    await page.keyboard.press('Control+k');
    const dialog = dialogOf(page);
    await dialog.getByRole('option').nth(5).waitFor();
    await page.keyboard.press('End');
    await page.keyboard.press('Enter');
    await dialog.getByRole('status').filter({ hasText: 'Press Enter again to confirm' }).waitFor();
    await page.keyboard.press('Escape');
    await dialog.waitFor({ state: 'detached' });
    await page.evaluate(() => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve))));
    assert.equal((await ledger(page)).filter((entry) => entry.startsWith('native:requestClose')).length, 0);
  });
});

test('streaming updates keep the open dialog and its active action; a payload without the row closes it', async () => {
  await withFixture('search-actions', 'streaming', {}, async ({ page, base }) => {
    await open(page, base, 'base-dark');
    await page.keyboard.press('Control+k');
    const dialog = dialogOf(page);
    await dialog.getByRole('option').nth(3).waitFor();
    await page.keyboard.press('ArrowDown');
    await page.keyboard.press('ArrowDown');
    const activeBefore = await page.evaluate(() => document.getElementById(document.activeElement.getAttribute('aria-activedescendant')).textContent);
    const listCalls = () => page.evaluate(() => window.searchActionsFixture.calls.filter((call) => call.command === 'list_search_result_actions').length);
    assert.equal(await listCalls(), 1);

    await page.evaluate(() => window.searchActionsFixture.publish({ results: window.searchActionsFixture.resultsWithExtraFirst(), selectedIndex: 1, statusMessage: 'more results' }));
    await page.getByRole('listbox', { name: 'Search results' }).getByRole('option').nth(3).waitFor();
    assert.equal(await dialog.isVisible(), true, 'the dialog survives streaming');
    const activeAfter = await page.evaluate(() => document.getElementById(document.activeElement.getAttribute('aria-activedescendant')).textContent);
    assert.equal(activeAfter, activeBefore, 'active action is stable under streaming');
    assert.equal(await listCalls(), 1, 'no refetch while the row is still there');
    assert.equal(await page.evaluate(() => document.activeElement.getAttribute('aria-label')), 'Filter actions', 'focus stays in the filter');

    await page.evaluate(() => window.searchActionsFixture.publish({ results: window.searchActionsFixture.resultsWithExtraFirst().slice(0, 1), selectedIndex: 0 }));
    await dialog.waitFor({ state: 'detached' });
    await page.getByText('Result is no longer available').waitFor();
    assert.equal((await relayed(page, 'search-panel:action')).length, 0);
  });
});

test('a slow action list shows a busy dialog, ignores Enter and then resolves', async () => {
  await withFixture('search-actions', 'slow-list', {}, async ({ page, base }) => {
    await open(page, base, 'base-dark');
    await page.evaluate(() => window.searchActionsFixture.setListLatency(250));
    await page.keyboard.press('Control+k');
    const dialog = dialogOf(page);
    await dialog.waitFor();
    assert.equal(await dialog.getAttribute('aria-busy'), 'true');
    await page.keyboard.press('Enter');
    await dialog.getByRole('option').first().waitFor();
    assert.equal((await relayed(page, 'search-panel:action')).length, 0, 'Enter while loading ran nothing');
    assert.notEqual(await dialog.getAttribute('aria-busy'), 'true');
  });
});

test('every action option is reachable by keyboard alone and exposes listbox semantics', async () => {
  await withFixture('search-actions', 'a11y', {}, async ({ page, base }) => {
    await open(page, base, 'base-dark');
    await page.keyboard.press('Control+k');
    const dialog = dialogOf(page);
    await dialog.getByRole('option').nth(3).waitFor();
    const filter = dialog.getByRole('combobox', { name: 'Filter actions' });
    const list = dialog.getByRole('listbox', { name: 'Actions' });
    assert.equal(await filter.getAttribute('aria-controls'), await list.getAttribute('id'));
    const seen = [];
    for (let step = 0; step < 4; step += 1) {
      seen.push(await page.evaluate(() => document.getElementById(document.activeElement.getAttribute('aria-activedescendant')).textContent.replace(/\s+/g, ' ').trim()));
      await page.keyboard.press('ArrowDown');
    }
    assert.equal(new Set(seen).size, 4, `each arrow lands on a new option: ${seen}`);
    assert.equal(await dialog.locator('[aria-selected="true"]').count(), 1);
    assert.equal(await dialog.getByRole('status').count(), 1);
  });
});
