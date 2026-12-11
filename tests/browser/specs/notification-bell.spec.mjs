import assert from 'node:assert/strict';
import { mkdirSync } from 'node:fs';
import test from 'node:test';
import { resultsPath } from '../support/browser.mjs';
import { useBrowser, withFixture } from '../support/harness.mjs';

// Concept A1 (docs/mockups/notification-bell-and-center-mockups.html) on the production TopBar in real Chromium: with unread
// entries the bell shows a small DOT at rest that opens into the number on hover and on keyboard focus (focus-visible), and
// the bell chip itself never changes width between rest, hover and focus, so the bar never reflows. No unread, no badge.
// The badge is `[data-notification-badge]` (inside the button named /^Notifications/); its number text stays in the DOM.
useBrowser();

const NAME = 'notification-bell';
const open = async (page, base, query = '') => {
  await page.goto(`${base}${query}`);
  await page.waitForFunction("document.documentElement.dataset.ready === 'true'");
};
const until = (page, expression) => page.waitForFunction(expression, undefined, { timeout: 5000 });
const bell = (page) => page.getByRole('button', { name: /^Notifications/ });
const badge = (page) => bell(page).locator('[data-notification-badge]');
const width = async (locator) => (await locator.boundingBox()).width;
const shot = async (page, name) => {
  mkdirSync(resultsPath(NAME), { recursive: true });
  await page.screenshot({ path: resultsPath(NAME, `${name}.png`) });
};
// The rest-state dot is a few px; the revealed number needs room for 1-2 digits at the 12px text floor.
const DOT_MAX = 12;
const COUNT_MIN = 14;
const settleWidth = (page, minimum) => until(page, `(() => { const b = document.querySelector('[data-notification-badge]'); return b && b.getBoundingClientRect().width >= ${minimum}; })()`);

test('unread shows a dot at rest, the number on hover, and the dot again after the pointer leaves', async () => {
  await withFixture(NAME, 'dot-hover', {}, async ({ page, base }) => {
    await open(page, base);
    await badge(page).waitFor();
    const rest = await badge(page).boundingBox();
    assert.ok(rest.width <= DOT_MAX && rest.height <= DOT_MAX, `dot at rest, got ${rest.width}x${rest.height}`);
    assert.equal((await badge(page).textContent()).trim(), '3', 'the number stays in the DOM for the reveal');
    assert.equal(await badge(page).getAttribute('aria-hidden'), 'true');
    await shot(page, 'dot-rest');
    await bell(page).hover();
    await settleWidth(page, COUNT_MIN);
    const hovered = await badge(page).boundingBox();
    assert.ok(hovered.width >= COUNT_MIN, `number pill on hover, got ${hovered.width}`);
    await shot(page, 'count-hover');
    await page.mouse.move(600, 400);
    await until(page, `document.querySelector('[data-notification-badge]').getBoundingClientRect().width <= ${DOT_MAX}`);
  });
});

test('the bell chip width is identical at rest, on hover and on keyboard focus', async () => {
  await withFixture(NAME, 'chip-width', {}, async ({ page, base }) => {
    await open(page, base);
    await badge(page).waitFor();
    const rest = await width(bell(page));
    await bell(page).hover();
    await settleWidth(page, COUNT_MIN);
    const hovered = await width(bell(page));
    assert.ok(Math.abs(hovered - rest) <= 0.5, `hover moved the chip: ${rest} -> ${hovered}`);
    await page.mouse.move(600, 400);
    await until(page, `document.querySelector('[data-notification-badge]').getBoundingClientRect().width <= ${DOT_MAX}`);
    await bell(page).focus();
    await page.keyboard.press('Tab');
    await page.keyboard.press('Shift+Tab');
    await settleWidth(page, COUNT_MIN);
    const focused = await width(bell(page));
    assert.ok(Math.abs(focused - rest) <= 0.5, `focus moved the chip: ${rest} -> ${focused}`);
  });
});

test('keyboard focus reveals the number too', async () => {
  await withFixture(NAME, 'focus-reveal', {}, async ({ page, base }) => {
    await open(page, base);
    await badge(page).waitFor();
    assert.ok((await badge(page).boundingBox()).width <= DOT_MAX, 'a dot before focus');
    await bell(page).focus();
    await page.keyboard.press('Tab');
    await page.keyboard.press('Shift+Tab');
    assert.equal(await page.evaluate(() => document.activeElement?.getAttribute('aria-label')?.startsWith('Notifications')), true);
    await settleWidth(page, COUNT_MIN);
  });
});

test('a two-digit and a 99+ count also leave the chip width alone', async () => {
  await withFixture(NAME, 'wide-counts', {}, async ({ page, base }) => {
    await open(page, base);
    await badge(page).waitFor();
    for (const [unread, text] of [[42, '42'], [150, '99+']]) {
      await page.evaluate((count) => window.fixture.publish(count), unread);
      await until(page, `document.querySelector('[data-notification-badge]')?.textContent.trim() === '${text}'`);
      await page.mouse.move(600, 400);
      await until(page, `document.querySelector('[data-notification-badge]').getBoundingClientRect().width <= ${DOT_MAX}`);
      const rest = await width(bell(page));
      await bell(page).hover();
      await settleWidth(page, COUNT_MIN);
      const hovered = await width(bell(page));
      assert.ok(Math.abs(hovered - rest) <= 0.5, `${text}: ${rest} -> ${hovered}`);
    }
    await shot(page, 'count-99plus');
  });
});

test('nothing unread shows no badge; unread appearing then clearing adds and removes the dot', async () => {
  await withFixture(NAME, 'no-badge', {}, async ({ page, base }) => {
    await open(page, base, '?unread=0');
    await bell(page).waitFor();
    assert.equal(await badge(page).count(), 0);
    await page.evaluate(() => window.fixture.publish(1));
    await badge(page).waitFor();
    assert.equal(await bell(page).getAttribute('aria-label'), 'Notifications, 1 unread');
    await page.evaluate(() => window.fixture.publish(0));
    await until(page, "!document.querySelector('[data-notification-badge]')");
  });
});

test('click still opens the flyout with numeric anchors, from the dot state', async () => {
  await withFixture(NAME, 'click', {}, async ({ page, base }) => {
    await open(page, base);
    await bell(page).click();
    await until(page, "window.fixture.calls('show_notification_center').length === 1");
    const [call] = await page.evaluate(() => window.fixture.calls('show_notification_center').map((c) => c.args));
    assert.equal(typeof call.request.anchorLeft, 'number');
    assert.equal(call.request.toggle, true);
    assert.equal(await bell(page).getAttribute('aria-expanded'), 'true');
  });
});

test('Do Not Disturb keeps its accessible name and a visible dot', async () => {
  await withFixture(NAME, 'dnd', {}, async ({ page, base }) => {
    await open(page, base, '?dnd=1&unread=2');
    await badge(page).waitFor();
    assert.equal(await bell(page).getAttribute('aria-label'), 'Notifications, 2 unread, do not disturb on');
    const rest = await badge(page).boundingBox();
    assert.ok(rest.width > 0 && rest.width <= DOT_MAX);
  });
});

for (const barHeight of [18, 23.4]) {
  test(`at a real ${barHeight}px bar the badge never pokes above the bar top, at rest or open`, async () => {
    await withFixture(NAME, `bar-${barHeight}`, {}, async ({ page, base }) => {
      await open(page, base, `?barHeight=${barHeight}`);
      await badge(page).waitFor();
      const barTop = await page.evaluate(() => document.querySelector('.top-bar').getBoundingClientRect().top);
      const rest = await badge(page).boundingBox();
      assert.ok(rest.y >= barTop + 2.5, `rest badge top ${rest.y} vs bar top ${barTop}`);
      await bell(page).hover();
      await settleWidth(page, COUNT_MIN);
      const open_ = await badge(page).boundingBox();
      assert.ok(open_.y >= barTop + 2.5, `open badge top ${open_.y} vs bar top ${barTop}`);
      assert.ok(open_.height <= 13, `open pill ${open_.height}px tall`);
      await shot(page, `bar-${barHeight}`);
    });
  });
}

// DISMISS-01 (fix #3): the launcher-press race with REAL trusted pointer events in Chromium. The press blurs the open
// flyout, native hides it and emits `<panel>:closed` to the bar BEFORE the mouseup/click; the click must then not
// re-open it. `fixture.emitNative` stands in for that native closed event (global event bus of the mocked transport).
const pressWithNativeCloseBetween = async (page, control, closedEvent) => {
  const box = await control.boundingBox();
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  await page.mouse.down();
  await page.evaluate((name) => window.fixture.emitNative(name), closedEvent);
  await page.waitForTimeout(40);
  await page.mouse.up();
  await page.waitForTimeout(120);
};
const LAUNCHERS = [
  { name: 'bell', control: (page) => bell(page), show: 'show_notification_center', closed: 'notification-center:closed' },
  { name: 'clock', control: (page) => page.getByRole('button', { name: /^Open calendar/ }), show: 'show_calendar_panel', closed: 'calendar-panel:closed' },
  { name: 'sound', control: (page) => page.getByRole('button', { name: 'Open sound controls' }), show: 'show_audio_panel', closed: 'audio-panel:closed' }
];
for (const launcher of LAUNCHERS) {
  test(`${launcher.name}: pressing an open launcher, native closing it mid-press, does not re-open it on release`, async () => {
    await withFixture(NAME, `press-race-${launcher.name}`, {}, async ({ page, base }) => {
      await open(page, base);
      await launcher.control(page).click();
      await until(page, `window.fixture.calls('${launcher.show}').length === 1`);
      await pressWithNativeCloseBetween(page, launcher.control(page), launcher.closed);
      const shows = await page.evaluate((command) => window.fixture.calls(command).length, launcher.show);
      assert.equal(shows, 1, `${launcher.show} must not be invoked a second time after the press-close`);
      assert.equal(await launcher.control(page).getAttribute('aria-expanded'), 'false');
    });
  });
  test(`${launcher.name}: a later ordinary click and a keyboard activation still open it`, async () => {
    await withFixture(NAME, `press-reopen-${launcher.name}`, {}, async ({ page, base }) => {
      await open(page, base);
      await launcher.control(page).click();
      await until(page, `window.fixture.calls('${launcher.show}').length === 1`);
      await pressWithNativeCloseBetween(page, launcher.control(page), launcher.closed);
      await page.waitForTimeout(450);
      await launcher.control(page).click();
      await until(page, `window.fixture.calls('${launcher.show}').length === 2`);
      await page.evaluate((name) => window.fixture.emitNative(name), launcher.closed);
      await launcher.control(page).focus();
      await page.keyboard.press('Enter');
      await until(page, `window.fixture.calls('${launcher.show}').length === 3`);
    });
  });
}
