import assert from 'node:assert/strict';
import test from 'node:test';
import { useBrowser, withFixture } from '../support/harness.mjs';

// PRD-55 journey: the first-run tour and the hotkey cheat sheet in the production Settings surface with mocked native IPC.
// The mocked Rust UI-state document persists in localStorage, so `page.reload()` models the next app boot.
useBrowser();

const STEPS = ['The bars', 'Search', 'Stack Browser', 'Quick Commands & terminal', 'Speech', 'Snipping', 'Settings'];
const wait = (page, source, arg) => page.waitForFunction(source, arg, { timeout: 10_000 });
const DOC = '__mock_rust_ui_state_v1';

async function open(page, base) {
  await page.goto(base);
  await wait(page, '!!window.onboardingFixture && !!document.querySelector("nav[aria-label=\\"Settings sections\\"]")');
  // Settings and the UI-state snapshot are loaded once the (hidden) Search page switch is enabled.
  await wait(page, '(() => { const s = document.querySelector("section[data-settings-page=search] [role=switch]"); return !!s && !s.disabled; })()');
}
async function reopen(page, base) {
  await page.reload();
  await open(page, base);
}

const nav = (page) => page.getByRole('navigation', { name: 'Settings sections' });
const current = (page) => page.evaluate(() => document.querySelector('nav[aria-label="Settings sections"] [aria-current="page"]')?.textContent?.trim() ?? null);
const welcome = (page) => page.locator('section[data-settings-page="welcome"]');
const tour = (page) => welcome(page).getByRole('region', { name: 'Quick tour' });
const stepText = (page) => tour(page).getByRole('status').innerText();
const completedVersion = (page) => page.evaluate((key) => JSON.parse(localStorage.getItem(key) ?? 'null')?.sections?.preferences?.value?.onboarding?.completedVersion ?? null, DOC);
const waitCompleted = (page) => page.waitForFunction((key) => JSON.parse(localStorage.getItem(key) ?? 'null')?.sections?.preferences?.value?.onboarding?.completedVersion === 1, DOC, { timeout: 10_000 });
const searchFor = async (page, text) => {
  const search = page.getByRole('searchbox', { name: 'Search settings' });
  await search.fill(text);
  const list = page.getByRole('listbox', { name: 'Settings results' });
  await list.waitFor({ timeout: 10_000 });
  return list;
};

test('First run: lands on Get started, walks the whole tour with keyboard, Finish persists, next boot opens the default page', async () => {
  await withFixture('onboarding', 'finish', {}, async ({ page, base }) => {
    await open(page, base);
    assert.match(await current(page), /^Get started/);
    assert.equal(await welcome(page).evaluate((el) => el.hidden), false);
    assert.equal(await page.locator('section[data-settings-page="appearance"]').evaluate((el) => el.hidden), true);
    assert.equal(await completedVersion(page), null, 'nothing is marked complete before the user acts');

    await tour(page).getByRole('heading', { level: 3, name: STEPS[0] }).waitFor({ timeout: 10_000 });
    assert.match(await stepText(page), /Step 1 of 7/);
    assert.equal(await tour(page).getByRole('button', { name: 'Back' }).isDisabled(), true);
    assert.equal(await tour(page).getByRole('button', { name: 'Finish' }).count(), 0);

    // Drive the steps by keyboard: focus Next, press Enter.
    await tour(page).getByRole('button', { name: 'Next' }).focus();
    for (let index = 1; index < STEPS.length; index += 1) {
      await page.keyboard.press('Enter');
      await tour(page).getByRole('heading', { level: 3, name: STEPS[index] }).waitFor({ timeout: 10_000 });
      assert.match(await stepText(page), new RegExp(`Step ${index + 1} of 7`));
      if (index < STEPS.length - 1) {
        assert.equal(await tour(page).evaluate((el) => el.contains(document.activeElement)), true, `focus stays in the tour on step ${index + 1}`);
      }
    }
    // Last step: Finish replaces Next and holds focus.
    assert.equal(await tour(page).getByRole('button', { name: 'Next' }).count(), 0);
    const finish = tour(page).getByRole('button', { name: 'Finish' });
    await finish.waitFor({ timeout: 10_000 });
    assert.equal(await finish.evaluate((el) => el === document.activeElement), true, 'focus moved to Finish when Next went away');

    // Back works and is reversible.
    await tour(page).getByRole('button', { name: 'Back' }).click();
    assert.match(await stepText(page), /Step 6 of 7/);
    await tour(page).getByRole('button', { name: 'Next' }).click();

    assert.equal(await completedVersion(page), null, 'walking the steps alone does not complete the tour');
    await tour(page).getByRole('button', { name: 'Finish' }).click();
    await waitCompleted(page);
    assert.equal((await page.evaluate(() => window.onboardingFixture.ledger.filter((entry) => entry.command === 'hide_settings_panel'))).length, 0, 'the panel stays open');

    // Next boot: completed, so Settings opens on its normal default page.
    await reopen(page, base);
    assert.match(await current(page), /^Appearance/);
    assert.equal(await welcome(page).evaluate((el) => el.hidden), true);
    assert.equal(await completedVersion(page), 1);
  });
});

test('First run: Skip tour persists completion and the next boot opens the default page', async () => {
  await withFixture('onboarding', 'skip', {}, async ({ page, base }) => {
    await open(page, base);
    assert.match(await current(page), /^Get started/);
    await tour(page).getByRole('button', { name: 'Next' }).click();
    await tour(page).getByRole('button', { name: 'Skip tour' }).click();
    await waitCompleted(page);
    await reopen(page, base);
    assert.match(await current(page), /^Appearance/);
  });
});

test('Incomplete tour: lands on Get started once per boot; a later show does not move the user, a new boot lands again', async () => {
  await withFixture('onboarding', 'shown', {}, async ({ page, base }) => {
    await open(page, base);
    assert.match(await current(page), /^Get started/);
    await nav(page).getByRole('button', { name: /^Shortcuts(?![\w&])/ }).click();
    assert.match(await current(page), /^Shortcuts/);
    for (let attempt = 0; attempt < 2; attempt += 1) {
      await page.evaluate(() => window.onboardingFixture.emitShown());
      // Give a wrong jump the chance to happen, then require none did.
      await page.evaluate(() => new Promise((resolve) => setTimeout(resolve, 150)));
      assert.match(await current(page), /^Shortcuts/, 'a later show in the same boot leaves the user alone');
    }
    assert.equal(await completedVersion(page), null);

    // A new boot (reload) with the tour still incomplete lands on Get started once more.
    await reopen(page, base);
    assert.match(await current(page), /^Get started/);

    // Once completed, no boot or show lands there again.
    await tour(page).getByRole('button', { name: 'Skip tour' }).click();
    await waitCompleted(page);
    await nav(page).getByRole('button', { name: /^Shortcuts(?![\w&])/ }).click();
    await page.evaluate(() => window.onboardingFixture.emitShown());
    await page.evaluate(() => new Promise((resolve) => setTimeout(resolve, 150)));
    assert.match(await current(page), /^Shortcuts/);
  });
});

test('Cheat sheet tells the truth: rebound, unbound, inactive and custom hotkeys, plus fixed chords', async () => {
  await withFixture('onboarding', 'cheat-sheet', {}, async ({ page, base }) => {
    await open(page, base);
    const sheet = welcome(page).getByRole('region', { name: 'Keyboard shortcuts cheat sheet' });
    const table = sheet.getByRole('table', { name: 'Your shortcuts' });
    await table.waitFor({ timeout: 10_000 });
    assert.deepEqual(await table.getByRole('columnheader').allInnerTexts(), ['Action', 'Shortcut', 'Status']);
    const rows = await table.getByRole('row').evaluateAll((els) => els.filter((el) => el.querySelector('td')).map((el) => [...el.querySelectorAll('td')].map((td) => td.textContent.trim())));
    const byAction = Object.fromEntries(rows.map((row) => [row[0], row]));
    for (const action of ['Search', 'Terminal', 'Stack Browser', 'Speech transcription', 'Screen snipping', 'Process Manager', 'Settings', 'Quick Commands']) assert.ok(byAction[action], `${action} row`);
    assert.match(byAction.Search[1], /Alt\+X/);
    assert.doesNotMatch(byAction.Search[1], /Ctrl\+Space/, 'the rebound binding replaces the default');
    assert.match(byAction['Screen snipping'][1], /not set/i);
    assert.match(byAction.Terminal[2], /inactive/i);
    assert.doesNotMatch(byAction['Stack Browser'][2], /inactive/i);
    assert.match(byAction['Stack Browser'][1], /Alt\+1/);
    const custom = rows.find((row) => /Alt\+Shift\+T/.test(row[1]));
    assert.ok(custom, 'custom hotkey listed');
    assert.match(custom[0], /Terminal/);

    const fixed = (await sheet.getByRole('table', { name: 'Built-in shortcuts' }).innerText());
    assert.match(fixed, /Ctrl\+K/);
    assert.match(fixed, /Alt\+Shift\+Arrow/);
    assert.match(fixed, /Ctrl\+F/);
  });
});

test('Set up speech opens the Speech page; search jumps to the cheat sheet and Replay the tour restarts at step 1 without clearing completion', async () => {
  await withFixture('onboarding', 'jumps', {}, async ({ page, base }) => {
    await open(page, base);
    await welcome(page).getByRole('button', { name: 'Set up speech' }).click();
    assert.match(await current(page), /^Speech/);
    assert.equal(await page.locator('section[data-settings-page="speech"]').evaluate((el) => el.hidden), false);

    // Complete the tour first, so replay must not clear it.
    await nav(page).getByRole('button', { name: /^Get started/ }).click();
    await tour(page).getByRole('button', { name: 'Skip tour' }).click();
    await waitCompleted(page);

    await nav(page).getByRole('button', { name: /^Appearance/ }).click();
    let list = await searchFor(page, 'cheat sheet');
    await list.getByRole('option').filter({ hasText: 'Keyboard shortcuts cheat sheet' }).first().click();
    await wait(page, '(document.querySelector("nav[aria-label=\\"Settings sections\\"] [aria-current=page]")?.textContent ?? "").trim().startsWith("Get started")');

    // Advance, leave, then replay from search.
    for (let index = 0; index < 3; index += 1) await tour(page).getByRole('button', { name: 'Next' }).click();
    assert.match(await stepText(page), /Step 4 of 7/);
    await page.getByRole('searchbox', { name: 'Search settings' }).fill('');
    await nav(page).getByRole('button', { name: /^Advanced/ }).click();
    list = await searchFor(page, 'replay the tour');
    await list.getByRole('option').filter({ hasText: 'Replay the tour' }).first().click();
    await wait(page, '(document.querySelector("nav[aria-label=\\"Settings sections\\"] [aria-current=page]")?.textContent ?? "").trim().startsWith("Get started")');
    assert.match(await stepText(page), /Step 1 of 7/);
    assert.equal(await completedVersion(page), 1, 'replaying never clears completion');
  });
});
