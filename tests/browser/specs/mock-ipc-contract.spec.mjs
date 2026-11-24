import assert from 'node:assert/strict';
import test from 'node:test';
import { useBrowser, withFixture } from '../support/harness.mjs';

// Proves the shared typed mock (tests/support/mockIpc.ts) works behind the real @tauri-apps/api transport in a
// real browser: the production Calendar panel issues exactly the declared hide command for Escape and Close.
useBrowser();

test('calendar panel hides through the typed strict mock IPC (Escape and close button)', async () => {
  await withFixture('mock-ipc-contract', 'calendar-hide', {}, async ({ page, base }) => {
    await page.goto(`${base}index.html`);
    const dialog = page.getByRole('dialog', { name: 'Calendar and time' });
    await dialog.waitFor();
    await dialog.focus();
    await page.keyboard.press('Escape');
    await page.waitForFunction("window.mockIpcCalls.length === 1");
    await page.getByRole('button', { name: 'Close calendar' }).click();
    await page.waitForFunction("window.mockIpcCalls.length === 2");
    assert.deepEqual(await page.evaluate('window.mockIpcCalls.map((call) => call.command)'), ['hide_calendar_panel', 'hide_calendar_panel']);
  });
});
