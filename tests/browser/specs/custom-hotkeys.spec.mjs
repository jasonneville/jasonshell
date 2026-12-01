import assert from 'node:assert/strict';
import test from 'node:test';
import { resultsPath } from '../support/browser.mjs';
import { useBrowser, withFixture } from '../support/harness.mjs';

// Tier 3 item 4 (U) E2E: the custom-hotkey journey with TRUSTED keyboard input in a real browser.
// Production SettingsPanelSurface + app.css behind the typed mock IPC (tests/browser/custom-hotkeys/main.ts); an in-page stand-in for Rust
// models the capture lease, the registration outcome and the committed settings. Native RegisterHotKey, the message thread and real
// global key delivery are NOT covered here (Rust fixtures own them; live hotkey smoke needs explicit human consent).
useBrowser();

const matrix = [
  ['base-dark', 'no-preference', { width: 1100, height: 900 }],
  ['base-light', 'reduce', { width: 420, height: 900 }]
];

async function open(page, base, theme, query = '') {
  await page.goto(`${base}index.html${query}`);
  await page.evaluate((id) => { document.documentElement.dataset.theme = id; }, theme);
  await page.waitForFunction('window.customHotkeysFixture !== undefined', undefined, { timeout: 30_000 });
  const missing = await page.evaluate('window.customHotkeysFixture.missingCommands');
  assert.deepEqual(missing, [], `generated bindings lack ${missing.join(', ')}: run npm run bindings:generate after adding the commands`);
  // Settings is paged now: open Shortcuts through the sidebar (the rail keeps the same accessible names).
  await page.getByRole('navigation', { name: 'Settings sections' }).getByRole('button', { name: /^Shortcuts/ }).click();
  const region = page.getByRole('region', { name: 'Keyboard shortcuts' });
  await region.waitFor();
  await page.waitForFunction(() => !document.querySelector('[aria-label="Capture Search shortcut"]')?.hasAttribute('disabled'), undefined, { timeout: 30_000 });
  return region;
}

const names = (page) => page.evaluate('window.customHotkeysFixture.names()');
const committed = (page) => page.evaluate('window.customHotkeysFixture.committed()');
const lastSave = (page) => page.evaluate(() => {
  const saves = window.customHotkeysFixture.ledger.filter((entry) => entry.name === 'save_standard_hotkeys');
  return saves.at(-1)?.payload;
});

async function capture(page, region, name, chord) {
  const button = region.getByRole('button', { name });
  await button.click();
  await page.waitForFunction(() => window.customHotkeysFixture.names().includes('begin_standard_hotkey_capture'));
  // The key handler is armed once the lease acknowledgement is back: the status line switches to "Listening for ...".
  await page.waitForFunction(() => /Listening for/.test(document.body.textContent ?? ""));
  await page.keyboard.press(chord);
  await page.waitForFunction(({ label, text }) => document.querySelector(`[aria-label="${label}"]`)?.textContent?.includes(text), { label: name, text: chord });
}

for (const [theme, motion, viewport] of matrix) {
  test(`custom hotkey journey ${theme}/${motion}/${viewport.width}px: add, pick action and target, capture, save`, async () => {
    await withFixture('custom-hotkeys', `${theme}-${motion}`, { contextOptions: { reducedMotion: motion, viewport } }, async ({ page, base }) => {
      const region = await open(page, base, theme);
      await region.getByText('0 of 16').waitFor();

      await region.getByRole('button', { name: 'Add custom shortcut' }).click();
      const action = region.getByRole('combobox', { name: 'Action for custom shortcut 1' });
      await action.selectOption({ label: 'Run Quick Command' });
      const target = region.getByRole('combobox', { name: 'Target for custom shortcut 1' });
      await target.selectOption({ label: 'Deploy to Prod' });
      await capture(page, region, 'Capture custom shortcut 1', 'Alt+X');
      await page.screenshot({ path: resultsPath(`custom-hotkeys-${theme}-${motion}`, 'staged.png') }).catch(() => undefined);

      // Nothing is persisted until Save.
      assert.deepEqual((await committed(page)).customHotkeys, []);
      assert.ok(!(await names(page)).includes('save_standard_hotkeys'));

      // Layout and legibility of the new controls: no horizontal scroll, >= 12px text, >= 24px targets.
      const metrics = await page.evaluate(() => {
        const group = document.querySelector('[aria-labelledby="hotkeys-heading"]');
        const controls = [...group.querySelectorAll('button, select, input')].filter((node) => /custom shortcut|Add custom|Voice command/i.test(node.getAttribute('aria-label') ?? node.textContent ?? ''));
        return {
          overflow: document.documentElement.scrollWidth > document.documentElement.clientWidth,
          controls: controls.map((node) => ({ name: node.getAttribute('aria-label') ?? node.textContent.trim(), height: node.getBoundingClientRect().height, width: node.getBoundingClientRect().width, font: parseFloat(getComputedStyle(node).fontSize) })),
          running: document.getAnimations().filter((animation) => animation.playState === 'running').length
        };
      });
      assert.equal(metrics.overflow, false, 'no horizontal page scroll');
      assert.ok(metrics.controls.length >= 4, 'row controls are present');
      for (const control of metrics.controls) {
        assert.ok(control.height >= 24 && control.width >= 24, `${control.name}: target ${control.width}x${control.height} < 24px`);
        assert.ok(control.font >= 12, `${control.name}: text ${control.font}px < 12px`);
      }
      if (motion === 'reduce') assert.equal(metrics.running, 0, 'reduced motion leaves nothing animating');

      await region.getByRole('button', { name: 'Save shortcuts' }).click();
      await region.getByText('Shortcuts saved.').waitFor();
      const request = await lastSave(page);
      assert.equal(request.customHotkeys.length, 1);
      assert.deepEqual({ ...request.customHotkeys[0], id: typeof request.customHotkeys[0].id }, { id: 'string', binding: 'Alt+X', action: 'runQuickCommand', target: 'deploy-prod' });
      assert.deepEqual(Object.keys(request.hotkeys).sort(), ['processManager', 'quickCommands', 'search', 'settings', 'snipping', 'speechTranscription', 'stackBrowser', 'terminal']);
      // The capture lease was released before the save request left the renderer.
      const order = await names(page);
      assert.ok(order.lastIndexOf('end_standard_hotkey_capture') < order.indexOf('save_standard_hotkeys'), order.join(','));
      assert.equal((await committed(page)).customHotkeys[0].binding, 'Alt+X');
    });
  });
}

test('a chord another application owns fails the whole Save with a per-binding message and changes nothing', async () => {
  await withFixture('custom-hotkeys', 'registration-failure', {}, async ({ page, base }) => {
    const region = await open(page, base, 'base-dark');
    await page.evaluate("window.customHotkeysFixture.block('Alt+Y')");
    await region.getByRole('button', { name: 'Add custom shortcut' }).click();
    await region.getByRole('combobox', { name: 'Action for custom shortcut 1' }).selectOption({ label: 'Open Terminal' });
    await capture(page, region, 'Capture custom shortcut 1', 'Alt+Y');
    await region.getByRole('button', { name: 'Save shortcuts' }).click();
    const alert = region.getByRole('alert');
    await alert.waitFor();
    const text = await alert.textContent();
    assert.match(text, /Alt\+Y/);
    assert.match(text, /already in use/);
    assert.deepEqual((await committed(page)).customHotkeys, [], 'a failed Save must persist nothing');
    // The draft survives so the user can pick another chord and retry.
    assert.match(await region.getByRole('button', { name: 'Capture custom shortcut 1' }).textContent(), /Alt\+Y/);
    await capture(page, region, 'Capture custom shortcut 1', 'Alt+W');
    await region.getByRole('button', { name: 'Save shortcuts' }).click();
    await region.getByText('Shortcuts saved.').waitFor();
    assert.equal((await committed(page)).customHotkeys[0].binding, 'Alt+W');
  });
});

test('a duplicate of a standard chord is stopped in the renderer before any save request', async () => {
  await withFixture('custom-hotkeys', 'duplicate-standard', {}, async ({ page, base }) => {
    const region = await open(page, base, 'base-dark');
    await region.getByRole('button', { name: 'Add custom shortcut' }).click();
    await capture(page, region, 'Capture custom shortcut 1', 'Alt+X');
    await capture(page, region, 'Capture Search shortcut', 'Alt+X');
    await region.getByRole('button', { name: 'Save shortcuts' }).click();
    const message = region.getByText(/Duplicate shortcut/).first();
    await message.waitFor();
    const text = await message.textContent();
    assert.match(text, /Alt\+X/);
    assert.match(text, /Search/);
    assert.ok(!(await names(page)).includes('save_standard_hotkeys'), 'no save request may leave the renderer');
  });
});

test('a Windows-reserved chord cannot be captured', async () => {
  await withFixture('custom-hotkeys', 'reserved', {}, async ({ page, base }) => {
    const region = await open(page, base, 'base-dark');
    await region.getByRole('button', { name: 'Add custom shortcut' }).click();
    const button = region.getByRole('button', { name: 'Capture custom shortcut 1' });
    await button.click();
    await page.waitForFunction(() => window.customHotkeysFixture.names().includes('begin_standard_hotkey_capture'));
    await page.waitForFunction(() => /Listening for/.test(document.body.textContent ?? ''));
    await page.keyboard.press('Control+C');
    await region.getByText(/reserved by Windows/i).first().waitFor();
    assert.doesNotMatch(await button.textContent(), /Ctrl\+C/);
  });
});

test('the cap of sixteen disables Add at a phone width and a removal re-enables it', async () => {
  await withFixture('custom-hotkeys', 'cap', { contextOptions: { viewport: { width: 420, height: 900 } } }, async ({ page, base }) => {
    const region = await open(page, base, 'base-light', '?seed=16');
    await region.getByText('16 of 16').waitFor();
    const add = region.getByRole('button', { name: 'Add custom shortcut' });
    assert.equal(await add.isDisabled(), true);
    assert.equal(await page.evaluate(() => document.documentElement.scrollWidth > document.documentElement.clientWidth), false);
    await region.getByRole('button', { name: 'Remove custom shortcut 16' }).click();
    await region.getByText('15 of 16').waitFor();
    assert.equal(await add.isDisabled(), false);
    await region.getByRole('button', { name: 'Cancel' }).click();
    await region.getByText('16 of 16').waitFor();
  });
});

test('the voice command shortcut is a dedicated row that saves a target-less toggleVoiceCommand binding', async () => {
  await withFixture('custom-hotkeys', 'voice-row', {}, async ({ page, base }) => {
    const region = await open(page, base, 'base-dark');
    await capture(page, region, 'Capture Voice command shortcut', 'Alt+V');
    await region.getByRole('button', { name: 'Save shortcuts' }).click();
    await region.getByText('Shortcuts saved.').waitFor();
    const saved = (await committed(page)).customHotkeys;
    assert.equal(saved.length, 1);
    assert.deepEqual({ binding: saved[0].binding, action: saved[0].action, target: saved[0].target }, { binding: 'Alt+V', action: 'toggleVoiceCommand', target: null });
  });
});

test('every control of the custom shortcut editor is reachable and operable by keyboard alone', async () => {
  await withFixture('custom-hotkeys', 'keyboard', {}, async ({ page, base }) => {
    const region = await open(page, base, 'base-dark');
    const add = region.getByRole('button', { name: 'Add custom shortcut' });
    await add.focus();
    await page.keyboard.press('Enter');
    const action = region.getByRole('combobox', { name: 'Action for custom shortcut 1' });
    await action.waitFor();
    await page.keyboard.press('Tab');
    // Focus walks the row in DOM order: action -> (target) -> capture -> remove; none is skipped or trapped.
    const reached = new Set();
    for (let step = 0; step < 6; step += 1) {
      reached.add(await page.evaluate(() => document.activeElement?.getAttribute('aria-label') ?? ''));
      await page.keyboard.press('Tab');
    }
    assert.ok(reached.has('Capture custom shortcut 1'), [...reached].join(' | '));
    assert.ok(reached.has('Remove custom shortcut 1'), [...reached].join(' | '));
    await region.getByRole('button', { name: 'Remove custom shortcut 1' }).focus();
    await page.keyboard.press('Enter');
    await region.getByText('0 of 16').waitFor();
  });
});
