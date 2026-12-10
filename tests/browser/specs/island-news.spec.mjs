import assert from 'node:assert/strict';
import { mkdirSync } from 'node:fs';
import test from 'node:test';
import { resultsPath } from '../support/browser.mjs';
import { useBrowser, withFixture } from '../support/harness.mjs';

// Island News tab journeys in real Chromium: the PRODUCTION IslandPanelSurface (window `island-panel`) opened on tab 3, with
// `news_feed`, `news_article`, `news_image` and the `news` UI-state section mocked in tests/browser/island-panel/main.ts
// (`?tab=news&news=...&article=...`). Covers docs/plans/island-news-tab.md 9.5 / 9.6: the tier layouts at 380x600, 760x600
// and 1200x720 with no horizontal overflow, pills, the story menu with its toast, Undo and the `save_news_state` arguments,
// Full coverage, the reader morph (and its fade under reduced motion), the Esc ladder, text options, feed and article states,
// forced colors, and no remote request from the renderer. Component-level coverage: tests/components/island-news-*.test.ts.
useBrowser();

const PANEL = 'island-panel';
const SIZES = { compact: { width: 380, height: 600 }, wide: { width: 760, height: 600 }, xwide: { width: 1200, height: 720 } };
const ctx = (viewport, extra = {}) => ({ contextOptions: { viewport, ...extra } });
const open = async (page, base, query = '') => {
  await page.goto(`${base}?tab=news${query}`);
  await page.waitForFunction(() => document.documentElement.dataset.ready === 'true');
};
const ready = (page) => page.getByTestId('news-cluster').first().waitFor();
const calls = (page, command) => page.evaluate((name) => window.fixture.calls(name).map((call) => call.args), command);
const settle = (page, ms = 120) => page.evaluate((delay) => new Promise((resolve) => setTimeout(resolve, delay)), ms);
const shot = async (page, name) => {
  mkdirSync(resultsPath('island-news'), { recursive: true });
  await page.screenshot({ path: resultsPath('island-news', `${name}.png`) });
};
const activeLabel = (page) => page.evaluate(() => document.activeElement?.getAttribute('aria-label') ?? document.activeElement?.textContent?.trim() ?? '');
const overflow = (page) => page.evaluate(() => {
  const feed = document.querySelector('[data-testid="news-feed"]');
  return { feed: feed ? feed.scrollWidth - feed.clientWidth : -1, page: document.documentElement.scrollWidth - document.documentElement.clientWidth };
});
const columns = (page) => page.evaluate(() => {
  const grid = document.querySelector('[data-testid="news-home"]');
  const value = grid ? getComputedStyle(grid).gridTemplateColumns : 'none';
  return value === 'none' ? 1 : value.split(' ').length;
});
const firstHit = (page) => page.locator('.news-main [data-hit]').first();
const pressEsc = (page) => page.evaluate(() => {
  const event = new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true });
  (document.activeElement ?? document.body).dispatchEvent(event);
  return event.defaultPrevented;
});
/** Every request the page makes that is not the fixture server itself, a blob, data or the local icon protocol. */
const watchRemote = (page, origin) => {
  const remote = [];
  page.on('request', (request) => {
    const url = request.url();
    if (url.startsWith(origin) || url.startsWith('blob:') || url.startsWith('data:') || url.startsWith('http://icon.localhost/')) return;
    remote.push(url);
  });
  return remote;
};

// ------------------------------------------------------------------------------------------------ layout per tier

for (const [tier, viewport] of Object.entries(SIZES)) {
  test(`news: Home at ${viewport.width}x${viewport.height} is the ${tier} layout with no horizontal overflow`, async () => {
    await withFixture(PANEL, `home-${tier}`, ctx(viewport), async ({ page, base, origin }) => {
      const remote = watchRemote(page, origin);
      await open(page, base);
      await ready(page);
      await settle(page, 300);
      assert.equal(await page.getByTestId('island-news').getAttribute('data-tier'), tier);
      assert.equal(await columns(page), { compact: 1, wide: 2, xwide: 3 }[tier]);
      assert.deepEqual(await overflow(page), { feed: 0, page: 0 });
      await shot(page, `home-${tier}`);
      if (tier !== 'compact') {
        // G4 column labels: the first heading of each column sticks while the feed scrolls.
        await page.getByTestId('news-feed').evaluate((feed) => { feed.scrollTop = 300; });
        await settle(page);
        const stuck = await page.evaluate(() => {
          const feed = document.querySelector('[data-testid="news-feed"]').getBoundingClientRect();
          const heading = document.querySelector('.news-col:first-child .news-sh').getBoundingClientRect();
          return Math.abs(heading.top - feed.top);
        });
        assert.ok(stuck <= 1, `the Top stories label stays at the top of the feed (${stuck}px)`);
        await shot(page, `home-${tier}-scrolled`);
      }
      // Every section pill keeps the feed inside the panel width.
      for (const name of ['For you', 'Following', 'Local', 'Tech']) {
        await page.getByRole('tab', { name, exact: true }).click();
        await settle(page);
        assert.deepEqual(await overflow(page), { feed: 0, page: 0 }, name);
      }
      assert.deepEqual(remote, [], 'the renderer makes no remote request');
      const images = await calls(page, 'news_image');
      assert.ok(images.length > 0 && images.every((args) => /^[0-9a-f]{16}$/.test(args.imageId)), 'images arrive by opaque id through news_image');
    });
  });
}

// ------------------------------------------------------------------------------------------------ pills, menu, toast, Undo

test('news: pills switch with arrows / Home / End and the panel tab stays News', async () => {
  await withFixture(PANEL, 'pills', ctx(SIZES.compact), async ({ page, base }) => {
    await open(page, base);
    await ready(page);
    await page.getByRole('tab', { name: 'Home', exact: true }).focus();
    await page.keyboard.press('ArrowRight');
    assert.equal(await page.getByRole('tab', { name: 'For you', exact: true }).getAttribute('aria-selected'), 'true');
    assert.equal(await activeLabel(page), 'For you');
    await page.keyboard.press('End');
    assert.equal(await page.getByRole('tab', { name: 'Sports', exact: true }).getAttribute('aria-selected'), 'true');
    await page.keyboard.press('Home');
    assert.equal(await page.getByRole('tab', { name: 'Home', exact: true }).getAttribute('aria-selected'), 'true');
    const panelTab = await page.evaluate(() => document.querySelector('[role="tablist"][aria-label="Panel"] [aria-selected="true"]')?.getAttribute('aria-label') ?? '');
    assert.match(panelTab, /^News/);
  });
});

test('news: letter shortcuts j/k, m, r and [ ] work, stay idle in the reader, and keep digits and Esc intact', async () => {
  await withFixture(PANEL, 'shortcuts', ctx(SIZES.compact), async ({ page, base }) => {
    await open(page, base);
    await ready(page);
    await page.getByRole('tab', { name: 'Home', exact: true }).focus();
    await page.keyboard.press('j');
    const first = await page.evaluate(() => document.activeElement?.getAttribute('data-hit-id'));
    assert.ok(first, 'j focuses the first row hit');
    await page.keyboard.press('j');
    const second = await page.evaluate(() => document.activeElement?.getAttribute('data-hit-id'));
    assert.ok(second && second !== first);
    await page.keyboard.press('k');
    assert.equal(await page.evaluate(() => document.activeElement?.getAttribute('data-hit-id')), first);
    await page.keyboard.press('m');
    await page.getByRole('menu').waitFor();
    await page.keyboard.press('Escape');
    await page.getByRole('menu').waitFor({ state: 'detached' });
    assert.equal(await page.evaluate(() => document.activeElement?.getAttribute('data-menu-for')), first);
    const before = (await calls(page, 'news_feed')).length;
    await page.keyboard.press('r');
    await page.waitForFunction((count) => window.fixture.calls('news_feed').length > count, before);
    await page.keyboard.press(']');
    assert.equal(await page.getByRole('tab', { name: 'For you', exact: true }).getAttribute('aria-selected'), 'true');
    await page.keyboard.press('[');
    assert.equal(await page.getByRole('tab', { name: 'Home', exact: true }).getAttribute('aria-selected'), 'true');
    await page.getByTestId('news-row').first().locator('[data-hit]').focus();
    await page.keyboard.press('Enter');
    await page.getByTestId('news-reader-layer').waitFor();
    await page.keyboard.press(']');
    assert.equal(await page.getByRole('tab', { name: 'For you', exact: true }).getAttribute('aria-selected'), 'false');
    await page.keyboard.press('Escape');
    await page.getByTestId('news-reader-layer').waitFor({ state: 'detached' });
  });
});

test('news: ⋮ menu keys, Fewer stories toast, save_news_state arguments, and Undo restores the exact state', async () => {
  await withFixture(PANEL, 'menu', ctx(SIZES.compact), async ({ page, base }) => {
    await open(page, base, `&newsState=${encodeURIComponent(JSON.stringify({ followed: ['space'] }))}`);
    await ready(page);
    const before = await page.evaluate(() => window.fixture.newsState());
    const dots = page.getByRole('button', { name: 'More options for: Harbour tunnel plan approved after a long council debate' });
    await dots.focus();
    await page.keyboard.press('Enter');
    const menu = page.getByRole('menu');
    await menu.waitFor();
    assert.equal(await activeLabel(page), 'More stories like this');
    await page.keyboard.press('ArrowUp');
    assert.equal(await activeLabel(page), 'Copy link');
    await page.keyboard.press('Home');
    await page.keyboard.press('ArrowDown');
    assert.equal(await activeLabel(page), 'Fewer stories like this');
    // The menu stays inside the panel.
    const box = await menu.boundingBox();
    assert.ok(box.x >= 0 && box.y >= 0 && box.x + box.width <= 380 && box.y + box.height <= 600, JSON.stringify(box));
    await shot(page, 'menu');
    await page.keyboard.press('Enter');
    const toast = page.getByTestId('news-toast');
    await toast.waitFor();
    assert.match(await toast.textContent(), /Fewer stories about World/);
    assert.equal(await activeLabel(page), 'More options for: Harbour tunnel plan approved after a long council debate');
    await page.waitForFunction(() => window.fixture.calls('save_news_state').length >= 1, undefined, { timeout: 3000 });
    const [save] = await calls(page, 'save_news_state');
    assert.equal(typeof save.expectedRevision, 'number');
    assert.ok(save.value.topics.world.w < 0, 'the topic weight went down');
    assert.deepEqual(save.value.followed, ['space']);
    await shot(page, 'toast');
    await toast.getByRole('button', { name: 'Undo' }).click();
    await page.waitForFunction(() => window.fixture.calls('save_news_state').length >= 2, undefined, { timeout: 3000 });
    const last = (await calls(page, 'save_news_state')).at(-1);
    assert.deepEqual(last.value, before);
    assert.equal((await calls(page, 'save_ui_state')).length, 0);
  });
});

test('news: Full coverage opens from the cluster button; Esc returns focus to it', async () => {
  await withFixture(PANEL, 'coverage', ctx(SIZES.wide), async ({ page, base }) => {
    await open(page, base);
    await ready(page);
    const opener = page.getByTestId('news-full-coverage-button').first();
    await opener.click();
    await page.getByRole('region', { name: /^Full coverage · \d+ sources$/ }).waitFor();
    assert.equal(await activeLabel(page), 'Back to News');
    await shot(page, 'coverage-wide');
    assert.equal(await pressEsc(page), true);
    await page.getByTestId('news-full-coverage').waitFor({ state: 'detached' });
    assert.equal(await opener.evaluate((element) => element === document.activeElement), true);
  });
});

// ------------------------------------------------------------------------------------------------ reader + Esc ladder

for (const reducedMotion of ['no-preference', 'reduce']) {
  test(`news: the reader opens from the row (${reducedMotion === 'reduce' ? 'fade' : 'clip-path morph'}), and the Esc ladder steps out one layer at a time`, async () => {
    await withFixture(PANEL, `reader-${reducedMotion}`, ctx(SIZES.compact, { reducedMotion }), async ({ page, base, origin }) => {
      const remote = watchRemote(page, origin);
      await open(page, base);
      await ready(page);
      const hit = firstHit(page);
      const id = await hit.getAttribute('data-hit-id');
      await hit.click();
      const layer = page.getByTestId('news-reader-layer');
      await layer.waitFor();
      assert.equal(await layer.getAttribute('data-morph'), reducedMotion === 'reduce' ? 'fade' : 'clip');
      const animated = await layer.evaluate((element) => element.getAnimations().map((animation) => Object.keys(animation.effect.getKeyframes()[0])));
      if (animated.length) assert.ok(animated[0].includes(reducedMotion === 'reduce' ? 'opacity' : 'clipPath'), JSON.stringify(animated));
      await page.getByTestId('news-reader').and(page.locator('[data-status="ok"]')).waitFor();
      assert.equal(await activeLabel(page), 'Back to News');
      assert.deepEqual(await calls(page, 'news_article'), [{ storyId: id }]);
      await settle(page, 450);
      await shot(page, `reader-${reducedMotion}`);
      // Parallax only without reduced motion.
      await page.locator('.news-rd-scroll').evaluate((scroller) => { scroller.scrollTop = 200; scroller.dispatchEvent(new Event('scroll')); });
      await settle(page);
      const transform = await page.locator('.news-rd-art').evaluate((element) => getComputedStyle(element).transform);
      if (reducedMotion === 'reduce') assert.equal(transform, 'none');
      else assert.notEqual(transform, 'none');
      assert.equal(await page.getByTestId('news-reader-bar').evaluate((bar) => bar.classList.contains('is-solid')), true, 'the bar turns solid past 150px');
      // Esc 2: text options, then Esc 3: the reader, then Esc 5: the surface hides the panel.
      await page.getByRole('button', { name: 'Text options' }).click();
      await page.getByRole('dialog', { name: 'Text options' }).waitFor();
      assert.equal(await pressEsc(page), true);
      await page.getByRole('dialog', { name: 'Text options' }).waitFor({ state: 'detached' });
      assert.equal(await activeLabel(page), 'Text options');
      assert.equal(await pressEsc(page), true);
      await layer.waitFor({ state: 'detached' });
      await page.waitForFunction((storyId) => document.activeElement?.getAttribute('data-hit-id') === storyId, id);
      assert.match(await activeLabel(page), /\. Read$/);
      assert.equal(await page.getByTestId('news-live').textContent(), 'Back to News');
      assert.equal((await calls(page, 'hide_island_panel')).length, 0);
      await page.keyboard.press('Escape');
      await page.waitForFunction(() => window.fixture.calls('hide_island_panel').length === 1);
      assert.deepEqual(remote, []);
    });
  });
}

test('news: Esc ladder step 1 (story menu) inside Full coverage, then step 4, each preventing the default', async () => {
  await withFixture(PANEL, 'esc-ladder', ctx(SIZES.compact), async ({ page, base }) => {
    await open(page, base);
    await ready(page);
    await page.getByTestId('news-full-coverage-button').first().click();
    const region = page.getByTestId('news-full-coverage');
    await region.waitFor();
    await region.getByRole('button', { name: /^More options for: / }).first().click();
    await page.getByRole('menu').waitFor();
    assert.equal(await pressEsc(page), true);
    await page.getByRole('menu').waitFor({ state: 'detached' });
    assert.match(await activeLabel(page), /^More options for: /);
    assert.equal(await pressEsc(page), true);
    await region.waitFor({ state: 'detached' });
    assert.equal(await pressEsc(page), false, 'step 5: News leaves Escape to the surface');
  });
});

test('news: text size persists through save_news_state; line width is hidden at 380 and shown at 760', async () => {
  await withFixture(PANEL, 'text-options', ctx(SIZES.compact), async ({ page, base }) => {
    await open(page, base);
    await ready(page);
    await firstHit(page).click();
    await page.getByRole('button', { name: 'Text options' }).click();
    const dialog = page.getByRole('dialog', { name: 'Text options' });
    assert.equal(await dialog.getByRole('radiogroup', { name: 'Line width' }).count(), 0);
    assert.match(await dialog.textContent(), /Line width applies when the panel is wider/);
    await dialog.getByRole('radio', { name: 'Medium' }).focus();
    await page.keyboard.press('ArrowRight');
    assert.equal(await dialog.getByRole('radio', { name: 'Large', exact: true }).getAttribute('aria-checked'), 'true');
    await page.waitForFunction(() => window.fixture.newsState()?.reader?.size === 'l', undefined, { timeout: 3000 });
    assert.equal(await page.getByTestId('news-reader').evaluate((element) => element.style.getPropertyValue('--news-fs')), '19px');
    await page.setViewportSize(SIZES.wide);
    await settle(page, 300);
    assert.equal(await dialog.getByRole('radiogroup', { name: 'Line width' }).count(), 1);
    await dialog.getByRole('radio', { name: 'Wide' }).click();
    await page.waitForFunction(() => window.fixture.newsState()?.reader?.width === 'wide', undefined, { timeout: 3000 });
    await shot(page, 'text-options-wide');
  });
});

// ------------------------------------------------------------------------------------------------ states

test('news: feed states (loading, failed, offline banner, empty) render and recover', async () => {
  await withFixture(PANEL, 'feed-states', ctx(SIZES.compact), async ({ page, base }) => {
    await open(page, base, '&news=loading');
    await page.getByTestId('news-loading').waitFor();
    assert.equal(await page.getByTestId('news-feed').getAttribute('aria-busy'), 'true');
    assert.equal(await page.getByTestId('news-updated').textContent(), 'Updating…');
    await shot(page, 'state-loading');
    await page.evaluate(() => window.fixture.setNews('ok'));
    await ready(page);

    await open(page, base, '&news=offline');
    await page.getByRole('heading', { name: "Can't load the news" }).waitFor();
    await shot(page, 'state-failed');
    await page.evaluate(() => window.fixture.setNews('ok'));
    await page.getByRole('button', { name: 'Try again' }).click();
    await ready(page);

    await open(page, base, '&news=stale');
    await page.getByTestId('news-offline').waitFor();
    assert.match(await page.getByTestId('news-offline').textContent(), /You're offline\. Showing stories saved at/);
    await shot(page, 'state-offline');

    await open(page, base, '&news=empty');
    await page.getByRole('heading', { name: 'No stories to show' }).waitFor();
    await shot(page, 'state-empty');
    await page.getByRole('button', { name: 'Choose sources' }).click();
    await page.getByTestId('news-following').waitFor();

    await open(page, base, '&news=nolocal');
    await ready(page);
    assert.equal(await page.getByRole('tab', { name: 'Local', exact: true }).count(), 0);
  });
});

test('news: reader states (paywall, unsupported, offline error, slow loading) and Back to stories focus', async () => {
  await withFixture(PANEL, 'reader-states', ctx(SIZES.compact), async ({ page, base }) => {
    for (const [mode, text] of [['paywall', 'keeps this story for subscribers'], ['unsupported', "This story can't be shown here"], ['offline', "Couldn't load this story"]]) {
      await open(page, base, `&article=${mode}`);
      await ready(page);
      const hit = firstHit(page);
      const id = await hit.getAttribute('data-hit-id');
      await hit.click();
      const fallback = page.getByTestId('news-reader-fallback');
      await fallback.waitFor();
      assert.match(await fallback.textContent(), new RegExp(text));
      await shot(page, `reader-${mode}`);
      if (mode === 'offline') {
        await page.evaluate(() => window.fixture.setArticle('ok'));
        await fallback.getByRole('button', { name: 'Try again' }).click();
        await page.locator('[data-testid="news-reader"][data-status="ok"]').waitFor();
      } else {
        await fallback.getByRole('button', { name: 'Back to stories' }).click();
        await page.getByTestId('news-reader-layer').waitFor({ state: 'detached' });
        await page.waitForFunction((storyId) => document.activeElement?.getAttribute('data-hit-id') === storyId, id);
      }
    }
    await open(page, base, '&article=slow');
    await ready(page);
    await firstHit(page).click();
    await page.locator('[data-testid="news-reader"][data-status="loading"]').waitFor();
    assert.equal(await page.locator('.news-rd-in[aria-busy="true"]').count(), 1);
    await page.locator('[data-testid="news-reader"][data-status="ok"]').waitFor({ timeout: 4000 });
  });
});

test('news: a partial story is a reader page with the feed note, and the unsupported card is rare and always offers Open in browser (P3-A1, A3)', async () => {
  await withFixture(PANEL, 'reader-partial', ctx(SIZES.compact), async ({ page, base }) => {
    await open(page, base, '&article=partial');
    await ready(page);
    await firstHit(page).click();
    await page.locator('[data-testid="news-reader"][data-status="ok"]').waitFor();
    assert.equal(await page.getByTestId('news-reader-fallback').count(), 0);
    const note = page.getByTestId('news-reader-partial');
    await note.waitFor();
    assert.match(await note.textContent(), /only the part of the story/);
    await shot(page, 'reader-partial');
    const id = (await calls(page, 'news_article'))[0].storyId;
    await note.getByRole('button', { name: 'Open in browser for the full story' }).click();
    await settle(page);
    assert.deepEqual(await calls(page, 'news_open_original'), [{ storyId: id }]);

    // Row after row: every row opens the reader; of the first twelve at most a third end in the unsupported card, each with Open in browser.
    await open(page, base, '&article=mixed');
    await ready(page);
    const seen = { ok: 0, partial: 0, unsupported: 0 };
    const total = Math.min(12, await page.locator('.news-main [data-hit]').count());
    assert.ok(total >= 6, `enough rows (${total})`);
    for (let index = 0; index < total; index += 1) {
      const hit = page.locator('.news-main [data-hit]:visible').nth(index);
      await hit.scrollIntoViewIfNeeded();
      await hit.click();
      await page.getByTestId('news-reader-layer').waitFor();
      await page.locator('[data-testid="news-reader"][data-status="ok"], [data-testid="news-reader-fallback"]').first().waitFor();
      const fallback = page.getByTestId('news-reader-fallback');
      if (await fallback.count()) {
        seen.unsupported += 1;
        assert.match(await fallback.textContent(), /can't be shown here/);
        assert.equal(await fallback.getByRole('button', { name: 'Open in browser' }).count(), 1);
      } else if (await page.getByTestId('news-reader-partial').count()) {
        seen.partial += 1;
      } else {
        seen.ok += 1;
      }
      await page.evaluate(() => { const event = new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }); (document.activeElement ?? document.body).dispatchEvent(event); });
      await page.getByTestId('news-reader-layer').waitFor({ state: 'detached' });
    }
    assert.equal(seen.ok + seen.partial + seen.unsupported, total);
    assert.ok(seen.unsupported * 3 <= total, JSON.stringify(seen));
    assert.ok(seen.ok > 0, JSON.stringify(seen));
  });
});

// ------------------------------------------------------------------------------------------------ Add an outlet (P3-B1/B2)

const openFollowing = async (page) => {
  await page.getByRole('tab', { name: 'Following', exact: true }).click();
  await page.getByTestId('news-add-outlet').waitFor();
};
const addField = (page) => page.getByRole('textbox', { name: 'Feed address' });
const addButton = (page) => page.getByTestId('news-add-outlet').getByRole('button', { name: /^(Add|Adding…)$/ });
const addError = (page) => page.getByTestId('news-add-error');
/** Types the address and presses Enter (the form submits), then waits until the add settled (Add is enabled again or at 5/5). */
const addByEnter = async (page, address) => {
  await addField(page).fill(address);
  await addField(page).press('Enter');
  await page.waitForFunction(() => {
    const button = document.querySelector('[data-testid="news-add-outlet"] button[type="submit"]');
    return button && button.getAttribute('aria-busy') !== 'true';
  });
};

for (const viewport of [SIZES.compact, SIZES.wide]) {
  test(`news: Add an outlet at ${viewport.width}px refuses in plain words, adds with Enter (busy while slow), and stays inside the panel`, async () => {
    await withFixture(PANEL, `add-outlet-${viewport.width}`, ctx(viewport), async ({ page, base, origin }) => {
      const remote = watchRemote(page, origin);
      await open(page, base);
      await ready(page);
      await openFollowing(page);
      await addField(page).scrollIntoViewIfNeeded();
      assert.deepEqual(await overflow(page), { feed: 0, page: 0 });
      await shot(page, `add-outlet-${viewport.width}-empty`);

      // Refusals: the renderer's own check, then Rust's kinds. Focus stays in the field and the address stays for editing.
      const refusals = [
        ['http://plain.example.com/feed', "That isn't a usable address. Use an https link to a news feed."],
        ['https://blocked.example.com/feed', "That isn't a usable address. Use an https link to a news feed."],
        ['https://unreachable.example.com/feed', /^Couldn't reach that address\./],
        ['https://notafeed.example.com/feed', "That address isn't a news feed with recent stories."]
      ];
      for (const [address, message] of refusals) {
        await addByEnter(page, address);
        await addError(page).waitFor();
        const text = await addError(page).textContent();
        if (typeof message === 'string') assert.equal(text, message, address);
        else assert.match(text, message, address);
        assert.equal(await addField(page).getAttribute('aria-invalid'), 'true');
        assert.equal(await addField(page).evaluate((element) => element === document.activeElement), true, `focus stays in the field (${address})`);
        assert.equal(await addField(page).inputValue(), address);
        assert.match(await page.getByTestId('news-live').textContent(), /^Couldn't add the source\./);
      }
      assert.deepEqual(await overflow(page), { feed: 0, page: 0 });
      await shot(page, `add-outlet-${viewport.width}-error`);

      // A slow feed: Add is disabled and aria-busy, the field read-only, until Rust answers.
      await addField(page).fill('https://slow.example.org/feed');
      await addField(page).press('Enter');
      await page.waitForFunction(() => document.querySelector('[data-testid="news-add-outlet"] button[type="submit"]')?.getAttribute('aria-busy') === 'true');
      assert.equal(await addButton(page).isDisabled(), true);
      assert.equal(await addButton(page).textContent(), 'Adding…');
      assert.equal(await addField(page).evaluate((element) => element.readOnly), true);
      await shot(page, `add-outlet-${viewport.width}-busy`);
      await page.getByTestId('news-toast').filter({ hasText: 'Added slow.example.org' }).waitFor({ timeout: 4000 });
      assert.equal(await addField(page).inputValue(), '');
      assert.equal(await addError(page).count(), 0);
      assert.equal(await page.getByTestId('news-toast').getByRole('button', { name: 'Undo' }).count(), 1);
      await page.waitForFunction(() => document.activeElement?.matches('[data-testid="news-add-outlet"] input') === true);
      const row = page.getByTestId('news-source-row').filter({ hasText: 'slow.example.org' });
      await row.waitFor();
      assert.match(await row.textContent(), /Added by you/);
      assert.equal(await row.getByRole('button', { name: 'Remove slow.example.org' }).count(), 1);
      assert.deepEqual((await calls(page, 'news_add_outlet')).map((args) => args.feedUrl), [
        'https://blocked.example.com/feed', 'https://unreachable.example.com/feed', 'https://notafeed.example.com/feed', 'https://slow.example.org/feed'
      ], 'the http address never reached Rust');
      assert.deepEqual((await page.evaluate(() => window.fixture.newsState()?.customOutlets ?? [])).map((entry) => entry.feedUrl), ['https://slow.example.org/feed']);

      // The same address again is a duplicate.
      await addByEnter(page, 'https://slow.example.org/feed');
      assert.equal(await addError(page).textContent(), "You've already added that source.");
      await row.scrollIntoViewIfNeeded();
      assert.deepEqual(await overflow(page), { feed: 0, page: 0 });
      await shot(page, `add-outlet-${viewport.width}-added`);
      assert.deepEqual(remote, [], 'the renderer makes no remote request');
    });
  });
}

test('news: five outlets turn the field off with the reason; Remove (Undo in the toast) frees a place and focuses the field', async () => {
  await withFixture(PANEL, 'add-outlet-full', ctx(SIZES.compact), async ({ page, base }) => {
    await open(page, base);
    await ready(page);
    await openFollowing(page);
    for (const n of [1, 2, 3, 4]) {
      await addByEnter(page, `https://n${n}.example.com/feed`);
      await page.getByTestId('news-source-row').filter({ hasText: `n${n}.example.com` }).waitFor();
      assert.equal(await addError(page).count(), 0, `outlet ${n}`);
    }
    // The fifth: the field turns off, so focus goes to the new row's Hide.
    await addByEnter(page, 'https://n5.example.com/feed');
    await page.waitForFunction(() => document.activeElement?.getAttribute('aria-label') === 'Hide stories from n5.example.com');
    assert.equal(await addField(page).isDisabled(), true);
    assert.equal(await addButton(page).isDisabled(), true);
    assert.match(await page.getByTestId('news-add-note').textContent(), /You've added 5 of 5 sources\. Remove one to add another\./);
    await addField(page).scrollIntoViewIfNeeded();
    assert.deepEqual(await overflow(page), { feed: 0, page: 0 });
    await shot(page, 'add-outlet-full');

    // Remove needs no confirm; the row leaves, the toast offers Undo, focus lands in the (enabled again) field.
    const n3 = (await page.evaluate(() => window.fixture.newsState().customOutlets)).find((entry) => entry.feedUrl.includes('n3.')).id;
    await page.getByRole('button', { name: 'Remove n3.example.com' }).click();
    await page.getByTestId('news-toast').filter({ hasText: 'Removed n3.example.com' }).waitFor();
    await page.getByTestId('news-source-row').filter({ hasText: 'n3.example.com' }).waitFor({ state: 'detached' });
    assert.deepEqual(await calls(page, 'news_remove_outlet'), [{ outletId: n3 }]);
    await page.waitForFunction(() => document.activeElement?.matches('[data-testid="news-add-outlet"] input') === true);
    assert.equal(await addField(page).isDisabled(), false);
    await page.getByTestId('news-toast').getByRole('button', { name: 'Undo' }).click();
    await page.getByTestId('news-source-row').filter({ hasText: 'n3.example.com' }).waitFor();
    assert.equal((await page.evaluate(() => window.fixture.newsState()?.customOutlets ?? [])).length, 5);
    await page.waitForFunction(() => document.querySelector('[data-testid="news-add-outlet"] input')?.disabled === true);
  });
});

test('news: j / k / m / r / [ / ] are plain typing inside the Add field', async () => {
  await withFixture(PANEL, 'add-outlet-keys', ctx(SIZES.compact), async ({ page, base }) => {
    await open(page, base);
    await ready(page);
    await openFollowing(page);
    const feeds = (await calls(page, 'news_feed')).length;
    await addField(page).click();
    await page.keyboard.type('jkmr[]');
    await settle(page, 300);
    assert.equal(await addField(page).inputValue(), 'jkmr[]');
    assert.equal(await addField(page).evaluate((element) => element === document.activeElement), true);
    assert.equal((await calls(page, 'news_feed')).length, feeds, 'r did not refresh');
    assert.equal(await page.getByRole('tab', { name: 'Following', exact: true }).getAttribute('aria-selected'), 'true', '[ and ] did not switch sections');
    assert.equal(await page.getByRole('menu').count(), 0, 'm opened no menu');
  });
});

// ------------------------------------------------------------------------------------------------ forced colors

test('news: forced colors keep the selected pill on Highlight, show the progress in Highlight and hide the washes', async () => {
  await withFixture(PANEL, 'forced', ctx(SIZES.compact, { forcedColors: 'active' }), async ({ page, base }) => {
    await open(page, base);
    await ready(page);
    await settle(page, 500); // let the app-wide colour transitions finish before reading computed colours
    const colours = await page.evaluate(() => {
      const probe = document.createElement('div');
      probe.style.cssText = 'background: Highlight; color: HighlightText; forced-color-adjust: none';
      document.body.append(probe);
      const expected = { bg: getComputedStyle(probe).backgroundColor, fg: getComputedStyle(probe).color };
      probe.remove();
      const pill = getComputedStyle(document.querySelector('[role="tablist"][aria-label="News sections"] [aria-selected="true"]'));
      return { expected, pill: { bg: pill.backgroundColor, fg: pill.color } };
    });
    assert.deepEqual(colours.pill, colours.expected);
    await shot(page, 'forced-home');
    await page.getByTestId('news-full-coverage-button').first().click();
    assert.equal(await page.locator('.news-hero-wash').evaluate((element) => getComputedStyle(element).display), 'none');
    await page.getByRole('button', { name: 'Back to News' }).click();
    await firstHit(page).click();
    await page.locator('[data-testid="news-reader"][data-status="ok"]').waitFor();
    assert.equal(await page.locator('.news-rd-wash').evaluate((element) => getComputedStyle(element).display), 'none');
    const progress = await page.locator('.news-rd-prog i').evaluate((element) => getComputedStyle(element).backgroundColor);
    assert.equal(progress, colours.expected.bg);
    await settle(page, 450); // the open morph has finished
    await shot(page, 'forced-reader');
  });
});
