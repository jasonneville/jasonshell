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

const engineCallsFor = (page, query) => page.evaluate((q) => window.searchTypingFixture.engineCalls.filter((call) => call.query === q).length, query);

// FE-07: the in-flight search keeps streaming (slowly). It must never be re-issued while progress keeps arriving; one retry
// is allowed only after ~600 ms of silence. Real timers, trusted typing; the in-page stand-in for Rust holds search_engine open.
test('FE-07 slow progress: no re-issue while progress keeps arriving, exactly one retry after silence', async () => {
  await withFixture('search-typing', 'slow-progress', {}, async ({ page, base }) => {
    await open(page, base);
    await page.keyboard.type('not');
    await pending(page, 'not');
    await page.waitForFunction(() => window.searchTypingFixture.published.some((p) => p.query === 'not'));
    assert.equal(await engineCallsFor(page, 'not'), 1, 'one request for the typed query so far');

    // 6 interim payloads 150 ms apart: ~750 ms of streaming, well past the old 180 ms and 8x220 ms retry timers.
    const stream = page.evaluate(([list]) => window.searchTypingFixture.streamProgress(
      'not', list.map((name, index) => window.searchTypingFixture.row(name, 500 - index)), 6, 150, 'Searching local providers...'
    ), [OLD]);
    await page.locator('#search-results [role="option"]').nth(2).waitFor();
    await stream;
    assert.equal(await engineCallsFor(page, 'not'), 1, 'in-flight request was not superseded while progress arrived');
    assert.deepEqual(await titles(page), OLD, 'streamed rows stay visible');

    // Silence now: the single retry fires (never before ~600 ms), and only once.
    await page.waitForFunction(() => window.searchTypingFixture.engineCalls.filter((call) => call.query === 'not').length === 2, undefined, { timeout: 5_000 });
    assert.equal(await engineCallsFor(page, 'not'), 2, 'exactly one retry after silence');
    await resolve(page, 'not', NEW);
    await page.waitForFunction(() => document.querySelector('#search-results [role="option"] strong')?.textContent === 'notebook.pdf');
    assert.equal(await engineCallsFor(page, 'not'), 2, 'no further request after the answer');
  });
});

// ACC-07: Rust returns the top N plus a per-scope reserve (`reserve: true` rows). "All" shows only the top N; a scope shows its rows from
// the top N AND the reserve; activation of a reserve row launches it like any other row. Trusted pointer + keyboard input, real popup.
const scoped = (page, query, specs) => page.evaluate(([q, list]) => window.searchTypingFixture.resolve(q, list.map(([kind, provider, name, score, reserve]) => window.searchTypingFixture.scopedRow(kind, provider, name, score, reserve))), [query, specs]);
const ALPHA_ROWS = [
  ['app', 'apps', 'Alpha App 1', 900], ['app', 'apps', 'Alpha App 2', 890], ['setting', 'settings', 'Alpha Setting', 880], ['file', 'everything', 'Alpha File', 700],
  ['app', 'apps', 'Alpha App 3', 600, true], ['folder', 'local', 'Alpha Local Folder', 590, true], ['folder', 'everything', 'Alpha Indexed Folder', 580, true],
  ['file', 'everything', 'Alpha Notes', 570, true]
];
const TOP_N_TITLES = ['Alpha App 1', 'Alpha App 2', 'Alpha Setting', 'Alpha File'];
async function pickScope(page, label) {
  await page.getByRole('combobox', { name: 'Search scope' }).click();
  await page.getByRole('option', { name: label, exact: true }).click();
  await page.waitForFunction(() => document.querySelector('[role="combobox"][aria-label="Search scope"]')?.getAttribute('aria-expanded') === 'false');
}

test('ACC-07 scope picker: reserve rows appear only under their scope, in Rust order, and launch like normal rows', async () => {
  await withFixture('search-typing', 'scope-reserve', {}, async ({ page, base }) => {
    const input = await open(page, base);
    await page.keyboard.type('alpha');
    await pending(page, 'alpha');
    await scoped(page, 'alpha', ALPHA_ROWS);
    await page.waitForFunction((n) => document.querySelectorAll('#search-results [role="option"]').length >= n, TOP_N_TITLES.length);
    await nextFrames(page);
    assert.deepEqual(await titles(page), TOP_N_TITLES, 'All shows only the top N: no reserve row leaks into it');
    await page.screenshot({ path: resultsPath('search-typing', 'scope-all.png') }).catch(() => undefined);

    const callsBeforeScope = await page.evaluate(() => window.searchTypingFixture.engineCalls.length);
    await pickScope(page, 'Folders');
    assert.deepEqual(await titles(page), ['Alpha Local Folder', 'Alpha Indexed Folder'], 'Folders is not empty although no folder made the top N');
    await page.screenshot({ path: resultsPath('search-typing', 'scope-folders.png') }).catch(() => undefined);
    await pickScope(page, 'Apps');
    assert.deepEqual(await titles(page), ['Alpha App 1', 'Alpha App 2', 'Alpha App 3'], 'top-N apps first, then the reserve app');
    await pickScope(page, 'Everything');
    assert.deepEqual(await titles(page), ['Alpha File', 'Alpha Indexed Folder', 'Alpha Notes'], 'Everything rows from the top N and the reserve, in Rust order');
    assert.equal(await input.inputValue(), 'alpha', 'switching scope never touches the query');
    assert.equal(await page.evaluate(() => window.searchTypingFixture.engineCalls.length), callsBeforeScope, 'switching scope never re-queries');

    await pickScope(page, 'All');
    assert.deepEqual(await titles(page), TOP_N_TITLES, 'back to All: reserve rows hidden again');
    await pickScope(page, 'Everything');

    // Launch a reserve row exactly like a normal row: select it, press Enter.
    await page.locator('#search-results [role="option"]').filter({ hasText: 'Alpha Notes' }).click();
    await page.waitForFunction(() => document.querySelector('#search-results [role="option"][aria-selected="true"] strong')?.textContent === 'Alpha Notes');
    await page.keyboard.press('Enter');
    await page.waitForFunction(() => window.searchTypingFixture.ledger.some((entry) => entry.name === 'open_shell_path'));
    assert.deepEqual(await natives(page, 'open_shell_path'), ['C:\\data\\Alpha Notes.txt']);
  });
});

test('ACC-07 scope picker: a reserve folder is reachable by keyboard and a scope survives the final payload replacing the interim one', async () => {
  await withFixture('search-typing', 'scope-reserve-keyboard', {}, async ({ page, base }) => {
    await open(page, base);
    await page.keyboard.type('alpha');
    await pending(page, 'alpha');
    await progress(page, 'local', 'alpha', ['alpha one']);
    await page.locator('#search-results [role="option"]').first().waitFor();
    await pickScope(page, 'Folders');
    await scoped(page, 'alpha', ALPHA_ROWS);
    await page.waitForFunction(() => [...document.querySelectorAll('#search-results [role="option"] strong')].map((n) => n.textContent).join('|') === 'Alpha Local Folder|Alpha Indexed Folder');
    await page.getByRole('combobox', { name: 'Search Everything' }).focus();
    await page.keyboard.press('ArrowDown');
    await page.waitForFunction(() => document.querySelector('#search-results [role="option"][aria-selected="true"] strong')?.textContent === 'Alpha Indexed Folder');
    await page.keyboard.press('ArrowUp');
    await page.waitForFunction(() => document.querySelector('#search-results [role="option"][aria-selected="true"] strong')?.textContent === 'Alpha Local Folder');
    assert.equal(await page.getByRole('combobox', { name: 'Search scope' }).textContent().then((text) => text.includes('Folders')), true, 'scope kept across interim -> final');
  });
});

test('SB-11 / FE-08 arrow keys move the highlight through tiny selection events: no full payload per key, Enter launches the highlighted row', async () => {
  await withFixture('search-typing', 'selection-event', {}, async ({ page, base }) => {
    await open(page, base);
    await page.keyboard.type('no');
    await pending(page, 'no');
    const names = ['note.txt', 'notes.md', 'node.js', 'notebook.pdf'];
    await resolve(page, 'no', names);
    await page.locator('#search-results [role="option"]').nth(3).waitFor();
    const highlighted = () => page.evaluate(() => document.querySelector('#search-results [role="option"][aria-selected="true"] strong')?.textContent ?? null);
    await page.waitForFunction(() => document.querySelector('#search-results [role="option"][aria-selected="true"] strong')?.textContent === 'note.txt');
    // Let the initial payload hops settle, then count: from here on arrow keys must publish no further full payload.
    await nextFrames(page);
    const fullBefore = await page.evaluate(() => window.searchTypingFixture.published.length);
    const selectionsBefore = await page.evaluate(() => window.searchTypingFixture.selections.length);
    const initialSequence = await page.evaluate(() => window.searchTypingFixture.published.at(-1).sequence);

    const expected = ['notes.md', 'node.js', 'notebook.pdf', 'node.js', 'notebook.pdf'];
    const keys = ['ArrowDown', 'ArrowDown', 'ArrowDown', 'ArrowUp', 'ArrowDown'];
    for (let step = 0; step < keys.length; step += 1) {
      await page.keyboard.press(keys[step]);
      await page.waitForFunction((title) => document.querySelector('#search-results [role="option"][aria-selected="true"] strong')?.textContent === title, expected[step]);
      assert.equal(await highlighted(), expected[step], 'highlight follows each arrow key');
    }
    const after = await page.evaluate(() => ({ full: window.searchTypingFixture.published.length, selections: window.searchTypingFixture.selections.slice() }));
    assert.equal(after.full, fullBefore, 'five arrow presses published zero full payloads');
    assert.equal(after.selections.length - selectionsBefore, 5, 'five tiny selection events');
    assert.deepEqual(after.selections.slice(selectionsBefore).map((s) => s.index), [1, 2, 3, 2, 3]);
    assert.deepEqual(after.selections.slice(selectionsBefore).map((s) => s.recordKey), expected.map((name) => `rk:${name}`));
    assert.ok(after.selections.every((s) => s.sequence === initialSequence), 'selection events carry the shown payload sequence');

    // Enter activates the row the top bar (single safety authority) believes is selected.
    await page.keyboard.press('Enter');
    await page.waitForFunction(() => window.searchTypingFixture.ledger.some((entry) => entry.name === 'open_shell_path'));
    assert.deepEqual(await natives(page, 'open_shell_path'), ['C:\\data\\notebook.pdf']);
  });
});

test('SB-11 / FE-08 a selection event for another sequence never moves the highlight', async () => {
  await withFixture('search-typing', 'selection-stale', {}, async ({ page, base }) => {
    await open(page, base);
    await page.keyboard.type('no');
    await pending(page, 'no');
    await resolve(page, 'no', ['note.txt', 'notes.md', 'node.js']);
    await page.locator('#search-results [role="option"]').nth(2).waitFor();
    await page.waitForFunction(() => document.querySelector('#search-results [role="option"][aria-selected="true"] strong')?.textContent === 'note.txt');
    const sequence = await page.evaluate(() => window.searchTypingFixture.published.at(-1).sequence);
    await page.evaluate((current) => window.searchTypingFixture.emitSelection({ sequence: current - 1, index: 2, recordKey: 'rk:node.js' }), sequence);
    await nextFrames(page);
    assert.equal(await page.evaluate(() => document.querySelector('#search-results [role="option"][aria-selected="true"] strong')?.textContent), 'note.txt');
    await page.evaluate((current) => window.searchTypingFixture.emitSelection({ sequence: current, index: 2, recordKey: 'rk:node.js' }), sequence);
    await page.waitForFunction(() => document.querySelector('#search-results [role="option"][aria-selected="true"] strong')?.textContent === 'node.js');
  });
});
