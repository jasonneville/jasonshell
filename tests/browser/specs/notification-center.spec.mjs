import assert from 'node:assert/strict';
import { mkdirSync } from 'node:fs';
import test from 'node:test';
import { resultsPath } from '../support/browser.mjs';
import { useBrowser, withFixture } from '../support/harness.mjs';

// PRD-32 journeys on the production NotificationCenterSurface in real Chromium: the list follows `notification-center`
// frames (arrive, removed outside the app), Dismiss / Clear all / Do not disturb send the exact IPC and the UI changes
// only on the next frame, access-denied and empty states explain themselves, everything works from the keyboard, Escape asks
// the shell to hide, and a narrow flyout never scrolls horizontally.
// B5 dense rows (docs/mockups/notification-bell-and-center-mockups.html): each entry is ONE collapsed row (app icon, title,
// relative time; a native `button[aria-expanded]` toggle inside its `li`) that expands in place; ArrowUp/ArrowDown walk the
// rows; unread rows (`[data-unread]` on the toggle or an ancestor) are bold; a hovered or focused row reveals its Dismiss X
// (`[data-dismiss-id]`) at the row's right edge; the header has a "Close notifications" button; rows show the app icon
// (`img` from entry.iconUrl, else `[data-notification-icon-fallback]` with the app initial).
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
const rowOf = (page, id) => page.locator(`li:has([data-dismiss-id="${id}"])`);
const expandOf = (page, id) => rowOf(page, id).locator('button[aria-expanded]');
const openOf = (page, id) => rowOf(page, id).locator('button.notification-entry-open');
const dismissOf = (page, id) => rowOf(page, id).locator('[data-dismiss-id]');
const opacityOf = (locator) => locator.evaluate((node) => Number(getComputedStyle(node).opacity));
const ID = { lunch: 'win:Teams:2', standup: 'win:Teams:1', build: 'js:1' };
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
    assert.match(text, /\b(6m|20m|2h)\b/);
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
    await expandOf(page, ID.lunch).hover();
    await dismissOf(page, ID.lunch).click();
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
    await expandOf(page, ID.build).hover();
    await dismissOf(page, ID.build).click();
    await until(page, "!document.body.innerText.includes('build finished')");
    assert.ok(!(await dialog(page).innerText()).includes('JasonShell'), 'empty group heading is gone');
  });
});

test('a dismiss that fails keeps the entry and the surface alive', async () => {
  await withFixture(NAME, 'dismiss-fails', OPTIONS, async ({ page, base }) => {
    await open(page, base, '?failDismiss=1');
    await expandOf(page, ID.lunch).hover();
    await dismissOf(page, ID.lunch).click();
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
    // The header holds the Do not disturb switch and the Close button; either order, both come before the list.
    let reachedSwitch = false;
    for (let step = 0; step < 3 && !reachedSwitch; step += 1) {
      await page.keyboard.press('Tab');
      reachedSwitch = await page.evaluate(() => document.activeElement?.getAttribute('role') === 'switch');
    }
    assert.ok(reachedSwitch, 'the Do not disturb switch is one of the first stops');
    await page.keyboard.press('Space');
    await until(page, "window.fixture.calls('set_do_not_disturb').length === 1");
    // Walk forward until the first Dismiss button (row toggles come first), then activate it with Enter.
    for (let step = 0; step < 12; step += 1) {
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
    const longRow = page.locator('li:has([data-dismiss-id="win:Long:1"])').locator('button[aria-expanded]');
    assert.ok((await longRow.boundingBox()).height <= 48, 'a long title stays on one collapsed line');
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
      id: 'win:Evil:1', appName: 'Evil', title: '<img src=x onerror="window.__pwn=1">', body: '<script>window.__pwn=2<\/script>', iconUrl: ''
    }));
    await page.getByText('<img src=x onerror="window.__pwn=1">').waitFor();
    assert.equal(await page.evaluate(() => window.__pwn), undefined);
    assert.equal(await dialog(page).locator('img[src="x"]').count(), 0);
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

test('rows are dense: collapsed single-line toggles that expand in place and collapse again', async () => {
  await withFixture(NAME, 'dense-expand', OPTIONS, async ({ page, base }) => {
    await open(page, base);
    await page.getByText('Standup moved').waitFor();
    for (const id of Object.values(ID)) {
      assert.equal(await expandOf(page, id).getAttribute('aria-expanded'), 'false');
      assert.ok((await expandOf(page, id).boundingBox()).height <= 44, `${id} collapsed row is dense`);
    }
    const before = await rowOf(page, ID.lunch).boundingBox();
    const standupBefore = await rowOf(page, ID.standup).boundingBox();
    await expandOf(page, ID.lunch).click();
    assert.equal(await expandOf(page, ID.lunch).getAttribute('aria-expanded'), 'true');
    assert.equal(await expandOf(page, ID.standup).getAttribute('aria-expanded'), 'false');
    const after = await rowOf(page, ID.lunch).boundingBox();
    assert.ok(after.height > before.height, `expanding grew the row in place (${before.height} -> ${after.height})`);
    assert.ok((await rowOf(page, ID.standup).boundingBox()).y > standupBefore.y, 'rows below shift down');
    await rowOf(page, ID.lunch).getByText('Anyone around').first().waitFor({ state: 'visible' });
    assert.equal((await calls(page, 'dismiss_notification')).length, 0, 'expanding is not dismissing');
    await shot(page, 'expanded');
    await expandOf(page, ID.lunch).click();
    assert.equal(await expandOf(page, ID.lunch).getAttribute('aria-expanded'), 'false');
    assert.ok(Math.abs((await rowOf(page, ID.lunch).boundingBox()).height - before.height) <= 0.5);
  });
});

test('ArrowUp / ArrowDown walk between row open buttons, ArrowRight / ArrowLeft expand and collapse, Enter and Space on Expand toggle', async () => {
  await withFixture(NAME, 'dense-keys', OPTIONS, async ({ page, base }) => {
    await open(page, base);
    await page.getByText('Standup moved').waitFor();
    const focusedId = () => page.evaluate(() => document.activeElement?.closest('li')?.querySelector('[data-dismiss-id]')?.getAttribute('data-dismiss-id'));
    await openOf(page, ID.lunch).focus();
    await page.keyboard.press('ArrowDown');
    assert.equal(await focusedId(), ID.standup);
    assert.equal(await page.evaluate(() => document.activeElement?.classList.contains('notification-entry-open')), true);
    await page.keyboard.press('ArrowDown');
    assert.equal(await focusedId(), ID.build);
    await page.keyboard.press('ArrowDown');
    assert.equal(await focusedId(), ID.build, 'stops at the last row');
    await page.keyboard.press('ArrowUp');
    assert.equal(await focusedId(), ID.standup);
    await page.keyboard.press('ArrowRight');
    assert.equal(await expandOf(page, ID.standup).getAttribute('aria-expanded'), 'true');
    await page.keyboard.press('ArrowLeft');
    assert.equal(await expandOf(page, ID.standup).getAttribute('aria-expanded'), 'false');
    await expandOf(page, ID.standup).focus();
    await page.keyboard.press('Enter');
    assert.equal(await expandOf(page, ID.standup).getAttribute('aria-expanded'), 'true');
    await page.keyboard.press('Space');
    assert.equal(await expandOf(page, ID.standup).getAttribute('aria-expanded'), 'false');
    assert.equal((await calls(page, 'hide_notification_center')).length, 0);
    assert.equal((await calls(page, 'activate_notification')).length, 0, 'arrows and Expand never activate');
  });
});

test('hovering a collapsed row reveals an X on its right edge; leaving hides it; clicking it dismisses that entry', async () => {
  await withFixture(NAME, 'hover-dismiss', OPTIONS, async ({ page, base }) => {
    await open(page, base);
    await page.getByText('Standup moved').waitFor();
    const x = dismissOf(page, ID.lunch);
    await page.mouse.move(5, 5);
    assert.ok((await opacityOf(x)) < 0.05, 'hidden visually before hover');
    await expandOf(page, ID.lunch).hover();
    await until(page, "[...document.querySelectorAll('[data-dismiss-id=\"win:Teams:2\"]')].every((n) => Number(getComputedStyle(n).opacity) > 0.95)");
    const row = await rowOf(page, ID.lunch).boundingBox();
    const box = await x.boundingBox();
    assert.ok(box.width >= 20 && box.height >= 20, `X is a usable target, got ${box.width}x${box.height}`);
    assert.ok(box.x + box.width <= row.x + row.width + 0.5, 'X stays inside the row');
    assert.ok(row.x + row.width - (box.x + box.width) <= 16, `X hugs the right edge (gap ${row.x + row.width - (box.x + box.width)})`);
    assert.ok(box.x > row.x + row.width / 2, 'X sits on the right half');
    assert.ok(Math.abs((box.y + box.height / 2) - (row.y + (await expandOf(page, ID.lunch).boundingBox()).height / 2)) <= 12, 'X is vertically on the collapsed line');
    assert.equal(await dismissOf(page, ID.lunch).getAttribute('aria-label'), 'Dismiss Lunch?');
    await shot(page, 'hover-x');
    // Only the hovered row shows its X.
    assert.ok((await opacityOf(dismissOf(page, ID.standup))) < 0.05);
    await page.mouse.move(5, 5);
    await until(page, "Number(getComputedStyle(document.querySelector('[data-dismiss-id=\"win:Teams:2\"]')).opacity) < 0.05");
    await expandOf(page, ID.lunch).hover();
    await x.click();
    await until(page, "window.fixture.calls('dismiss_notification').length === 1");
    assert.deepEqual(await calls(page, 'dismiss_notification'), [{ id: ID.lunch }]);
    await until(page, "!document.querySelector('[data-dismiss-id=\"win:Teams:2\"]')");
  });
});

test('keyboard focus inside a row reveals its X too (focus-within)', async () => {
  await withFixture(NAME, 'focus-dismiss', OPTIONS, async ({ page, base }) => {
    await open(page, base);
    await page.getByText('Standup moved').waitFor();
    await page.mouse.move(5, 5);
    await openOf(page, ID.standup).focus();
    await until(page, "Number(getComputedStyle(document.querySelector('[data-dismiss-id=\"win:Teams:1\"]')).opacity) > 0.95");
    await page.keyboard.press('Tab');
    await page.keyboard.press('Tab');
    assert.equal(await page.evaluate(() => document.activeElement?.getAttribute('data-dismiss-id')), ID.standup, 'Tab moves from the open button, past Expand, to the row X');
    assert.ok((await opacityOf(dismissOf(page, ID.standup))) > 0.95, 'the focused X is fully visible');
    await page.keyboard.press('Enter');
    await until(page, "window.fixture.calls('dismiss_notification').length === 1");
    assert.deepEqual(await calls(page, 'dismiss_notification'), [{ id: ID.standup }]);
    // Focus lands on a neighbouring row's control (not lost to <body>) once the entry leaves.
    await until(page, "document.activeElement && document.activeElement !== document.body");
  });
});

test('the header has a Close notifications button that asks the shell to hide the flyout', async () => {
  await withFixture(NAME, 'close-button', OPTIONS, async ({ page, base }) => {
    await open(page, base);
    await page.getByText('Standup moved').waitFor();
    const close = dialog(page).getByRole('button', { name: 'Close notifications' });
    await close.waitFor();
    const box = await close.boundingBox();
    const bounds = await dialog(page).boundingBox();
    assert.ok(box.y < bounds.y + 60, 'in the header');
    assert.ok(box.x + box.width > bounds.x + bounds.width / 2, 'on the right half of the header');
    assert.ok(box.width >= 24 && box.height >= 24);
    await shot(page, 'close-button');
    await close.click();
    await until(page, "window.fixture.calls('hide_notification_center').length === 1");
    assert.equal((await calls(page, 'hide_notification_center')).length, 1);
  });
});

test('Close is keyboard reachable and works with Enter; Escape still hides', async () => {
  await withFixture(NAME, 'close-keyboard', OPTIONS, async ({ page, base }) => {
    await open(page, base);
    await page.getByText('Standup moved').waitFor();
    let found = false;
    for (let step = 0; step < 4 && !found; step += 1) {
      await page.keyboard.press('Tab');
      found = await page.evaluate(() => document.activeElement?.getAttribute('aria-label') === 'Close notifications');
    }
    assert.ok(found, 'Close notifications is one of the first Tab stops');
    await page.keyboard.press('Enter');
    await until(page, "window.fixture.calls('hide_notification_center').length === 1");
    await page.keyboard.press('Escape');
    await until(page, "window.fixture.calls('hide_notification_center').length === 2");
  });
});

test('each row shows its app icon as a loaded image; entries without one show an initial tile', async () => {
  await withFixture(NAME, 'icons', OPTIONS, async ({ page, base }) => {
    await open(page, base);
    await page.getByText('Standup moved').waitFor();
    for (const id of Object.values(ID)) {
      const img = rowOf(page, id).locator('img');
      assert.equal(await img.count(), 1, `${id} has one icon`);
      await until(page, `(() => { const i = document.querySelector('li:has([data-dismiss-id="${id}"]) img'); return i && i.complete && i.naturalWidth > 0; })()`);
      const box = await img.boundingBox();
      assert.ok(box.width >= 14 && box.width <= 40 && Math.abs(box.width - box.height) <= 1, `${id} icon ${box.width}x${box.height}`);
      assert.equal(await img.getAttribute('alt'), '');
    }
    assert.match(await openOf(page, ID.build).locator('img').getAttribute('src'), /^http:\/\/icon\.localhost\/b{32}$/);
    await shot(page, 'icons');
  });
  await withFixture(NAME, 'icons-fallback', OPTIONS, async ({ page, base }) => {
    await open(page, base, '?noIcons=1');
    await page.getByText('Standup moved').waitFor();
    assert.equal(await dialog(page).locator('img').count(), 0);
    assert.equal((await rowOf(page, ID.lunch).locator('[data-notification-icon-fallback]').innerText()).trim(), 'T');
    assert.equal((await rowOf(page, ID.build).locator('[data-notification-icon-fallback]').innerText()).trim(), 'J');
    const box = await rowOf(page, ID.lunch).locator('[data-notification-icon-fallback]').boundingBox();
    assert.ok(box.width >= 14 && box.width <= 40);
    await shot(page, 'icons-fallback');
  });
});

test('an icon that fails to load falls back to the initial tile instead of a broken image', async () => {
  await withFixture(NAME, 'icon-error', OPTIONS, async ({ page, base }) => {
    const broken = `http://icon.localhost/${'d'.repeat(32)}`;
    await page.route(broken, (route) => route.abort());
    await open(page, base);
    await page.getByText('Standup moved').waitFor();
    await page.evaluate((iconUrl) => window.fixture.arrive({ id: 'win:Mail:7', appName: 'Mail', title: 'Invoice due', body: 'x', iconUrl }), broken);
    await page.getByText('Invoice due').waitFor();
    const row = rowOf(page, 'win:Mail:7');
    await row.locator('[data-notification-icon-fallback]').waitFor();
    assert.equal((await row.locator('[data-notification-icon-fallback]').innerText()).trim(), 'M');
    assert.equal(await row.locator('img').count(), 0);
  });
});

test('unread rows are bold and stay bold after the panel marks everything read; read rows are lighter', async () => {
  await withFixture(NAME, 'unread-bold', OPTIONS, async ({ page, base }) => {
    await open(page, base, '?unread=2');
    await page.getByText('Standup moved').waitFor();
    await until(page, "window.fixture.calls('mark_notifications_read').length >= 1");
    const weight = (id, title) => rowOf(page, id).getByText(title, { exact: true }).first().evaluate((node) => Number(getComputedStyle(node).fontWeight));
    const unreadAttr = (id) => expandOf(page, id).evaluate((node) => node.closest('[data-unread]') !== null);
    assert.equal(await unreadAttr(ID.lunch), true);
    assert.equal(await unreadAttr(ID.standup), true);
    assert.equal(await unreadAttr(ID.build), false);
    const unreadWeight = await weight(ID.lunch, 'Lunch?');
    const readWeight = await weight(ID.build, 'build finished');
    assert.ok(unreadWeight >= 600 && unreadWeight > readWeight, `unread ${unreadWeight} vs read ${readWeight}`);
    // The mark-read frame (unreadCount 0) has arrived by now; the emphasis is the as-opened snapshot.
    await until(page, "window.fixture.entryCount() === 3");
    assert.equal(await unreadAttr(ID.lunch), true, 'still flagged after mark-read');
    assert.equal(await weight(ID.lunch, 'Lunch?'), unreadWeight);
    await shot(page, 'unread-bold');
  });
});

test('with nothing unread no row is flagged unread', async () => {
  await withFixture(NAME, 'unread-none', OPTIONS, async ({ page, base }) => {
    await open(page, base, '?unread=0');
    await page.getByText('Standup moved').waitFor();
    assert.equal(await dialog(page).locator('[data-unread]').count(), 0);
  });
});

test('clicking a row asks Rust to activate that entry; the entry stays until the next frame removes it', async () => {
  await withFixture(NAME, 'activate', OPTIONS, async ({ page, base }) => {
    await open(page, base);
    await page.getByText('Standup moved').waitFor();
    await openOf(page, ID.standup).click();
    await until(page, "window.fixture.calls('activate_notification').length === 1");
    assert.deepEqual(await calls(page, 'activate_notification'), [{ id: ID.standup }]);
    await until(page, "!document.body.innerText.includes('Standup moved')");
    assert.equal((await calls(page, 'dismiss_notification')).length, 0);
    assert.equal((await calls(page, 'hide_notification_center')).length, 0, 'the flyout hide on activation is Rust-side');
    assert.ok((await dialog(page).innerText()).includes('Lunch?'));
  });
});

test('Enter on a focused row activates it from the keyboard', async () => {
  await withFixture(NAME, 'activate-keyboard', OPTIONS, async ({ page, base }) => {
    await open(page, base);
    await page.getByText('Standup moved').waitFor();
    await openOf(page, ID.build).focus();
    await page.keyboard.press('Enter');
    await until(page, "window.fixture.calls('activate_notification').length === 1");
    assert.deepEqual(await calls(page, 'activate_notification'), [{ id: ID.build }]);
  });
});

test('the Expand button shows the body without activating, and Dismiss does not activate', async () => {
  await withFixture(NAME, 'expand-button', OPTIONS, async ({ page, base }) => {
    await open(page, base);
    await page.getByText('Standup moved').waitFor();
    const expand = page.getByRole('button', { name: 'Details for Lunch?' });
    assert.equal(await expand.getAttribute('aria-expanded'), 'false');
    await expand.click();
    assert.equal(await expand.getAttribute('aria-expanded'), 'true');
    await rowOf(page, ID.lunch).getByText('Anyone around').first().waitFor({ state: 'visible' });
    assert.equal((await calls(page, 'activate_notification')).length, 0);
    await expand.click();
    assert.equal(await expand.getAttribute('aria-expanded'), 'false');
    await openOf(page, ID.standup).hover();
    await dismissOf(page, ID.standup).click();
    await until(page, "window.fixture.calls('dismiss_notification').length === 1");
    assert.equal((await calls(page, 'activate_notification')).length, 0);
  });
});

test('a failing activation keeps the entry and the flyout open', async () => {
  await withFixture(NAME, 'activate-fails', OPTIONS, async ({ page, base }) => {
    await open(page, base, '?failActivate=1');
    await page.getByText('Standup moved').waitFor();
    await openOf(page, ID.standup).click();
    await until(page, "window.fixture.calls('activate_notification').length === 1");
    assert.ok((await dialog(page).innerText()).includes('Standup moved'));
    assert.equal((await calls(page, 'hide_notification_center')).length, 0);
    await page.getByRole('button', { name: 'Dismiss build finished' }).waitFor();
  });
});

test('dismissing the last entry hides the flyout; dismissing a non-last entry does not', async () => {
  await withFixture(NAME, 'hide-after-last-dismiss', OPTIONS, async ({ page, base }) => {
    await open(page, base);
    await page.getByText('Standup moved').waitFor();
    for (const id of [ID.lunch, ID.standup]) {
      await openOf(page, id).hover();
      await dismissOf(page, id).click();
      await until(page, `!document.querySelector('[data-dismiss-id="${id}"]')`);
    }
    assert.equal((await calls(page, 'hide_notification_center')).length, 0, 'entries remain, so no hide');
    await openOf(page, ID.build).hover();
    await dismissOf(page, ID.build).click();
    await page.getByText('No notifications').waitFor();
    await until(page, "window.fixture.calls('hide_notification_center').length === 1");
    assert.equal((await calls(page, 'hide_notification_center')).length, 1);
  });
});

test('Clear all hides the flyout once the list is empty', async () => {
  await withFixture(NAME, 'hide-after-clear', OPTIONS, async ({ page, base }) => {
    await open(page, base);
    await page.getByRole('button', { name: 'Clear all' }).click();
    await page.getByText('No notifications').waitFor();
    await until(page, "window.fixture.calls('hide_notification_center').length === 1");
  });
});

test('a list emptied by Rust without a user action (reconcile) does not hide the flyout', async () => {
  await withFixture(NAME, 'no-hide-reconcile', OPTIONS, async ({ page, base }) => {
    await open(page, base);
    await page.getByText('Standup moved').waitFor();
    await page.evaluate(() => { for (const id of ['win:Teams:2', 'win:Teams:1', 'js:1']) window.fixture.remove(id); });
    await page.getByText('No notifications').waitFor();
    await page.evaluate(() => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(() => setTimeout(resolve, 100)))));
    assert.equal((await calls(page, 'hide_notification_center')).length, 0);
  });
});

test('a flyout opened with no entries stays on its empty state', async () => {
  await withFixture(NAME, 'no-hide-empty-open', OPTIONS, async ({ page, base }) => {
    await open(page, base, '?empty=1');
    await page.getByText('No notifications').waitFor();
    await page.evaluate(() => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(() => setTimeout(resolve, 100)))));
    assert.equal((await calls(page, 'hide_notification_center')).length, 0);
  });
});
