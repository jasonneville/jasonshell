import { fireEvent, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { mountNewsTab, stopNewsTab } from '../support/newsTabHarness';
import { OUTLETS, hex, newsFailure, newsFeed, newsState } from '../support/newsFixtures';

// IslandNewsTab (docs/plans/island-news-tab.md sections 3.2 to 3.12): the pills tablist (roving, automatic activation), the
// feed tabpanel, section headings, row names, the coverage chip and Full coverage, feed states, Local hidden without a
// region, Up/Down between rows and the Esc ladder's preventDefault. Rust is faked by tests/support/newsTabHarness.ts.
// Only `Date` is faked (frozen): ages ("1 h ago") and read pruning are deterministic while timers and microtasks stay real.
beforeEach(() => {
  vi.useFakeTimers({ toFake: ['Date'] });
  vi.setSystemTime(1_765_190_000_000);
});
afterEach(() => {
  stopNewsTab();
  vi.restoreAllMocks();
  vi.useRealTimers();
});

const tabs = () => within(screen.getByRole('tablist', { name: 'News sections' })).getAllByRole('tab');
const tab = (name: string) => screen.getByRole('tab', { name });
const feed = () => screen.getByTestId('news-feed');
const ready = () => screen.findAllByTestId('news-cluster');
const hit = (n: number) => document.querySelector<HTMLButtonElement>(`.news-main [data-hit-id="${hex(n)}"]`)!;
const escape = (target: EventTarget = document.activeElement ?? document.body) => {
  const event = new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true });
  target.dispatchEvent(event);
  return event;
};
const key = (target: Element, name: string) => fireEvent.keyDown(target, { key: name });

describe('section pills', () => {
  it('is a tablist named "News sections": Home, For you, Following, Local, then the topics in their fixed order', async () => {
    await mountNewsTab();
    await ready();
    expect(tabs().map((element) => element.textContent?.trim())).toEqual(['Home', 'For you', 'Following', 'Local', 'Tech', 'Science', 'Space', 'World', 'Business', 'Climate', 'Health', 'Sports']);
    const panel = screen.getByRole('tabpanel');
    for (const element of tabs()) expect(element.getAttribute('aria-controls')).toBe(panel.id);
    expect(panel.getAttribute('aria-labelledby')).toBe(tab('Home').id);
    expect(tab('Home').getAttribute('aria-selected')).toBe('true');
    expect(tabs().map((element) => element.tabIndex)).toEqual([0, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1]);
  });

  it('arrow keys, Home and End move and activate (wrapping), and focus follows', async () => {
    await mountNewsTab();
    await ready();
    tab('Home').focus();
    key(tab('Home'), 'ArrowRight');
    await waitFor(() => expect(tab('For you').getAttribute('aria-selected')).toBe('true'));
    expect(document.activeElement).toBe(tab('For you'));
    expect(screen.getByRole('tabpanel').getAttribute('aria-labelledby')).toBe(tab('For you').id);
    key(tab('For you'), 'End');
    await waitFor(() => expect(document.activeElement).toBe(tab('Sports')));
    expect(tab('Sports').getAttribute('aria-selected')).toBe('true');
    key(tab('Sports'), 'ArrowRight');
    await waitFor(() => expect(document.activeElement).toBe(tab('Home')));
    key(tab('Home'), 'ArrowLeft');
    await waitFor(() => expect(document.activeElement).toBe(tab('Sports')));
    key(tab('Sports'), 'Home');
    await waitFor(() => expect(tab('Home').getAttribute('aria-selected')).toBe('true'));
  });

  it('a pill key is consumed (preventDefault), so the carousel does not also act on it', async () => {
    await mountNewsTab();
    await ready();
    const event = new KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true, cancelable: true });
    tab('Home').dispatchEvent(event);
    expect(event.defaultPrevented).toBe(true);
  });

  it('hides the Local pill and the Local section when the feed has no region', async () => {
    await mountNewsTab({ feed: () => newsFeed({ nowMs: Date.now(), localRegion: null }) });
    await ready();
    expect(tabs().map((element) => element.textContent?.trim())).not.toContain('Local');
    expect(screen.queryByRole('button', { name: 'Local, see all' })).toBeNull();
  });
});

describe('home and sections', () => {
  it('Home shows Top stories as clusters, then For you, Local (with the region) and topic sections', async () => {
    await mountNewsTab();
    await ready();
    expect(screen.getByRole('button', { name: 'Top stories, see all' })).toBeTruthy();
    expect(screen.getByRole('button', { name: 'For you, see all' })).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Local, see all' })).toBeTruthy();
    expect(screen.getByText('Seattle')).toBeTruthy();
    const cluster = screen.getByRole('region', { name: 'Story: Harbour tunnel plan approved after a long council debate' });
    expect(within(cluster).getByRole('list', { name: 'More coverage' })).toBeTruthy();
    expect(within(cluster).getAllByRole('article')).toHaveLength(3);
  });

  it('a section heading is a button that opens its section pill', async () => {
    await mountNewsTab();
    await ready();
    await fireEvent.click(screen.getByRole('button', { name: 'For you, see all' }));
    await waitFor(() => expect(tab('For you').getAttribute('aria-selected')).toBe('true'));
    expect(document.activeElement).toBe(tab('For you'));
    await fireEvent.click(tab('Home'));
    await fireEvent.click(await screen.findByRole('button', { name: 'Local, see all' }));
    await waitFor(() => expect(tab('Local').getAttribute('aria-selected')).toBe('true'));
    expect(screen.getByText('Seattle · your default Weather city')).toBeTruthy();
    expect(within(feed()).getAllByRole('article')).toHaveLength(2);
  });

  it('Top stories, see all lists up to 12 clusters with Home still the selected pill', async () => {
    await mountNewsTab();
    await ready();
    await fireEvent.click(screen.getByRole('button', { name: 'Top stories, see all' }));
    await waitFor(() => expect(screen.getByTestId('island-news').dataset.section).toBe('top'));
    expect(tab('Home').getAttribute('aria-selected')).toBe('true');
    expect(screen.getByRole('heading', { name: /Top stories/ })).toBeTruthy();
  });

  it('a topic pill has a Follow toggle and its stories grouped by cluster', async () => {
    const h = await mountNewsTab();
    await ready();
    await fireEvent.click(tab('World'));
    const follow = await screen.findByRole('button', { name: 'Follow' });
    expect(follow.getAttribute('aria-pressed')).toBe('false');
    expect(screen.getByRole('region', { name: /^Story: Harbour tunnel/ })).toBeTruthy();
    await fireEvent.click(follow);
    expect(screen.getByRole('button', { name: 'Following' }).getAttribute('aria-pressed')).toBe('true');
    await h.flush();
    expect(h.stored().followed).toEqual(['world']);
  });
});

describe('rows', () => {
  it('the hit button is named "{headline}. {outlet}, {age}" and ". Read" is appended when read', async () => {
    await mountNewsTab({ news: newsState({ read: [{ id: hex(4), at: Date.now() - 60_000 }] }) });
    await ready();
    expect(hit(1).getAttribute('aria-label')).toBe('Harbour tunnel plan approved after a long council debate. Northwind Daily, 1 h ago');
    expect(hit(4).getAttribute('aria-label')).toBe('Chipmaker unveils a quieter laptop processor. Signal & Noise, 2 h ago. Read');
    expect(hit(4).closest('article')?.classList.contains('is-read')).toBe(true);
    const menu = screen.getByRole('button', { name: 'More options for: Harbour tunnel plan approved after a long council debate' });
    expect(menu.getAttribute('aria-haspopup')).toBe('menu');
    expect(menu.getAttribute('aria-expanded')).toBe('false');
  });

  it('Up and Down on a row button move to the next and previous row in the feed', async () => {
    await mountNewsTab();
    await ready();
    const hits = [...feed().querySelectorAll<HTMLElement>('[data-hit]')];
    hits[0].focus();
    key(hits[0], 'ArrowDown');
    expect(document.activeElement).toBe(hits[1]);
    key(hits[1], 'ArrowDown');
    expect(document.activeElement).toBe(hits[2]);
    key(hits[2], 'ArrowUp');
    expect(document.activeElement).toBe(hits[1]);
    hits[0].focus();
    key(hits[0], 'ArrowUp');
    expect(document.activeElement).toBe(hits[0]);
  });

  it('For you rows carry a reason and the +N coverage chip named "Full coverage: N sources"', async () => {
    await mountNewsTab({ news: newsState({ followed: ['tech'] }) });
    await ready();
    await fireEvent.click(tab('For you'));
    await waitFor(() => expect(screen.getAllByText('You follow Tech').length).toBeGreaterThan(0));
    const chip = screen.getByRole('button', { name: 'Full coverage: 3 sources' });
    expect(chip.textContent?.trim()).toBe('+2');
  });
});

describe('Full coverage', () => {
  it('opens from the coverage chip, focuses Back, and Back returns focus to the chip', async () => {
    await mountNewsTab();
    await ready();
    await fireEvent.click(tab('For you'));
    const chip = await screen.findByRole('button', { name: 'Full coverage: 3 sources' });
    chip.focus();
    await fireEvent.click(chip);
    const region = await screen.findByRole('region', { name: 'Full coverage · 3 sources' });
    expect(document.activeElement).toBe(screen.getByRole('button', { name: 'Back to News' }));
    expect(screen.queryByRole('tablist', { name: 'News sections' })).toBeNull();
    expect(within(region).getByRole('heading', { name: 'Top coverage' })).toBeTruthy();
    expect(within(region).getByRole('heading', { name: 'Timeline' })).toBeTruthy();
    expect(within(region).getByRole('button', { name: 'Follow World' })).toBeTruthy();
    await fireEvent.click(screen.getByRole('button', { name: 'Back to News' }));
    await waitFor(() => expect(document.activeElement).toBe(screen.getByRole('button', { name: 'Full coverage: 3 sources' })));
  });

  it('opens from the cluster card button; Escape closes it (preventDefault) and refocuses the opener', async () => {
    await mountNewsTab();
    await ready();
    const opener = screen.getAllByTestId('news-full-coverage-button')[0];
    opener.focus();
    await fireEvent.click(opener);
    await screen.findByRole('region', { name: /^Full coverage · / });
    const event = escape();
    expect(event.defaultPrevented).toBe(true);
    await waitFor(() => expect(screen.queryByTestId('news-full-coverage')).toBeNull());
    await waitFor(() => expect(document.activeElement).toBe(screen.getAllByTestId('news-full-coverage-button')[0]));
  });

  it('Timeline lists the members oldest first', async () => {
    await mountNewsTab();
    await ready();
    await fireEvent.click(screen.getAllByTestId('news-full-coverage-button')[0]);
    const timeline = await screen.findByRole('region', { name: 'Timeline' });
    const names = within(timeline).getAllByRole('button').map((button) => button.getAttribute('aria-label') ?? '');
    expect(names.map((name) => name.split('.')[0])).toEqual(['Tunnel vote ends long council debate', 'Council approves harbour tunnel after debate', 'Harbour tunnel plan approved after a long council debate']);
  });
});

describe('feed states', () => {
  it('loading: "Updating…", a busy tabpanel with skeleton rows and disabled pills', async () => {
    await mountNewsTab({ feed: () => new Promise(() => undefined) });
    expect(await screen.findByTestId('news-loading')).toBeTruthy();
    expect(feed().getAttribute('aria-busy')).toBe('true');
    expect(screen.getByTestId('news-updated').textContent).toBe('Updating…');
    expect(screen.getByRole('button', { name: 'Refresh stories' }).getAttribute('aria-disabled')).toBe('true');
    for (const element of tabs()) expect((element as HTMLButtonElement).disabled).toBe(true);
  });

  it('failed: "Can\'t load the news" with Try again, which forces a refresh and recovers', async () => {
    let fail = true;
    const h = await mountNewsTab({ feed: () => { if (fail) throw newsFailure('offline'); return newsFeed({ nowMs: Date.now() }); } });
    expect(await screen.findByRole('heading', { name: "Can't load the news" })).toBeTruthy();
    expect(screen.getByText(/You're offline and there are no saved stories yet/)).toBeTruthy();
    fail = false;
    await fireEvent.click(screen.getByRole('button', { name: 'Try again' }));
    await ready();
    expect(h.calls('news_feed').at(-1)).toEqual({ force: true });
  });

  it('offline banner over a stale feed, with Retry; the feed stays usable', async () => {
    const h = await mountNewsTab({ feed: () => newsFeed({ nowMs: Date.now(), stale: true }) });
    await ready();
    expect(screen.getByTestId('news-offline').textContent).toMatch(/You're offline\. Showing stories saved at/);
    expect(screen.getByTestId('news-updated').textContent).toMatch(/^Offline · saved /);
    h.onFeed(() => newsFeed({ nowMs: Date.now() }));
    await fireEvent.click(screen.getByRole('button', { name: 'Retry' }));
    await waitFor(() => expect(screen.queryByTestId('news-offline')).toBeNull());
  });

  it('empty: every outlet hidden shows "No stories to show"; Show all sources saves and refills the feed', async () => {
    const h = await mountNewsTab({ news: newsState({ hiddenOutlets: OUTLETS.map((outlet) => outlet.id) }) });
    expect(await screen.findByRole('heading', { name: 'No stories to show' })).toBeTruthy();
    expect(screen.getByText(/Every source is hidden/)).toBeTruthy();
    expect((tab('Following') as HTMLButtonElement).disabled).toBe(false);
    await fireEvent.click(screen.getByRole('button', { name: 'Show all sources' }));
    await ready();
    await h.flush();
    expect(h.stored().hiddenOutlets).toEqual([]);
  });

  it('empty: Choose sources opens Following', async () => {
    await mountNewsTab({ news: newsState({ hiddenOutlets: OUTLETS.map((outlet) => outlet.id) }) });
    await fireEvent.click(await screen.findByRole('button', { name: 'Choose sources' }));
    await waitFor(() => expect(tab('Following').getAttribute('aria-selected')).toBe('true'));
    expect(screen.getByTestId('news-following')).toBeTruthy();
  });

  it('partial: no banner; Following lists the failed outlet as "Couldn\'t update"', async () => {
    await mountNewsTab({ feed: () => newsFeed({ nowMs: Date.now(), failedOutlets: ['orbit'] }) });
    await ready();
    expect(screen.queryByTestId('news-offline')).toBeNull();
    await fireEvent.click(tab('Following'));
    const row = (await screen.findAllByTestId('news-source-row')).find((element) => element.textContent?.includes('Orbit Weekly'))!;
    expect(row.textContent).toContain("Couldn't update");
  });

  it('Refresh asks Rust for a forced feed and announces "Stories updated"', async () => {
    const h = await mountNewsTab();
    await ready();
    await new Promise((resolve) => setTimeout(resolve, 1100));
    await fireEvent.click(screen.getByRole('button', { name: 'Refresh stories' }));
    await waitFor(() => expect(screen.getByTestId('news-live').textContent).toBe('Stories updated'));
    expect(h.calls('news_feed').at(-1)).toEqual({ force: true });
  });
});

describe('Esc ladder', () => {
  it('with nothing open, News does not handle Escape (the surface hides the panel)', async () => {
    await mountNewsTab();
    await ready();
    hit(1).focus();
    expect(escape().defaultPrevented).toBe(false);
  });

  it('step 1 (menu) runs before step 4 (Full coverage), one layer per press, each preventing the default', async () => {
    await mountNewsTab();
    await ready();
    await fireEvent.click(screen.getAllByTestId('news-full-coverage-button')[0]);
    const region = await screen.findByTestId('news-full-coverage');
    const dots = within(region).getAllByRole('button', { name: /^More options for: / })[0];
    await fireEvent.click(dots);
    await screen.findByRole('menu');
    expect(escape().defaultPrevented).toBe(true);
    await waitFor(() => expect(screen.queryByRole('menu')).toBeNull());
    expect(document.activeElement).toBe(dots);
    expect(screen.getByTestId('news-full-coverage')).toBeTruthy();
    expect(escape().defaultPrevented).toBe(true);
    await waitFor(() => expect(screen.queryByTestId('news-full-coverage')).toBeNull());
    expect(escape().defaultPrevented).toBe(false);
  });
});

describe('letter shortcuts (P3-D1)', () => {
  const press = (name: string, init: KeyboardEventInit = {}, target: EventTarget = document.activeElement ?? document.body) => {
    const event = new KeyboardEvent('keydown', { key: name, bubbles: true, cancelable: true, ...init });
    target.dispatchEvent(event);
    return event;
  };
  const hits = () => [...document.querySelectorAll<HTMLElement>('.news-main [data-hit]')];

  it('j and k move focus between row hits (first row from outside any row, clamped at the ends)', async () => {
    await mountNewsTab();
    await ready();
    const all = hits();
    expect(press('j', {}, document.body).defaultPrevented).toBe(true);
    expect(document.activeElement).toBe(all[0]);
    press('j');
    expect(document.activeElement).toBe(all[1]);
    press('k');
    press('k');
    expect(document.activeElement).toBe(all[0]);
  });

  it('m opens the focused row menu; r forces a refresh; [ and ] step the section pills', async () => {
    const h = await mountNewsTab();
    await ready();
    hit(1).focus();
    expect(press('m').defaultPrevented).toBe(true);
    await screen.findByRole('menu');
    // While the menu is open the shortcuts are idle.
    expect(press('j').defaultPrevented).toBe(false);
    expect(press('r').defaultPrevented).toBe(false);
    escape();
    await waitFor(() => expect(screen.queryByRole('menu')).toBeNull());
    const before = h.calls('news_feed').length;
    press('r');
    await waitFor(() => expect(h.calls('news_feed').length).toBe(before + 1));
    expect(h.calls('news_feed').at(-1)).toEqual({ force: true });
    press(']', {}, document.body);
    await waitFor(() => expect(tab('For you').getAttribute('aria-selected')).toBe('true'));
    expect(document.activeElement).toBe(tab('For you'));
    press('[');
    await waitFor(() => expect(tab('Home').getAttribute('aria-selected')).toBe('true'));
    press('[');
    await waitFor(() => expect(tab('Sports').getAttribute('aria-selected')).toBe('true'));
  });

  it('ignores modifiers, editable targets, handled events and an open reader; the Esc ladder and digits are untouched', async () => {
    await mountNewsTab();
    await ready();
    hit(1).focus();
    for (const init of [{ ctrlKey: true }, { altKey: true }, { metaKey: true }]) expect(press('j', init).defaultPrevented).toBe(false);
    expect(document.activeElement).toBe(hit(1));
    const input = document.createElement('input');
    document.body.append(input);
    input.focus();
    expect(press('j', {}, input).defaultPrevented).toBe(false);
    input.remove();
    hit(1).focus();
    await fireEvent.click(hit(1));
    await screen.findByTestId('news-reader-layer');
    expect(press('j').defaultPrevented).toBe(false);
    expect(press('[').defaultPrevented).toBe(false);
    expect(press('1').defaultPrevented).toBe(false);
    expect(escape().defaultPrevented).toBe(true);
  });
});

describe('images across close and reopen', () => {
  it('a mounted tab asks for its thumbnails and favicons again after release() then start()', async () => {
    const h = await mountNewsTab();
    await ready();
    await waitFor(() => expect(document.querySelector('[data-testid="news-art"][data-art="image"]')).not.toBeNull());
    const first = h.calls('news_image').length;
    expect(first).toBeGreaterThan(0);
    h.controller.release();
    await waitFor(() => expect(document.querySelector('[data-testid="news-art"][data-art="image"]')).toBeNull());
    // Closed: nothing loads behind the panel's back.
    await new Promise((resolve) => setTimeout(resolve, 30));
    expect(h.calls('news_image').length).toBe(first);
    h.controller.start();
    await waitFor(() => expect(h.calls('news_image').length).toBeGreaterThan(first));
    await waitFor(() => expect(document.querySelector('[data-testid="news-art"][data-art="image"]')).not.toBeNull());
  });
});

describe('home after More / Fewer', () => {
  it('a story never shows twice on Home once For you keeps its pinned head', async () => {
    await mountNewsTab();
    await ready();
    const section = screen.getByRole('button', { name: 'For you, see all' }).closest('section')!;
    const rows = [...section.querySelectorAll<HTMLElement>('[data-hit]')];
    expect(rows.length).toBeGreaterThan(1);
    const dots = rows[rows.length - 1].closest('article, li')!.querySelector<HTMLButtonElement>('button[aria-label^="More options for: "]')!;
    await fireEvent.click(dots);
    await fireEvent.click(await screen.findByRole('menuitem', { name: /More stories like this/ }));
    await waitFor(() => expect(screen.getByTestId('news-toast')).toBeTruthy());
    const ids = [...feed().querySelectorAll<HTMLElement>('.news-main [data-hit-id]')].filter((el) => !el.closest('[hidden]')).map((el) => el.dataset.hitId);
    expect(new Set(ids).size).toBe(ids.length);
  });
});
