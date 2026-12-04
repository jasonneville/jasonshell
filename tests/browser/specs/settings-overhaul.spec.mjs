import assert from 'node:assert/strict';
import test from 'node:test';
import { useBrowser, withFixture } from '../support/harness.mjs';

// Settings overhaul wave 1 journey: the production Settings surface with mocked native IPC. Sidebar navigation,
// registry search with an inline toggle, jump-and-highlight, the Escape order and the narrow-viewport rail.
// Contract: docs/plans/settings-overhaul-contract.md sections 2-3.
useBrowser();

const PAGES = ['Get started', 'Appearance', 'Bars & clock', 'Shortcuts', 'Speech', 'Search', 'Automation', 'Updates & power', 'Advanced'];
const wait = (page, source, arg) => page.waitForFunction(source, arg, { timeout: 10_000 });
const ledger = (page, command) => page.evaluate((name) => window.overhaulFixture.ledger.filter((entry) => entry.command === name), command);

async function open(page, base) {
  await page.goto(base);
  await wait(page, '!!window.overhaulFixture && !!document.querySelector("nav[aria-label=\\"Settings sections\\"]")');
  // Settings are loaded once the (hidden) Search page switch is enabled.
  await wait(page, '(() => { const s = document.querySelector("section[data-settings-page=search] [role=switch]"); return !!s && !s.disabled; })()');
}

const nav = (page) => page.getByRole('navigation', { name: 'Settings sections' });
const pageButton = (page, label) => nav(page).getByRole('button', { name: new RegExp(`^${label.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}(?![\\w&])`) });
const current = (page) => page.evaluate(() => document.querySelector('nav[aria-label="Settings sections"] [aria-current="page"]')?.textContent?.trim() ?? null);

test('Settings overhaul journey: sidebar, search, inline toggle, highlight, Escape order', async () => {
  await withFixture('settings-overhaul', 'journey', {}, async ({ page, base }) => {
    await open(page, base);

    // Sidebar: nine pages, Appearance current, only its section visible.
    for (const label of PAGES) await pageButton(page, label).waitFor({ timeout: 10_000 });
    assert.match(await current(page), /^Appearance/);
    assert.equal(await page.locator('section[data-settings-page]').count(), 9);
    assert.equal(await page.locator('section[data-settings-page]:not([hidden])').count(), 1);

    // Appearance -> Shortcuts -> Appearance.
    await pageButton(page, 'Shortcuts').click();
    assert.match(await current(page), /^Shortcuts/);
    assert.equal(await page.locator('section[data-settings-page="shortcuts"]').evaluate((el) => el.hidden), false);
    assert.equal(await page.locator('section[data-settings-page="appearance"]').evaluate((el) => el.hidden), true);
    await page.getByRole('button', { name: 'Capture Search shortcut' }).waitFor({ timeout: 10_000 });
    await pageButton(page, 'Appearance').click();
    assert.match(await current(page), /^Appearance/);
    assert.equal(await page.locator('section[data-settings-page="appearance"]').evaluate((el) => el.hidden), false);

    // Chrome: no Done, Exit in the nav, Reset presentation in Appearance.
    assert.equal(await page.getByRole('button', { name: 'Done', includeHidden: true }).count(), 0);
    await nav(page).getByRole('button', { name: 'Exit JasonShell' }).waitFor({ timeout: 10_000 });
    await page.locator('section[data-settings-page="appearance"]').getByRole('button', { name: 'Reset presentation' }).waitFor({ timeout: 10_000 });

    // Ctrl+F focuses search; "clipboard" lists results with a breadcrumb and a count.
    await page.keyboard.press('Control+f');
    const search = page.getByRole('searchbox', { name: 'Search settings' });
    assert.equal(await search.evaluate((el) => el === document.activeElement), true);
    await page.keyboard.type('clipboard');
    const list = page.getByRole('listbox', { name: 'Settings results' });
    await list.waitFor({ timeout: 10_000 });
    const clipboard = list.getByRole('option').filter({ hasText: 'Search & automation › Search › Clipboard history' });
    assert.equal(await clipboard.count(), 1);
    assert.match(await page.locator('body').innerText(), /\b\d+ results?\b/);

    // Inline toggle saves through save_shell_settings.
    assert.equal(await page.evaluate(() => window.overhaulFixture.settings().search?.clipboardHistory ?? false), false);
    await clipboard.getByRole('switch', { name: /Clipboard history/ }).click();
    await wait(page, 'window.overhaulFixture.ledger.some((x) => x.command === "save_shell_settings")');
    assert.equal(await page.evaluate(() => window.overhaulFixture.settings().search.clipboardHistory), true);
    assert.equal((await ledger(page, 'hide_settings_panel')).length, 0);

    // Jump to a non-inline result: the page switches and the row is highlighted.
    const target = await page.evaluate(() => {
      const entry = window.overhaulFixture.registry.find((item) => item.page === 'shortcuts' && !item.inline);
      return { id: entry.id, label: entry.label };
    });
    await search.fill(target.label);
    await list.waitFor({ timeout: 10_000 });
    await list.getByRole('option').filter({ hasText: target.label }).first().click();
    await wait(page, (id) => document.querySelector(`[data-setting-id="${id}"]`)?.getAttribute('data-highlighted') === 'true', target.id);
    assert.match(await current(page), /^Shortcuts/);

    // Escape: clear the search first, then close the panel through the hide IPC.
    await search.focus();
    await page.keyboard.press('Escape');
    assert.equal(await search.inputValue(), '');
    assert.equal((await ledger(page, 'hide_settings_panel')).length, 0);
    await page.keyboard.press('Escape');
    await wait(page, 'window.overhaulFixture.ledger.some((x) => x.command === "hide_settings_panel")');
    assert.equal((await ledger(page, 'hide_settings_panel')).length, 1);
  });
});

test('Settings overhaul rail: 600px viewport keeps named page buttons and Exit', async () => {
  await withFixture('settings-overhaul', 'rail', { contextOptions: { viewport: { width: 600, height: 700 } } }, async ({ page, base }) => {
    await open(page, base);
    for (const label of PAGES) await pageButton(page, label).waitFor({ timeout: 10_000 });
    await nav(page).getByRole('button', { name: 'Exit JasonShell' }).waitFor({ timeout: 10_000 });
    const box = await nav(page).boundingBox();
    assert.ok(box && box.width <= 80, `rail is narrow (${box?.width}px)`);
    for (const label of PAGES) {
      const button = pageButton(page, label);
      assert.ok(await button.getAttribute('title'), `${label} has a title tooltip`);
      const rect = await button.boundingBox();
      assert.ok(rect && rect.width > 0 && rect.height > 0, `${label} is rendered`);
    }
    await pageButton(page, 'Search').click();
    assert.match(await current(page), /^Search/);
  });
});

// Wave 2 (contract section 6): page journeys in the production surface.
const section = (page, id) => page.locator(`section[data-settings-page="${id}"]`);

test('Settings overhaul Shortcuts: Keymap key click filters the list, then List view', async () => {
  await withFixture('settings-overhaul', 'shortcuts', {}, async ({ page, base }) => {
    await open(page, base);
    await pageButton(page, 'Shortcuts').click();
    const shortcuts = section(page, 'shortcuts');
    await shortcuts.getByRole('group', { name: 'Keyboard map' }).waitFor({ timeout: 10_000 });
    const keymap = shortcuts.getByRole('group', { name: 'Shortcut view' }).getByRole('button', { name: 'Keymap' });
    assert.equal(await keymap.getAttribute('aria-pressed'), 'true');

    const key = shortcuts.getByRole('group', { name: 'Keyboard map' }).getByRole('button', { name: /^1(?!\w)/ });
    assert.equal(await key.getAttribute('data-bound'), 'true');
    await key.click();
    assert.equal(await key.getAttribute('aria-pressed'), 'true');

    await shortcuts.getByRole('group', { name: 'Shortcut view' }).getByRole('button', { name: 'List' }).click();
    const table = shortcuts.getByRole('table', { name: 'Shortcut list' });
    await table.waitFor({ timeout: 10_000 });
    assert.equal(await table.getByRole('row').filter({ has: page.getByRole('cell') }).count(), 1);
    assert.match(await table.innerText(), /Alt\+1/);

    // Clearing the key filter restores the full list.
    await shortcuts.getByRole('group', { name: 'Shortcut view' }).getByRole('button', { name: 'Keymap' }).click();
    await key.click();
    assert.equal(await key.getAttribute('aria-pressed'), 'false');
    await shortcuts.getByRole('group', { name: 'Shortcut view' }).getByRole('button', { name: 'List' }).click();
    assert.ok(await table.getByRole('row').filter({ has: page.getByRole('cell') }).count() > 1);
    assert.equal((await ledger(page, 'hide_settings_panel')).length, 0);
  });
});

test('Settings overhaul Search: plugin drawer closes on Escape without closing the panel', async () => {
  await withFixture('settings-overhaul', 'drawer', {}, async ({ page, base }) => {
    await open(page, base);
    await pageButton(page, 'Search').click();
    const trigger = section(page, 'search').getByRole('button', { name: 'Details for Work tools' });
    await trigger.waitFor({ timeout: 10_000 });
    await trigger.focus();
    await trigger.click();
    const dialog = page.getByRole('dialog', { name: 'Work tools' });
    await dialog.waitFor({ timeout: 10_000 });
    assert.equal(await dialog.getAttribute('aria-modal'), 'true');
    assert.match(await dialog.innerText(), /broken\.json/);

    await page.keyboard.press('Escape');
    await dialog.waitFor({ state: 'detached', timeout: 10_000 });
    assert.equal(await trigger.evaluate((el) => el === document.activeElement), true);
    assert.equal((await ledger(page, 'hide_settings_panel')).length, 0);

    await page.keyboard.press('Escape');
    await wait(page, 'window.overhaulFixture.ledger.some((x) => x.command === "hide_settings_panel")');
  });
});

test('Settings overhaul Appearance: pick a theme card', async () => {
  await withFixture('settings-overhaul', 'theme-card', {}, async ({ page, base }) => {
    await open(page, base);
    const appearance = section(page, 'appearance');
    const themes = appearance.getByRole('radiogroup', { name: 'Themes' });
    await themes.waitFor({ timeout: 10_000 });
    assert.equal(await themes.getByRole('radio', { name: /^Base Dark/ }).getAttribute('aria-checked'), 'true');
    await themes.getByRole('radio', { name: /^Base Light/ }).click();
    await wait(page, 'JSON.parse(localStorage.getItem("jasonshell.themes.v1")||"null")?.selectedId==="base-light"');
    assert.equal(await page.evaluate(() => document.documentElement.dataset.theme), 'base-light');
    assert.equal(await themes.getByRole('radio', { name: /^Base Light/ }).getAttribute('aria-checked'), 'true');

    // Family filter narrows the cards.
    await appearance.getByRole('radiogroup', { name: 'Theme family' }).getByRole('radio', { name: /^Dark/ }).click();
    assert.equal(await themes.getByRole('radio', { name: /^Base Light/ }).count(), 0);
    assert.ok(await themes.getByRole('radio', { name: /^Base Dark/ }).count() > 0);
  });
});
