import assert from 'node:assert/strict';
import test from 'node:test';
import { resultsPath } from '../support/browser.mjs';
import { useBrowser, withFixture } from '../support/harness.mjs';

// Search speed audit FE-01 / FE-02 E2E: the typing journey with TRUSTED keyboard input in a real browser. Production
// SearchPanelSurface + production top-bar SearchController (tests/browser/search-typing/main.ts); an in-page stand-in for Rust
// relays events and holds search_engine open so the stale window is observable. Native shell/WebView2 is NOT covered.
useBrowser();

const OLD = ['note.txt', 'notes.md', 'node.js'];
const NEW = ['notebook.pdf', 'note.txt'];

async function open(page, base) {
  await page.goto(`${base}index.html`);
  await page.waitForFunction('window.searchTypingReady === true', undefined, { timeout: 30_000 });
  const input = page.getByRole('combobox', { name: 'Search Everything' });
  await input.waitFor();
  await input.focus();
  return input;
}

const resolve = (page, query, names) => page.evaluate(([q, list]) => window.searchTypingFixture.resolve(q, list.map((name, index) => window.searchTypingFixture.row(name, 500 - index))), [query, names]);
const progress = (page, phase, query, names) => page.evaluate(([p, q, list]) => window.searchTypingFixture.progress(p, q, list.map((name, index) => window.searchTypingFixture.row(name, 500 - index))), [phase, query, names]);
const titles = (page) => page.evaluate(() => [...document.querySelectorAll('#search-results [role="option"]')].map((option) => option.querySelector('strong')?.textContent ?? ''));
const pending = (page, query) => page.waitForFunction((q) => window.searchTypingFixture.pendingQueries().includes(q), query);
const nextFrames = (page) => page.evaluate(() => new Promise((done) => setTimeout(() => requestAnimationFrame(() => requestAnimationFrame(done)), 0)));
const natives = (page, name) => page.evaluate((n) => window.searchTypingFixture.ledger.filter((entry) => entry.kind === 'native' && entry.name === n).map((entry) => entry.payload), name);

/** Records any moment the list or footer is blank/empty, however briefly (a MutationObserver sees what polling misses). */
const watchForFlash = (page) => page.evaluate(() => {
  window.__flashes = [];
  const check = () => {
    const list = document.querySelector('#search-results');
    if (!list) return;
    const options = list.querySelectorAll('[role="option"]').length;
    const empty = list.querySelector('.empty-state') !== null;
    const footer = document.querySelector('.search-panel-footer') !== null;
    if (options === 0 || empty || !footer) window.__flashes.push({ options, empty, footer });
  };
  new MutationObserver(check).observe(document.body, { childList: true, subtree: true });
});
const flashes = (page) => page.evaluate(() => window.__flashes);

test('typing a longer query keeps the previous rows (no empty list or footer flash) until the new payload replaces them', async () => {
  await withFixture('search-typing', 'stale-while-revalidate', {}, async ({ page, base }) => {
    const input = await open(page, base);
    await page.keyboard.type('no');
    await pending(page, 'no');
    await resolve(page, 'no', OLD);
    await page.locator('#search-results [role="option"]').nth(2).waitFor();
    assert.deepEqual(await titles(page), OLD);
    await page.locator('.search-panel-footer').waitFor();
    // FE-03: highlighted titles are contiguous <mark> runs, never one span per character.
    const dom = await page.evaluate(() => {
      const title = document.querySelector('#search-results [role="option"] strong');
      return { marks: [...title.querySelectorAll('mark.result-highlight')].map((m) => m.textContent), spans: title.querySelectorAll('span').length, text: title.textContent };
    });
    assert.deepEqual(dom.marks, ['no'], 'one mark run covers the highlighted prefix');
    assert.equal(dom.spans, 0, 'no per-character spans');
    assert.equal(dom.text, 'note.txt');
    await watchForFlash(page);

    await page.keyboard.type('t');
    await pending(page, 'not');
    assert.equal(await input.inputValue(), 'not');
    // The typing payload has been published and relayed to the panel; give the panel its frames to render it.
    await page.waitForFunction(() => window.searchTypingFixture.published.some((p) => p.query === 'not'));
    await nextFrames(page);
    await page.screenshot({ path: resultsPath('search-typing', 'stale-window.png') }).catch(() => undefined);
    assert.deepEqual(await titles(page), OLD, 'previous rows stay visible while the new search is pending');
    assert.equal(await page.locator('.search-panel-footer').count(), 1, 'footer stays');
    assert.equal(await page.locator('#search-results .empty-state').count(), 0, 'no empty state');
    assert.deepEqual(await flashes(page), [], 'the list was never empty, not even for one mutation');

    await resolve(page, 'not', NEW);
    await page.waitForFunction(() => document.querySelector('#search-results [role="option"] strong')?.textContent === 'notebook.pdf');
    assert.deepEqual(await titles(page), NEW);
    assert.deepEqual(await flashes(page), [], 'replacement went straight from old rows to new rows');
  });
});

test('clearing the query empties the list at once (stale rows are only kept for a non-empty query)', async () => {
  await withFixture('search-typing', 'clear', {}, async ({ page, base }) => {
    await open(page, base);
    await page.keyboard.type('no');
    await pending(page, 'no');
    await resolve(page, 'no', OLD);
    await page.locator('#search-results [role="option"]').nth(2).waitFor();
    await page.keyboard.press('Control+a');
    await page.keyboard.press('Backspace');
    await page.waitForFunction(() => document.querySelectorAll('#search-results [role="option"]').length === 0);
  });
});

test('a row that persists across a streamed insert above it keeps its DOM node (stable row keys)', async () => {
  await withFixture('search-typing', 'row-identity', {}, async ({ page, base }) => {
    await open(page, base);
    await page.keyboard.type('not');
    await pending(page, 'not');
    await progress(page, 'local', 'not', OLD);
    await page.locator('#search-results [role="option"]').nth(2).waitFor();
    await page.evaluate(() => {
      const option = [...document.querySelectorAll('#search-results [role="option"]')].find((node) => node.textContent.includes('notes.md'));
      option.dataset.probe = 'kept';
      window.__probe = option;
    });
    await progress(page, 'provider', 'not', ['notebook.pdf', ...OLD]);
    await page.waitForFunction(() => document.querySelector('#search-results [role="option"] strong')?.textContent === 'notebook.pdf');
    const state = await page.evaluate(() => {
      const options = [...document.querySelectorAll('#search-results [role="option"]')];
      const probe = document.querySelector('[data-probe="kept"]');
      return { connected: window.__probe.isConnected, same: probe === window.__probe, index: options.indexOf(probe), count: options.length };
    });
    assert.equal(state.count, 4);
    assert.equal(state.connected, true, 'the notes.md row node survived the insert above it');
    assert.equal(state.same, true);
    assert.equal(state.index, 2, 'it moved down one position, as a moved (not recreated) node');
  });
});

test('Enter while the previous rows are stale launches nothing; Enter after the new rows arrive launches the new first row', async () => {
  await withFixture('search-typing', 'enter-while-stale', {}, async ({ page, base }) => {
    await open(page, base);
    await page.keyboard.type('no');
    await pending(page, 'no');
    await resolve(page, 'no', OLD);
    await page.locator('#search-results [role="option"]').nth(2).waitFor();
    await page.keyboard.type('t');
    await pending(page, 'not');
    await page.waitForFunction(() => window.searchTypingFixture.published.some((p) => p.query === 'not'));
    const relaysBefore = await page.evaluate(() => window.searchTypingFixture.ledger.length);
    await page.keyboard.press('Enter');
    await page.waitForFunction((n) => window.searchTypingFixture.ledger.length > n, relaysBefore);
    await nextFrames(page);
    assert.deepEqual(await natives(page, 'open_shell_path'), [], 'no row of the previous query was launched');

    await resolve(page, 'not', NEW);
    await page.waitForFunction(() => document.querySelector('#search-results [role="option"] strong')?.textContent === 'notebook.pdf');
    await page.keyboard.press('Enter');
    await page.waitForFunction(() => window.searchTypingFixture.ledger.some((entry) => entry.name === 'open_shell_path'));
    assert.deepEqual(await natives(page, 'open_shell_path'), ['C:\\data\\notebook.pdf']);
  });
});
