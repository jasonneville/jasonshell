import assert from 'node:assert/strict';
import test from 'node:test';
import { useBrowser, withFixture } from '../support/harness.mjs';

// Phase 3 of the Quick Commands console redesign: keyboard-only journeys through the real CommandPanelSurface in
// Chromium (mocked IPC, tests/browser/quick-command-console/main.ts). Output | History | Edit tabs, Ctrl+E / Ctrl+S /
// Ctrl+Enter, the unsaved-changes dialog, F2 rename, "+" New, Escape layering, base-dark + base-light, and the
// <600px layout where the list becomes a Select. Written RED before the implementation.
useBrowser();

const THEMES = ['base-dark', 'base-light'];
const row = (page, id) => page.locator(`[data-command-id="${id}"] .command-select`);
const hides = (page) => page.evaluate("window.qcFixture.count('hide_command_panel')");
const saved = (page) => page.evaluate('window.qcFixture.saved()');
const active = (page) => page.evaluate(`(() => { const a = document.activeElement; return { tag: a?.tagName, name: a?.getAttribute('aria-label') ?? a?.textContent?.trim() ?? '' }; })()`);
const focusedIs = (page, locator) => locator.evaluate((node) => node === document.activeElement);
const polite = (page) => page.evaluate(`[...document.querySelectorAll('[aria-live="polite"]')].map((node) => node.textContent).join(' | ')`);
async function open(page, base, theme, width = 760, height = 520, rowState = 'visible') {
  await page.setViewportSize({ width, height });
  await page.goto(`${base}index.html?theme=${theme}`);
  await page.waitForFunction("document.documentElement.dataset.ready === 'true'");
  // In the narrow layout the row list is replaced by a Select: the row stays in the DOM but is not visible.
  await row(page, 'alpha').waitFor({ state: rowState });
}
async function until(page, expression, message) {
  await page.waitForFunction(expression, undefined, { timeout: 5000 }).catch(() => { throw new Error(message); });
}

for (const theme of THEMES) {
  test(`keyboard-only journey ${theme}: Ctrl+E, dirty Esc dialog, Save and switch, F2 rename, new command, Ctrl+S, Ctrl+Enter, Esc to close`, async () => {
    await withFixture('quick-command-console', theme, {}, async ({ page, base }) => {
      await open(page, base, theme);
      assert.deepEqual(await page.getByRole('tab').allTextContents(), ['Output', 'History', 'Edit'], `${theme}: tab order`);
      assert.equal(await page.getByRole('tab', { name: 'Output' }).getAttribute('aria-selected'), 'true');
      assert.equal(await page.locator('#command-panel-output[role="tabpanel"]').count(), 1);

      // Ctrl+E from the row opens Edit with focus in Label.
      await row(page, 'alpha').focus();
      await page.keyboard.press('Space');
      await page.keyboard.press('Control+e');
      const label = page.getByRole('textbox', { name: 'Label' });
      await label.waitFor();
      assert.equal(await focusedIs(page, label), true, 'Ctrl+E focuses Label');
      assert.equal(await label.inputValue(), 'Alpha');

      // Clean Esc closes to Output and returns focus to the row; the panel is not hidden.
      await page.keyboard.press('Escape');
      await page.getByRole('tab', { name: 'Output', selected: true }).waitFor();
      await until(page, "document.activeElement?.closest('[data-command-id=\"alpha\"]')", `${theme}: focus must return to the Alpha row`);
      assert.equal(await hides(page), 0);

      // Dirty Esc -> dialog; Keep editing has initial focus; Esc keeps editing and returns to Label.
      await page.keyboard.press('Control+e');
      await label.waitFor();
      await page.keyboard.press('End');
      await page.keyboard.type(' 2');
      await page.keyboard.press('Escape');
      const dialog = page.getByRole('alertdialog');
      await dialog.waitFor();
      assert.equal(await dialog.getAttribute('aria-modal'), 'true');
      assert.equal((await active(page)).name, 'Keep editing');
      // The backdrop dims and blocks the whole panel: the list row under the pointer is covered by the dialog layer.
      const covered = await row(page, 'beta').evaluate((node) => {
        const box = node.getBoundingClientRect();
        const hit = document.elementFromPoint(box.left + box.width / 2, box.top + box.height / 2);
        return Boolean(hit?.closest('[role="alertdialog"]') || hit?.parentElement?.querySelector('[role="alertdialog"]'));
      });
      assert.equal(covered, true, `${theme}: the dialog backdrop must cover the list`);
      await page.keyboard.press('Escape');
      await dialog.waitFor({ state: 'detached' });
      assert.equal(await focusedIs(page, label), true, 'Esc = Keep editing returns focus to Label');
      assert.equal(await label.inputValue(), 'Alpha 2');
      assert.equal(await hides(page), 0);

      // Switching command with a dirty draft: Space on Beta -> dialog; Tab, Tab, Enter = Save and switch.
      await row(page, 'beta').focus();
      await page.keyboard.press('Space');
      await dialog.waitFor();
      assert.equal((await active(page)).name, 'Keep editing');
      await page.keyboard.press('Tab');
      assert.equal((await active(page)).name, 'Discard');
      await page.keyboard.press('Tab');
      assert.equal((await active(page)).name, 'Save and switch');
      await page.keyboard.press('Enter');
      await dialog.waitFor({ state: 'detached' });
      await until(page, "document.querySelector('[data-command-id=\"beta\"]')?.getAttribute('data-selected') === 'true'", `${theme}: Beta must be selected after Save and switch`);
      assert.equal((await saved(page)).find((item) => item.id === 'alpha').label, 'Alpha 2');
      assert.equal(await page.evaluate("window.qcFixture.count('run_quick_command')"), 0, 'Save and switch never runs');

      // F2 rename of Beta: Enter saves a label-only change and focus returns to the row.
      await row(page, 'beta').focus();
      await page.keyboard.press('F2');
      const rename = page.locator('[data-command-id="beta"]').getByRole('textbox', { name: /rename/i });
      await rename.waitFor();
      assert.equal(await focusedIs(page, rename), true);
      await page.keyboard.press('Control+a');
      await page.keyboard.type('Beta renamed');
      await page.keyboard.press('Enter');
      await rename.waitFor({ state: 'detached' });
      await until(page, "window.qcFixture.saved().find((item) => item.id === 'beta')?.label === 'Beta renamed'", `${theme}: rename must be saved`);
      assert.equal((await saved(page)).find((item) => item.id === 'beta').targetPath, 'C:/fixture/beta.exe');
      assert.equal(await focusedIs(page, row(page, 'beta')), true, 'focus returns to the renamed row');
      // F2 then Esc cancels without saving.
      const savesBefore = await page.evaluate("window.qcFixture.count('save_quick_commands_settings')");
      await page.keyboard.press('F2');
      await rename.waitFor();
      await page.keyboard.type('zzz');
      await page.keyboard.press('Escape');
      await rename.waitFor({ state: 'detached' });
      assert.equal(await page.evaluate("window.qcFixture.count('save_quick_commands_settings')"), savesBefore);
      assert.equal(await hides(page), 0, 'Escape in rename must not hide the panel');

      // "+" New: Untitled row, Edit tab, focus in Label; Cancel removes it and focuses +.
      const create = page.getByRole('button', { name: 'Create command' });
      await create.focus();
      await page.keyboard.press('Enter');
      await label.waitFor();
      assert.equal(await focusedIs(page, label), true, 'new command focuses Label');
      assert.equal(await page.locator('.command-list').getByText('Untitled command').count(), 1);
      await page.getByRole('button', { name: 'Cancel command editing' }).click();
      assert.equal(await page.locator('.command-list').getByText('Untitled command').count(), 0);
      assert.equal(await focusedIs(page, create), true, 'Cancel returns focus to +');

      // Ctrl+S saves without running ("Saved"); Ctrl+Enter saves and runs ("Run started").
      await row(page, 'gamma').focus();
      await page.keyboard.press('Space');
      await page.keyboard.press('Control+e');
      await label.waitFor();
      await page.keyboard.press('End');
      await page.keyboard.type('!');
      await page.keyboard.press('Control+s');
      await until(page, "window.qcFixture.saved().find((item) => item.id === 'gamma')?.label === 'Gamma!'", `${theme}: Ctrl+S must save`);
      await until(page, "[...document.querySelectorAll('[aria-live=\"polite\"]')].some((node) => node.textContent.includes('Saved'))", `${theme}: Saved must be announced`);
      assert.equal(await page.evaluate("window.qcFixture.count('run_quick_command')"), 0);
      await page.keyboard.type('?');
      await page.keyboard.press('Control+Enter');
      await until(page, "window.qcFixture.count('run_quick_command') === 1", `${theme}: Ctrl+Enter must run`);
      assert.equal((await saved(page)).find((item) => item.id === 'gamma').label, 'Gamma!?');
      assert.deepEqual(await page.evaluate("window.qcFixture.calls.filter((call) => call.command === 'run_quick_command').map((call) => call.args)"), [{ request: { id: 'gamma' } }]);
      await page.getByRole('tab', { name: 'Output', selected: true }).waitFor();
      await page.getByText('fixture live output').first().waitFor();
      assert.match(await polite(page), /Run started/);

      // Nothing left to close: Escape hides the panel, once.
      await row(page, 'gamma').focus();
      await page.keyboard.press('Escape');
      await until(page, "window.qcFixture.count('hide_command_panel') === 1", `${theme}: Escape on an idle panel must hide it`);
    });
  });

  test(`focus rings and dialog are visible in ${theme}`, async () => {
    await withFixture('quick-command-console', `focus-${theme}`, {}, async ({ page, base }) => {
      await open(page, base, theme);
      await row(page, 'alpha').focus();
      await page.keyboard.press('Space');
      await page.keyboard.press('Control+e');
      await page.getByRole('textbox', { name: 'Label' }).waitFor();
      await page.keyboard.type('x');
      await page.keyboard.press('Escape');
      const keep = page.getByRole('button', { name: 'Keep editing' });
      await keep.waitFor();
      const paint = await keep.evaluate((node) => { const style = getComputedStyle(node); return { outline: style.outlineStyle !== 'none' && parseFloat(style.outlineWidth) > 0, shadow: style.boxShadow !== 'none', focusVisible: node.matches(':focus-visible') }; });
      assert.equal(paint.focusVisible, true);
      assert.ok(paint.outline || paint.shadow, `${theme}: Keep editing must paint a focus ring`);
      const rect = await page.locator('[role="alertdialog"]').boundingBox();
      const viewport = page.viewportSize();
      assert.ok(rect.x >= 0 && rect.y >= 0 && rect.x + rect.width <= viewport.width && rect.y + rect.height <= viewport.height, 'dialog fits the viewport');
      assert.equal(await page.evaluate('document.documentElement.scrollWidth <= window.innerWidth'), true, 'no horizontal page scroll');
    });
  });

  test(`narrow layout ${theme}: below 400px the list becomes a Select with a More actions menu; at the real 460px default it is the slim list`, async () => {
    await withFixture('quick-command-console', `narrow-${theme}`, {}, async ({ page, base }) => {
      // The native panel opens at 460 logical px: that must keep the slim list and not scroll horizontally.
      await open(page, base, theme, 460, 640);
      assert.equal(await page.locator('.command-list ul').isVisible(), true, `${theme}: 460px keeps the row list`);
      assert.equal(await page.getByRole('combobox', { name: /command/i }).isVisible(), false, `${theme}: no Select at 460px`);
      assert.equal(await page.evaluate('document.documentElement.scrollWidth <= window.innerWidth'), true, 'no horizontal scroll at 460px');
      assert.equal(await page.getByRole('button', { name: /more actions/i }).isVisible(), false, 'row menus stay on the rows at 460px');

      await page.setViewportSize({ width: 375, height: 640 });
      const select = page.getByRole('combobox', { name: /command/i });
      await select.waitFor();
      assert.equal(await page.locator('.command-list ul').isVisible(), false, `${theme}: the row list is replaced below 400px`);
      assert.equal(await page.evaluate('document.documentElement.scrollWidth <= window.innerWidth'), true, 'no horizontal scroll at 375px');
      await select.selectOption({ label: 'Beta' });
      await until(page, "document.querySelector('.command-panel')?.textContent.includes('Beta')", 'Select must pick Beta');
      await page.getByRole('tab', { name: 'Output', selected: true }).waitFor();

      // Row actions stay reachable: More actions beside the Select opens Rename / Duplicate / Delete for the selected command.
      const more = page.getByRole('button', { name: /more actions/i });
      await more.click();
      const menu = page.getByRole('menu');
      await menu.waitFor();
      for (const name of [/^rename/i, /duplicate/i, /^delete/i]) assert.equal(await menu.getByRole('menuitem', { name }).count(), 1, `${theme}: menu offers ${name}`);
      await menu.getByRole('menuitem', { name: /^delete/i }).click();
      const confirm = page.getByRole('alertdialog', { name: 'Confirm Delete' });
      await confirm.waitFor();
      await page.keyboard.press('Escape');
      await confirm.waitFor({ state: 'detached' });
      assert.equal(await page.evaluate("window.qcFixture.saved().length"), 3, 'cancelled delete removes nothing');

      // Edit stays reachable and its fields stay inside the viewport.
      await page.keyboard.press('Control+e');
      const label = page.getByRole('textbox', { name: 'Label' });
      await label.waitFor();
      assert.equal(await label.inputValue(), 'Beta');
      const fits = await page.evaluate(`[...document.querySelectorAll('#command-panel-edit input, #command-panel-edit textarea, #command-panel-edit select')].every((node) => { const box = node.getBoundingClientRect(); return box.width === 0 || (box.left >= 0 && box.right <= innerWidth); })`);
      assert.equal(fits, true, `${theme}: editor fields must stay inside 375px`);

      await page.setViewportSize({ width: 460, height: 640 });
      await until(page, "getComputedStyle(document.querySelector('.command-list ul')).display !== 'none'", 'the row list returns at 460px');
      assert.equal(await page.getByRole('combobox', { name: /command/i }).isVisible(), false, 'Select hidden at >=400px');
    });
  });
}
