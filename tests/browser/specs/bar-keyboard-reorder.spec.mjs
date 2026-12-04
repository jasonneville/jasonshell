import assert from 'node:assert/strict';
import test from 'node:test';
import { useBrowser, withFixture } from '../support/harness.mjs';

// VIS-13 / VIS-17 journeys on the production TopBar and BottomBar in real Chromium with REAL keyboard events:
// Alt+Shift+Arrow reorder (focus retained, clamped, announced, persisted and surviving a reload) and the active task state.
useBrowser();

const open = async (page, base, surface) => {
  await page.goto(`${base}?surface=${surface}`);
  await page.waitForFunction("document.documentElement.dataset.ready === 'true'");
};
const until = (page, expression) => page.waitForFunction(expression, undefined, { timeout: 5000 });
const active = (page) => page.evaluate(() => document.activeElement?.getAttribute('aria-label') ?? document.activeElement?.textContent?.trim() ?? null);
const live = (page) => page.evaluate(() => Array.from(document.querySelectorAll('[aria-live="polite"], [role="status"]')).map((n) => n.textContent ?? '').join(' | '));
const controlOrder = (page) => page.evaluate(() => Array.from(document.querySelectorAll('[data-top-bar-control]'))
  .sort((a, b) => Number(getComputedStyle(a).order) - Number(getComputedStyle(b).order)).map((n) => n.dataset.topBarControl));
const pinNames = (page) => page.evaluate(() => Array.from(document.querySelectorAll('button[data-path]'))
  .sort((a, b) => Number(getComputedStyle(a).order) - Number(getComputedStyle(b).order)).map((n) => n.textContent.trim()));
const groupOrder = (page) => page.evaluate(() => Array.from(document.querySelectorAll('[data-task-group-key]'))
  .sort((a, b) => Number(getComputedStyle(a).order) - Number(getComputedStyle(b).order)).map((n) => n.getAttribute('aria-label').split(',')[0]));
const saves = (page, section) => page.evaluate((name) => window.fixture.calls('save_ui_state').filter((c) => c.args.request.section === name).length, section);
const press = (page, chord) => page.keyboard.press(chord);

test('top-bar controls: Alt+Shift+Arrow reorders, keeps focus, announces, clamps, persists across reload', async () => {
  await withFixture('bar-keyboard-reorder', 'top-controls', { contextOptions: { viewport: { width: 1100, height: 200 } } }, async ({ page, base }) => {
    await open(page, base, 'top');
    await page.focus('[aria-label="Open persistent terminal"]');
    await press(page, 'Alt+Shift+ArrowRight');
    await until(page, "window.fixture.stored('controlOrder')?.[1] === 'terminal'");
    assert.deepEqual(await controlOrder(page), ['command', 'terminal', 'tray', 'mic', 'processes', 'sound', 'snip']);
    assert.equal(await active(page), 'Open persistent terminal', 'focus stays on the moved control');
    await until(page, "document.body.innerText.length >= 0 && /Terminal moved to position 2 of 7/.test(Array.from(document.querySelectorAll('[aria-live=polite],[role=status]')).map((n) => n.textContent).join(' '))");
    assert.match(await live(page), /Terminal moved to position 2 of 7/);

    await press(page, 'Alt+Shift+ArrowRight');
    await until(page, "window.fixture.stored('controlOrder')?.[2] === 'terminal'");
    await press(page, 'Alt+Shift+ArrowLeft');
    await press(page, 'Alt+Shift+ArrowLeft');
    await until(page, "window.fixture.stored('controlOrder')?.[0] === 'terminal'");
    const afterBack = await saves(page, 'controlOrder');
    await press(page, 'Alt+Shift+ArrowLeft'); // already first: clamped, no wrap
    await page.evaluate(() => new Promise((resolve) => setTimeout(resolve, 150)));
    assert.equal(await saves(page, 'controlOrder'), afterBack, 'a clamped press writes nothing');
    assert.equal((await controlOrder(page))[0], 'terminal');

    // Plain arrows never reorder.
    await press(page, 'ArrowRight');
    await page.evaluate(() => new Promise((resolve) => setTimeout(resolve, 100)));
    assert.equal(await saves(page, 'controlOrder'), afterBack);

    // Persistence: move once more, reload, the new order is restored from the Rust-owned section.
    await page.focus('[aria-label="Open persistent terminal"]');
    await press(page, 'Alt+Shift+ArrowRight');
    await until(page, "window.fixture.stored('controlOrder')?.[1] === 'terminal'");
    await open(page, base, 'top');
    await until(page, "document.querySelectorAll('[data-top-bar-control]').length === 7");
    assert.deepEqual(await controlOrder(page), ['command', 'terminal', 'tray', 'mic', 'processes', 'sound', 'snip']);
  });
});

test('pinned folders: Alt+Shift+Arrow sends reorder_pinned_stack_folders and keeps focus on the moved pin', async () => {
  await withFixture('bar-keyboard-reorder', 'pins', { contextOptions: { viewport: { width: 1100, height: 200 } } }, async ({ page, base }) => {
    await open(page, base, 'top');
    await until(page, "document.querySelectorAll('button[data-path]').length === 3");
    await page.focus('[aria-label="Open pinned folder Beta"]');
    await press(page, 'Alt+Shift+ArrowLeft');
    await until(page, "window.fixture.calls('reorder_pinned_stack_folders').length === 1");
    assert.deepEqual(await page.evaluate(() => window.fixture.calls('reorder_pinned_stack_folders')[0].args.orderedPaths), ['C:\\work\\beta', 'C:\\work\\alpha', 'C:\\work\\gamma']);
    await until(page, "document.querySelector('button[data-path]')?.textContent.trim() === 'Beta'");
    assert.deepEqual(await pinNames(page), ['Beta', 'Alpha', 'Gamma']);
    assert.equal(await active(page), 'Open pinned folder Beta');
    assert.match(await live(page), /Beta moved to position 1 of 3/);
    await press(page, 'Alt+Shift+ArrowLeft'); // clamped
    await page.evaluate(() => new Promise((resolve) => setTimeout(resolve, 150)));
    assert.equal(await page.evaluate(() => window.fixture.calls('reorder_pinned_stack_folders').length), 1);
    assert.equal(await active(page), 'Open pinned folder Beta');
  });
});

test('task groups: Alt+Shift+Arrow reorders the strip, keeps focus and announces; plain arrows only move focus', async () => {
  await withFixture('bar-keyboard-reorder', 'task-groups', { contextOptions: { viewport: { width: 1100, height: 120 } } }, async ({ page, base }) => {
    await open(page, base, 'bottom');
    await until(page, "document.querySelectorAll('[data-task-group-key]').length === 3");
    await page.focus('button.task-button:has-text("Doc Alpha")');
    await press(page, 'Alt+Shift+ArrowRight');
    await until(page, "Array.from(document.querySelectorAll('[data-task-group-key]')).some((n) => n.getAttribute('aria-label').startsWith('Alpha') && getComputedStyle(n).order === '1')");
    assert.deepEqual(await groupOrder(page), ['Beta', 'Alpha', 'Gamma']);
    assert.match(await active(page), /Doc Alpha/);
    assert.match(await live(page), /Alpha moved to position 2 of 3/);
    await press(page, 'ArrowRight');
    assert.match(await active(page), /Doc Gamma/, 'plain arrow moves focus along the strip');
    assert.deepEqual(await groupOrder(page), ['Beta', 'Alpha', 'Gamma']);
  });
});

/** Visible, non-colour-only active cue: a pseudo-element or descendant with real size and a painted background. */
const indicatorProbe = (selector) => `(() => {
  const el = document.querySelector(${JSON.stringify(selector)});
  if (!el) return { found: false };
  const painted = (s) => s.backgroundColor !== 'rgba(0, 0, 0, 0)' && s.backgroundColor !== 'transparent' && Number(s.opacity) > 0;
  const size = (s) => ({ w: parseFloat(s.width) || 0, h: parseFloat(s.height) || 0 });
  const cues = [];
  for (const pseudo of ['::before', '::after']) {
    const s = getComputedStyle(el, pseudo);
    const { w, h } = size(s);
    if (s.content !== 'none' && s.display !== 'none' && w >= 8 && h >= 2 && painted(s)) cues.push({ kind: pseudo, w, h });
  }
  for (const child of el.querySelectorAll('.task-active-indicator, [data-task-active-indicator]')) {
    const r = child.getBoundingClientRect();
    if (r.width >= 8 && r.height >= 2 && painted(getComputedStyle(child))) cues.push({ kind: 'element', w: r.width, h: r.height });
  }
  return { found: true, cues };
})()`;

test('VIS-17 active task: aria-current on the foreground tile only, marked by fill with no underline indicator', async () => {
  await withFixture('bar-keyboard-reorder', 'active-state', { contextOptions: { viewport: { width: 1100, height: 120 } } }, async ({ page, base }) => {
    await open(page, base, 'bottom');
    await until(page, "document.querySelectorAll('.task-button').length === 3");
    const state = await page.evaluate(() => Object.fromEntries(Array.from(document.querySelectorAll('.task-button')).map((b) => [b.textContent.trim().split(/\s+/)[1] ?? b.textContent.trim(), b.getAttribute('aria-current')])));
    assert.deepEqual(state, { Alpha: null, Beta: 'true', Gamma: null });
    const activeCues = await page.evaluate(indicatorProbe('.task-button.task-button-active'));
    assert.ok(activeCues.found, 'active tile rendered');
    assert.deepEqual(activeCues.cues, [], 'active tile carries no underline indicator (user removed it)');
    const idleCues = await page.evaluate(indicatorProbe('.task-button:not(.task-button-active)'));
    assert.deepEqual(idleCues.cues, [], 'inactive tiles carry no active indicator');
    const fills = await page.evaluate(() => ['.task-button.task-button-active', '.task-button:not(.task-button-active)']
      .map((s) => getComputedStyle(document.querySelector(s)).backgroundColor));
    assert.notEqual(fills[0], fills[1], 'active tile still differs from idle tiles by fill');
  });
});
