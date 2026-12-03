import assert from 'node:assert/strict';
import test from 'node:test';
import { useBrowser, withFixture } from '../support/harness.mjs';

// Phases 4-6 of the Quick Commands redesign in Chromium (mocked IPC, tests/browser/quick-command-inputs/main.ts): the
// mockup "Publish release" journey. Author three inputs in Edit (tag text required, title text default "JasonShell",
// token secret env GH_TOKEN), watch a Rust-mirrored error refuse the save, save, Save and run, fill the form with the
// keyboard, assert the exact `run_quick_command` payload and the masked `inputs` transcript line. Base dark and light,
// plus the 375px form. Written RED before the implementation.
useBrowser();

const THEMES = ['base-dark', 'base-light'];
const SECRET = 'hunter2-plain';
const row = (page, id) => page.locator(`[data-command-id="${id}"] .command-select`);
const label = (page, text) => page.getByLabel(text, { exact: true });
const until = (page, expression, message) => page.waitForFunction(expression, undefined, { timeout: 5000 }).catch(() => { throw new Error(message); });
const focusedIs = (locator) => locator.evaluate((node) => node === document.activeElement);
const args = (page, command) => page.evaluate((name) => window.qcFixture.args(name), command);
async function open(page, base, theme, query = '', width = 760, height = 700) {
  await page.setViewportSize({ width, height });
  await page.goto(`${base}index.html?theme=${theme}${query}`);
  await page.waitForFunction("document.documentElement.dataset.ready === 'true'");
  await row(page, 'publish').waitFor({ state: width < 400 ? 'attached' : 'visible' });
}
/** Press a button with the keyboard only: focus it, then Enter. */
async function activate(locator) { await locator.focus(); await locator.press('Enter'); }
/** Replace the contents of a focused text field using the keyboard. */
async function typeOver(page, text) { await page.keyboard.press('Control+a'); await page.keyboard.type(text); }

for (const theme of THEMES) {
  test(`Publish release journey ${theme}: author inputs, refuse a bad save, save, Save and run, fill the form, exact payload, masked inputs line`, async () => {
    await withFixture('quick-command-inputs', `journey-${theme}`, {}, async ({ page, base }) => {
      await open(page, base, theme);
      await row(page, 'publish').focus();
      await page.keyboard.press('Space');
      await page.keyboard.press('Control+e');
      const commandsField = page.getByRole('textbox', { name: /^Commands/ });
      await page.getByRole('textbox', { name: 'Label', exact: true }).waitFor();
      const section = page.getByRole('group', { name: 'Inputs asked before each run' });
      await section.waitFor();

      // Input 1: tag (text, required, max 64). Keyboard fills Name > Label > Kind > Required > Max length.
      await activate(page.getByRole('button', { name: 'Add input' }));
      assert.equal(await focusedIs(label(page, 'Input 1 name')), true, 'Add input focuses the new Name field');
      await page.keyboard.type('tag');
      await page.keyboard.press('Tab'); await page.keyboard.type('Release tag');
      await page.keyboard.press('Tab'); // Kind stays Text
      await page.keyboard.press('Tab'); await page.keyboard.press('Space'); // Required
      await page.keyboard.press('Tab'); await page.keyboard.type('64');
      assert.equal(await label(page, 'Input 1 required').isChecked(), true);

      // {title} is used in the command but not declared: Ctrl+S is refused by the Rust-mirrored validation.
      await page.keyboard.press('Control+s');
      const alert = page.getByRole('alert');
      await alert.waitFor();
      assert.equal(await focusedIs(alert), true, `${theme}: the validation summary takes focus`);
      assert.match(await alert.textContent(), /unknown placeholder '\{title\}'/i);
      assert.equal(await page.evaluate("window.qcFixture.count('save_quick_commands_settings')"), 0, 'a refused save must not call IPC');
      // The link focuses the bad field, which is tied to its error.
      await alert.getByRole('link').first().press('Enter');
      assert.equal(await focusedIs(commandsField), true, 'summary link focuses Commands');
      assert.equal(await commandsField.getAttribute('aria-invalid'), 'true');
      const described = await commandsField.evaluate((node) => node.getAttribute('aria-describedby').split(/\s+/u).map((id) => document.getElementById(id)?.textContent ?? '').join(' '));
      assert.match(described, /\{title\}/);

      // Quick fix "Declare {title}" adds row 2 named title.
      await activate(page.getByRole('button', { name: 'Declare {title}' }));
      assert.equal(await label(page, 'Input 2 name').inputValue(), 'title');
      assert.equal(await commandsField.inputValue(), 'gh release create {tag} --title "{title}" --generate-notes', 'the command text is untouched');
      await label(page, 'Input 2 label').focus(); await typeOver(page, 'Release title');
      await page.keyboard.press('Tab'); await page.keyboard.press('Tab'); await page.keyboard.press('Tab'); // Kind, Required, Max length
      await page.keyboard.type('128');
      await page.keyboard.press('Tab'); await page.keyboard.type('JasonShell'); // Default

      // Input 3: token (secret, required, env GH_TOKEN, max 256).
      await activate(page.getByRole('button', { name: 'Add input' }));
      await page.keyboard.type('token');
      await page.keyboard.press('Tab'); await page.keyboard.type('GitHub token');
      await label(page, 'Input 3 kind').selectOption('secret');
      await label(page, 'Input 3 required').focus(); await page.keyboard.press('Space');
      await label(page, 'Input 3 max length').focus(); await page.keyboard.type('256');
      await label(page, 'Input 3 env var name').focus(); await page.keyboard.type('GH_TOKEN');
      assert.equal(await label(page, 'Input 3 env var name').getAttribute('placeholder'), 'JS_INPUT_TOKEN');

      // "Will run": env block separate from the command line, secret masked.
      const preview = page.getByRole('region', { name: 'Will run' });
      assert.match(await preview.locator('[data-env-name="GH_TOKEN"]').textContent(), /••••/);
      assert.match(await preview.locator('[data-env-name="JS_INPUT_TITLE"]').textContent(), /JasonShell/);
      assert.equal((await preview.locator('[data-run-line]').allTextContents()).map((text) => text.trim()).join('\n'), 'gh release create ${env:JS_INPUT_TAG} --title "${env:JS_INPUT_TITLE}" --generate-notes');

      await page.keyboard.press('Control+s');
      await until(page, "window.qcFixture.count('save_quick_commands_settings') === 1", `${theme}: Ctrl+S must save once valid`);
      assert.deepEqual((await page.evaluate('window.qcFixture.saved()')).find((item) => item.id === 'publish').inputs, [
        { kind: 'text', name: 'tag', label: 'Release tag', required: true, maxLength: 64 },
        { kind: 'text', name: 'title', label: 'Release title', required: false, maxLength: 128, default: 'JasonShell' },
        { kind: 'secret', name: 'token', label: 'GitHub token', required: true, maxLength: 256, env: 'GH_TOKEN' }
      ]);
      assert.equal(await page.evaluate("window.qcFixture.count('run_quick_command')"), 0);

      // Save and run opens the form instead of running; focus lands on the first empty required field.
      await page.keyboard.press('Control+Enter');
      const dialog = page.getByRole('dialog', { name: 'Run Publish release' });
      await dialog.waitFor();
      assert.equal(await page.evaluate("window.qcFixture.count('run_quick_command')"), 0, 'the form precedes the run');
      assert.equal(await focusedIs(label(page, 'Release tag').or(dialog.getByLabel(/^Release tag/))), true, `${theme}: first empty required field is focused`);

      // Escape cancels back to Edit with focus on Save and run.
      await page.keyboard.press('Escape');
      await dialog.waitFor({ state: 'detached' });
      assert.equal(await page.getByRole('button', { name: 'Save and run' }).evaluate((node) => node === document.activeElement), true);
      assert.equal(await page.evaluate("window.qcFixture.count('hide_command_panel')"), 0);

      // Reopen, and fill with the keyboard only: tag, title (prefilled default), token.
      await page.keyboard.press('Control+Enter');
      await dialog.waitFor();
      await page.keyboard.type('v0.42.1');
      await page.keyboard.press('Tab');
      assert.equal(await page.evaluate('document.activeElement.value'), 'JasonShell', 'the default prefills the title');
      await page.keyboard.press('End'); await page.keyboard.type(' 0.42.1');
      await page.keyboard.press('Tab');
      assert.equal(await page.evaluate('document.activeElement.type'), 'password');
      await page.keyboard.type(SECRET);
      assert.match(await dialog.textContent(), /7\/64/);
      assert.match(await dialog.textContent(), /17\/128/);
      assert.equal((await dialog.textContent()).includes(SECRET), false, 'the secret is never rendered as text');
      await page.keyboard.press('Control+Enter');
      await until(page, "window.qcFixture.count('run_quick_command') === 1", `${theme}: Ctrl+Enter must run`);
      assert.deepEqual(await args(page, 'run_quick_command'), [{ request: { id: 'publish', inputs: [
        { name: 'tag', value: 'v0.42.1' }, { name: 'title', value: 'JasonShell 0.42.1' }, { name: 'token', value: SECRET }
      ] } }]);
      await dialog.waitFor({ state: 'detached' });

      // The transcript's inputs line is masked, inert text; the secret appears in no other IPC call or on screen.
      const inputsLine = page.locator('#command-panel-output [data-kind="inputs"]');
      await inputsLine.waitFor();
      const text = await inputsLine.textContent();
      assert.match(text, /JS_INPUT_TAG=v0\.42\.1/);
      assert.match(text, /JS_INPUT_TITLE=JasonShell 0\.42\.1/);
      assert.match(text, /GH_TOKEN=\[secret\]/);
      assert.equal(await inputsLine.locator('button, input, textarea, a').count(), 0);
      assert.equal(await page.getByRole('region', { name: 'Backend input required' }).count(), 0);
      assert.equal((await page.evaluate('document.body.innerText')).includes(SECRET), false);
      const leaks = await page.evaluate((secret) => window.qcFixture.calls.filter((call) => JSON.stringify(call.args ?? null).includes(secret)).map((call) => call.command), SECRET);
      assert.deepEqual(leaks, ['run_quick_command']);
      assert.equal(await page.evaluate('document.documentElement.scrollWidth <= window.innerWidth'), true, 'no horizontal scroll');
    });
  });

  test(`the run form ${theme}: required field blocks Ctrl+Enter inline, trap, show/hide, Escape to the row, focus rings`, async () => {
    await withFixture('quick-command-inputs', `form-${theme}`, {}, async ({ page, base }) => {
      await open(page, base, theme, '&seed=inputs');
      await row(page, 'publish').focus();
      await page.keyboard.press('Enter');
      const dialog = page.getByRole('dialog', { name: 'Run Publish release' });
      await dialog.waitFor();
      const tag = dialog.getByLabel(/^Release tag/);
      assert.equal(await focusedIs(tag), true);
      // Ring is painted on the focused field in this theme.
      const paint = await tag.evaluate((node) => { const style = getComputedStyle(node); return { outline: style.outlineStyle !== 'none' && parseFloat(style.outlineWidth) > 0, shadow: style.boxShadow !== 'none', visible: node.matches(':focus-visible') }; });
      assert.ok(paint.visible && (paint.outline || paint.shadow), `${theme}: focused form field must paint a ring`);
      // Ctrl+Enter with the required tag and token empty is refused inline.
      await page.keyboard.press('Control+Enter');
      assert.equal(await page.evaluate("window.qcFixture.count('run_quick_command')"), 0);
      assert.equal(await tag.getAttribute('aria-invalid'), 'true');
      assert.ok((await tag.getAttribute('aria-describedby')).length > 0);
      assert.equal(await focusedIs(tag), true, 'focus stays on the first invalid field');
      // Show/hide toggle announces its state.
      const token = dialog.getByLabel(/^GitHub token/);
      await token.focus(); await page.keyboard.type(SECRET);
      const toggle = dialog.getByRole('button', { name: 'Show GitHub token' });
      await activate(toggle);
      assert.equal(await toggle.getAttribute('aria-pressed'), 'true');
      assert.equal(await token.getAttribute('type'), 'text');
      await activate(toggle);
      assert.equal(await token.getAttribute('type'), 'password');
      // Trap: Tab past the last control wraps to the first, Shift+Tab goes back.
      const stops = await dialog.evaluate((node) => [...node.querySelectorAll('input, button, textarea, select')].filter((item) => !item.disabled).length);
      for (let index = 0; index < stops + 1; index += 1) {
        await page.keyboard.press('Tab');
        assert.equal(await dialog.evaluate((node) => node.contains(document.activeElement)), true, `${theme}: focus must stay inside the form`);
      }
      // Escape cancels, focus returns to the row, the secret is gone on reopen, nothing hid or ran.
      await page.keyboard.press('Escape');
      await dialog.waitFor({ state: 'detached' });
      assert.equal(await focusedIs(row(page, 'publish')), true, 'focus returns to the command row');
      assert.equal(await page.evaluate("window.qcFixture.count('hide_command_panel')"), 0);
      await page.keyboard.press('Enter');
      await dialog.waitFor();
      assert.equal(await token.inputValue(), '', 'a cancelled secret is not kept');
      assert.equal(await page.evaluate("window.qcFixture.count('run_quick_command')"), 0);
    });
  });

  test(`a command without inputs runs at once with the id only ${theme}`, async () => {
    await withFixture('quick-command-inputs', `plain-${theme}`, {}, async ({ page, base }) => {
      await open(page, base, theme, '&seed=inputs');
      await row(page, 'lint').focus();
      await page.keyboard.press('Enter');
      await until(page, "window.qcFixture.count('run_quick_command') === 1", 'Lint must run immediately');
      assert.deepEqual(await args(page, 'run_quick_command'), [{ request: { id: 'lint' } }]);
      assert.equal(await page.getByRole('dialog', { name: /^Run / }).count(), 0);
    });
  });

  test(`narrow 375px ${theme}: the form stacks, stays inside the viewport and Run is reachable by keyboard`, async () => {
    await withFixture('quick-command-inputs', `narrow-${theme}`, {}, async ({ page, base }) => {
      await open(page, base, theme, '&seed=inputs', 375, 640);
      // Below 400px the list is a Select: choose the command, open Edit, then Ctrl+Enter saves and opens the form.
      await page.getByRole('combobox', { name: /command/i }).selectOption({ label: 'Publish release' });
      await page.keyboard.press('Control+e');
      await page.getByRole('textbox', { name: 'Label', exact: true }).waitFor();
      await page.keyboard.press('Control+Enter');
      const dialog = page.getByRole('dialog', { name: 'Run Publish release' });
      await dialog.waitFor();
      assert.equal(await page.evaluate('document.documentElement.scrollWidth <= window.innerWidth'), true, `${theme}: no horizontal scroll at 375px`);
      const fits = await dialog.evaluate((node) => [...node.querySelectorAll('input, button, select')].every((item) => { const box = item.getBoundingClientRect(); return box.width === 0 || (box.left >= 0 && box.right <= innerWidth); }));
      assert.equal(fits, true, `${theme}: every form control stays inside 375px`);
      const lefts = await dialog.evaluate((node) => [...node.querySelectorAll('input:not([type="hidden"])')].map((item) => Math.round(item.getBoundingClientRect().left)));
      assert.equal(new Set(lefts).size, 1, `${theme}: fields stack in one column`);
      const run = dialog.getByRole('button', { name: 'Run' });
      await run.focus();
      const reach = await run.evaluate((node) => { const box = node.getBoundingClientRect(); return box.bottom <= innerHeight + 1 && box.top >= 0 && box.right <= innerWidth; });
      assert.equal(reach, true, `${theme}: Run is on screen once focused`);
      await dialog.getByLabel(/^Release tag/).fill('v1');
      await dialog.getByLabel(/^GitHub token/).fill(SECRET);
      await run.press('Enter');
      await until(page, "window.qcFixture.count('run_quick_command') === 1", `${theme}: Run must submit at 375px`);
    });
  });
}

test('prompt bar: secret prompt toggle, counter, Ctrl+Shift+I and Declare as an input (base-dark)', async () => {
  await withFixture('quick-command-inputs', 'prompt-bar', {}, async ({ page, base }) => {
    await open(page, base, 'base-dark');
    // Run Lint, then let the fixture publish a pending secret request on it.
    await row(page, 'lint').focus();
    await page.keyboard.press('Enter');
    await until(page, "window.qcFixture.count('run_quick_command') === 1", 'Lint must run');
    await page.evaluate(() => window.qcFixture.askSecret?.('lint', 'Deploy token for staging:', 128));
    const bar = page.getByRole('region', { name: 'Backend input required' });
    await bar.waitFor();
    await row(page, 'lint').focus();
    await page.keyboard.press('Control+Shift+I');
    assert.equal(await bar.locator('input, textarea').first().evaluate((node) => node === document.activeElement), true, 'Ctrl+Shift+I focuses the prompt');
    await page.keyboard.type('abcde');
    assert.match(await bar.textContent(), /5\/128/);
    const toggle = bar.getByRole('button', { name: 'Show secret input' });
    await activate(toggle);
    assert.equal(await toggle.getAttribute('aria-pressed'), 'true');
    await bar.getByRole('button', { name: 'Declare as an input' }).click();
    await page.getByRole('tab', { name: 'Edit', selected: true }).waitFor();
    assert.equal(await label(page, 'Input 1 kind').inputValue(), 'secret');
    assert.equal(await label(page, 'Input 1 name').inputValue(), 'deploy_token_for_staging');
    assert.equal(await page.evaluate("window.qcFixture.count('save_quick_commands_settings')"), 0);
  });
});
