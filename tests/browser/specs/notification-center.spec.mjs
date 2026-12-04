import assert from 'node:assert/strict';
import { mkdirSync } from 'node:fs';
import test from 'node:test';
import { resultsPath } from '../support/browser.mjs';
import { useBrowser, withFixture } from '../support/harness.mjs';

// PRD-32 journeys on the production NotificationCenterSurface in real Chromium: the list follows `notification-center`
// frames (arrive, removed outside the app), Dismiss / Clear all / Do not disturb send the exact IPC and the UI changes
// only on the next frame, access-denied and empty states explain themselves, everything works from the keyboard, Escape asks
// the shell to hide, and a narrow flyout never scrolls horizontally.
useBrowser();

const NAME = 'notification-center';
const OPTIONS = { contextOptions: { viewport: { width: 380, height: 560 } } };
const open = async (page, base, query = '') => {
  await page.goto(`${base}${query}`);
  await page.waitForFunction("document.documentElement.dataset.ready === 'true'");
};
const until = (page, expression) => page.waitForFunction(expression, undefined, { timeout: 5000 });
const dialog = (page) => page.getByRole('dialog', { name: 'Notifications' });
const calls = (page, command) => page.evaluate((name) => window.fixture.calls(name).map((call) => call.args), command);
const shot = async (page, name) => {
  mkdirSync(resultsPath(NAME), { recursive: true });
  await page.screenshot({ path: resultsPath(NAME, `${name}.png`) });
};

test('lists entries grouped by app, newest first, with relative times and a Dismiss button each', async () => {
  await withFixture(NAME, 'list', OPTIONS, async ({ page, base }) => {
    await open(page, base);
    await dialog(page).waitFor();
    await page.getByText('Standup moved').waitFor();
    assert.equal(await page.getByRole('button', { name: /^Dismiss / }).count(), 3);
    const text = await dialog(page).innerText();
    assert.ok(text.indexOf('Teams') < text.indexOf('JasonShell'), 'the app with the newest entry comes first');
    assert.ok(text.indexOf('Lunch?') < text.indexOf('Standup moved'), 'newest first inside a group');
    assert.equal((text.match(/Teams/g) ?? []).length, 1, 'one heading per app');
    assert.match(text, /\b(6m ago|20m ago|2h ago)\b/);
    assert.match(text, /Focus Assist is off/);
    await shot(page, 'list');
  });
});

test('opening the flyout marks everything read', async () => {
  await withFixture(NAME, 'mark-read', OPTIONS, async ({ page, base }) => {
    await open(page, base);
    await until(page, "window.fixture.calls('mark_notifications_read').length >= 1");
  });
});

test('a new notification arrives on the next frame and a remote removal drops it', async () => {
  await withFixture(NAME, 'arrive-remove', OPTIONS, async ({ page, base }) => {
    await open(page, base);
    await page.getByText('Standup moved').waitFor();
    await page.evaluate(() => window.fixture.arrive({ id: 'win:Mail:7', appName: 'Mail', title: 'Invoice due', body: 'Pay by Friday' }));
    await page.getByText('Invoice due').waitFor();
    assert.equal(await page.getByRole('button', { name: 'Dismiss Invoice due' }).count(), 1);
    await until(page, "window.fixture.calls('mark_notifications_read').length >= 2");
    await shot(page, 'arrived');
    await page.evaluate(() => window.fixture.remove('win:Mail:7'));
    await until(page, "!document.body.innerText.includes('Invoice due')");
    assert.equal(await page.getByRole('button', { name: 'Dismiss Invoice due' }).count(), 0);
  });
});

test('Dismiss sends the exact id and the entry leaves with the next frame', async () => {
  await withFixture(NAME, 'dismiss', OPTIONS, async ({ page, base }) => {
    await open(page, base);
    await page.getByRole('button', { name: 'Dismiss Lunch?' }).click();
    await until(page, "window.fixture.calls('dismiss_notification').length === 1");
    assert.deepEqual(await calls(page, 'dismiss_notification'), [{ id: 'win:Teams:2' }]);
    await until(page, "!document.body.innerText.includes('Lunch?')");
    assert.equal(await page.getByRole('button', { name: /^Dismiss / }).count(), 2);
    assert.ok((await dialog(page).innerText()).includes('Standup moved'));
  });
});

test('dismissing the last entry of an app removes its heading', async () => {
  await withFixture(NAME, 'dismiss-group', OPTIONS, async ({ page, base }) => {
    await open(page, base);
    await page.getByRole('button', { name: 'Dismiss build finished' }).click();
    await until(page, "!document.body.innerText.includes('build finished')");
    assert.ok(!(await dialog(page).innerText()).includes('JasonShell'), 'empty group heading is gone');
  });
});

test('a dismiss that fails keeps the entry and the surface alive', async () => {
  await withFixture(NAME, 'dismiss-fails', OPTIONS, async ({ page, base }) => {
    await open(page, base, '?failDismiss=1');
    await page.getByRole('button', { name: 'Dismiss Lunch?' }).click();
    await until(page, "window.fixture.calls('dismiss_notification').length === 1");
    assert.ok((await dialog(page).innerText()).includes('Lunch?'));
    await page.getByRole('button', { name: 'Dismiss build finished' }).waitFor();
  });
});

test('Clear all empties the list and shows the empty state', async () => {
  await withFixture(NAME, 'clear', OPTIONS, async ({ page, base }) => {
    await open(page, base);
    await page.getByRole('button', { name: 'Clear all' }).click();
    await until(page, "window.fixture.calls('clear_notifications').length === 1");
    await page.getByText('No notifications').waitFor();
    assert.equal(await page.getByRole('button', { name: /^Dismiss / }).count(), 0);
    await shot(page, 'empty');
  });
});

test('Do not disturb sends the requested state and follows the frame in both directions', async () => {
  await withFixture(NAME, 'dnd', OPTIONS, async ({ page, base }) => {
    await open(page, base);
    const toggle = page.getByRole('switch', { name: 'Do not disturb' });
    assert.equal(await toggle.getAttribute('aria-checked'), 'false');
    await toggle.click();
    await until(page, "window.fixture.calls('set_do_not_disturb').length === 1");
    await until(page, "document.querySelector('[role=\"switch\"]').getAttribute('aria-checked') === 'true'");
    await shot(page, 'dnd-on');
    await toggle.click();
    await until(page, "window.fixture.calls('set_do_not_disturb').length === 2");
    await until(page, "document.querySelector('[role=\"switch\"]').getAttribute('aria-checked') === 'false'");
    assert.deepEqual(await calls(page, 'set_do_not_disturb'), [{ enabled: true }, { enabled: false }]);
  });
});

test('Focus Assist status text follows the frame', async () => {
  await withFixture(NAME, 'focus', OPTIONS, async ({ page, base }) => {
    await open(page, base, '?dnd=1&focus=quietHours');
    assert.equal(await page.getByRole('switch', { name: 'Do not disturb' }).getAttribute('aria-checked'), 'true');
    await page.getByText('Focus Assist: quiet hours').waitFor();
    await page.evaluate(() => window.fixture.setFocus('presentation'));
    await page.getByText('Focus Assist: presentation mode').waitFor();
  });
});

test('access denied explains itself and still lists JasonShell notifications', async () => {
  await withFixture(NAME, 'denied', OPTIONS, async ({ page, base }) => {
    await open(page, base, '?access=denied');
    await page.getByText('Windows notifications need notification access; JasonShell notifications still appear here').waitFor();
    await page.getByRole('button', { name: 'Dismiss build finished' }).waitFor();
    await shot(page, 'denied');
  });
});

test('the empty state is shown with no entries and no dismiss controls', async () => {
  await withFixture(NAME, 'empty', OPTIONS, async ({ page, base }) => {
    await open(page, base, '?empty=1');
    await page.getByText('No notifications').waitFor();
    assert.equal(await page.getByRole('button', { name: /^Dismiss / }).count(), 0);
  });
});

test('the whole flyout works from the keyboard and Escape asks the shell to hide', async () => {
  await withFixture(NAME, 'keyboard', OPTIONS, async ({ page, base }) => {
    await open(page, base);
    await page.getByText('Standup moved').waitFor();
    await page.keyboard.press('Tab');
    const first = await page.evaluate(() => document.activeElement?.getAttribute('role') ?? document.activeElement?.getAttribute('aria-label'));
    assert.equal(first, 'switch', 'the Do not disturb switch is the first stop');
    await page.keyboard.press('Space');
    await until(page, "window.fixture.calls('set_do_not_disturb').length === 1");
    // Walk forward until the first Dismiss button, then activate it with Enter.
    for (let step = 0; step < 6; step += 1) {
      await page.keyboard.press('Tab');
      const label = await page.evaluate(() => document.activeElement?.getAttribute('aria-label') ?? document.activeElement?.textContent ?? '');
      if (/^Dismiss /.test(label.trim())) break;
    }
    const focused = await page.evaluate(() => document.activeElement?.getAttribute('aria-label') ?? '');
    assert.match(focused, /^Dismiss /);
    await page.keyboard.press('Enter');
    await until(page, "window.fixture.calls('dismiss_notification').length === 1");
    await page.keyboard.press('Escape');
    await until(page, "window.fixture.calls('hide_notification_center').length === 1");
  });
});

test('a long title and body wrap inside the flyout and the page never scrolls horizontally', async () => {
  await withFixture(NAME, 'overflow', OPTIONS, async ({ page, base }) => {
    await open(page, base);
    await page.evaluate(() => window.fixture.arrive({
      id: 'win:Long:1', appName: 'A'.repeat(90), title: 'W'.repeat(200), body: 'word '.repeat(100)
    }));
    await page.getByRole('button', { name: /^Dismiss W{200}$/ }).waitFor();
    const overflow = await page.evaluate(() => ({
      doc: document.documentElement.scrollWidth - document.documentElement.clientWidth,
      body: document.body.scrollWidth - document.body.clientWidth
    }));
    assert.ok(overflow.doc <= 0 && overflow.body <= 0, `horizontal overflow: ${JSON.stringify(overflow)}`);
    await shot(page, 'long-text');
  });
});

test('hostile notification text is shown literally and never executes', async () => {
  await withFixture(NAME, 'hostile', OPTIONS, async ({ page, base }) => {
    await open(page, base);
    await page.evaluate(() => window.fixture.arrive({
      id: 'win:Evil:1', appName: 'Evil', title: '<img src=x onerror="window.__pwn=1">', body: '<script>window.__pwn=2<\/script>'
    }));
    await page.getByText('<img src=x onerror="window.__pwn=1">').waitFor();
    assert.equal(await page.evaluate(() => window.__pwn), undefined);
    assert.equal(await dialog(page).locator('img').count(), 0);
  });
});

test('light theme keeps the same structure and contrast-bearing text', async () => {
  await withFixture(NAME, 'light', OPTIONS, async ({ page, base }) => {
    await open(page, base, '?theme=base-light');
    await page.getByText('Standup moved').waitFor();
    assert.equal(await page.getByRole('button', { name: /^Dismiss / }).count(), 3);
    await shot(page, 'light');
  });
});
