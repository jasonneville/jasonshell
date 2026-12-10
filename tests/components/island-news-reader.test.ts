import { fireEvent, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { mountNewsTab, stopNewsTab } from '../support/newsTabHarness';
import { hex, newsArticle, newsFailure, newsState } from '../support/newsFixtures';

// NewsReader and NewsReaderTextMenu (plan 3.9 to 3.12, P2): a row opens the reader (focus on Back, "Opened ..." announced,
// `news_article` for that story id), typed blocks render as elements, the loading / unsupported / paywall / error states, the
// end block (More / Less like this, Up next), the Aa popover (radiogroups, width hidden below medium) and the Esc ladder
// steps 2 and 3 with focus returning to the row. jsdom has no Web Animations, so open and close finish at once.
afterEach(() => {
  stopNewsTab();
  vi.restoreAllMocks();
});

const TUNNEL = 'Harbour tunnel plan approved after a long council debate';
const hitFor = (n: number) => [...document.querySelectorAll<HTMLButtonElement>(`.news-main [data-hit-id="${hex(n)}"]`)].find((hit) => !hit.closest('[hidden]'))!;
const reader = () => screen.getByTestId('news-reader');
const barBack = () => within(screen.getByTestId('news-reader-bar')).getByRole('button', { name: 'Back to News' });
const escape = () => {
  const event = new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true });
  (document.activeElement ?? document.body).dispatchEvent(event);
  return event;
};

async function openReader(options: Parameters<typeof mountNewsTab>[0] = {}, n = 1) {
  const h = await mountNewsTab(options);
  await screen.findAllByTestId('news-cluster');
  const hit = hitFor(n);
  hit.focus();
  await fireEvent.click(hit);
  await screen.findByTestId('news-reader');
  return { h, hit };
}

describe('opening and closing', () => {
  it('a row opens the reader as a region named by its h1; focus goes to Back; the open is announced', async () => {
    const { h } = await openReader();
    const region = await screen.findByRole('region', { name: TUNNEL });
    expect(within(region).getByRole('heading', { level: 1, name: TUNNEL })).toBeTruthy();
    await waitFor(() => expect(document.activeElement).toBe(barBack()));
    expect(screen.getByTestId('news-live').textContent).toBe(`Opened ${TUNNEL}`);
    expect(h.calls('news_article')).toEqual([{ storyId: hex(1) }]);
    expect(h.calls('news_open_original')).toEqual([]);
    expect(screen.getByRole('button', { name: 'Text options' }).getAttribute('aria-haspopup')).toBe('dialog');
    expect(screen.getByRole('button', { name: 'Open in browser' })).toBeTruthy();
    const progress = screen.getByRole('progressbar', { name: 'Reading progress' });
    expect([progress.getAttribute('aria-valuemin'), progress.getAttribute('aria-valuemax'), progress.getAttribute('aria-valuenow')]).toEqual(['0', '100', '0']);
  });

  it('the feed under the reader is inert (the reader never traps focus; the carousel stays usable)', async () => {
    await openReader();
    const main = document.querySelector<HTMLElement>('.news-main')!;
    expect(main.hasAttribute('inert') || (main as HTMLElement & { inert?: boolean }).inert === true).toBe(true);
  });

  it('Escape closes it (preventDefault), focus returns to that row marked read, "Back to News" is announced', async () => {
    const { h } = await openReader();
    await screen.findByRole('region', { name: TUNNEL });
    expect(escape().defaultPrevented).toBe(true);
    await waitFor(() => expect(screen.queryByTestId('news-reader')).toBeNull());
    await waitFor(() => expect(document.activeElement).toBe(hitFor(1)));
    expect(hitFor(1).getAttribute('aria-label')).toMatch(/\. Read$/);
    expect(screen.getByTestId('news-live').textContent).toBe('Back to News');
    await h.flush();
    expect(h.stored().read.map((entry: { id: string }) => entry.id)).toContain(hex(1));
  });

  it('Back and Back to News both close and return focus to the row', async () => {
    await openReader();
    await screen.findByTestId('news-reader-bar');
    await fireEvent.click(barBack());
    await waitFor(() => expect(document.activeElement).toBe(hitFor(1)));
    await fireEvent.click(hitFor(1));
    const end = await screen.findByTestId('news-reader-end');
    await fireEvent.click(within(end).getByRole('button', { name: 'Back to News' }));
    await waitFor(() => expect(document.activeElement).toBe(hitFor(1)));
  });

  it('when the row is gone on close (its outlet now hidden), focus goes to the feed tabpanel', async () => {
    const { h } = await openReader();
    await screen.findByRole('region', { name: TUNNEL });
    h.controller.hideOutlet('northwind');
    await fireEvent.click(barBack());
    await waitFor(() => expect(screen.queryByTestId('news-reader')).toBeNull());
    await waitFor(() => expect(document.activeElement).toBe(screen.getByRole('tabpanel')));
  });

  it('Up next opens the next unread For you story with a fade and keeps focus on Back', async () => {
    const { h } = await openReader();
    const next = await screen.findByTestId('news-reader-next');
    const button = within(next).getByRole('button', { name: /^Up next: / });
    await fireEvent.click(button);
    await waitFor(() => expect(h.calls('news_article')).toHaveLength(2));
    expect(h.calls('news_article')[1].storyId).not.toBe(hex(1));
    await waitFor(() => expect(document.activeElement).toBe(barBack()));
  });
});

describe('content', () => {
  it('renders the typed blocks as elements (no HTML): paragraph spans, h2, blockquote, list, and a link by label and host', async () => {
    await openReader();
    const region = await screen.findByRole('region', { name: TUNNEL });
    await waitFor(() => expect(reader().dataset.status).toBe('ok'));
    expect(within(region).getByRole('heading', { level: 2, name: 'What happens next' })).toBeTruthy();
    expect(region.querySelector('blockquote')?.textContent).toBe('It was time to decide.');
    expect(region.querySelector('strong')?.textContent).toBe('ending');
    expect(within(region).getAllByRole('listitem').map((item) => item.textContent)).toEqual(expect.arrayContaining(['Design review', 'Permits', 'Tender']));
    expect(region.textContent).toContain('The full plan (example.test)');
    expect(region.querySelector('a')).toBeNull();
    expect(screen.getByText(/^By Ada Reporter · .+ ago · 3 min read$/)).toBeTruthy();
  });

  it('"In short" is a disclosure open by default, labelled "from the article"', async () => {
    await openReader();
    const summary = await screen.findByTestId('news-reader-summary');
    const toggle = within(summary).getByRole('button', { name: /In short/ });
    expect(toggle.textContent).toContain('from the article');
    expect(toggle.getAttribute('aria-expanded')).toBe('true');
    const list = document.getElementById(toggle.getAttribute('aria-controls')!)!;
    expect(list.hidden).toBe(false);
    expect(within(list).getAllByRole('listitem')).toHaveLength(2);
    await fireEvent.click(toggle);
    expect(toggle.getAttribute('aria-expanded')).toBe('false');
    expect(list.hidden).toBe(true);
  });

  it('"In short" is absent when the article has no summary', async () => {
    await openReader({ article: () => newsArticle('ok', { summary: [] }) });
    await waitFor(() => expect(reader().dataset.status).toBe('ok'));
    expect(screen.queryByTestId('news-reader-summary')).toBeNull();
  });

  it('More like this / Less like this are pressed chips that send the signal and toast', async () => {
    const { h } = await openReader();
    const end = await screen.findByTestId('news-reader-end');
    const more = within(end).getByRole('button', { name: 'More like this' });
    await fireEvent.click(more);
    expect(more.getAttribute('aria-pressed')).toBe('true');
    expect(screen.getByTestId('news-toast').textContent).toContain('More stories about World');
    await h.flush();
    expect(h.stored().topics.world.w).toBeGreaterThan(0.3);
  });

  it('a full article shows no partial note', async () => {
    await openReader();
    await waitFor(() => expect(reader().dataset.status).toBe('ok'));
    expect(screen.queryByTestId('news-reader-partial')).toBeNull();
  });

  it('a partial article (the feed text only) is a normal reader page with the note and "Open in browser for the full story"', async () => {
    const summary = 'The council approved the tunnel plan on Tuesday after a long debate about cost and traffic.';
    const partial = newsArticle('ok', { partial: true, summary: [], dek: null, byline: null, readMinutes: 1, blocks: [{ kind: 'paragraph', spans: [{ kind: 'text', text: summary }] }] });
    const { h } = await openReader({ article: () => partial });
    await waitFor(() => expect(reader().dataset.status).toBe('ok'));
    expect(screen.queryByTestId('news-reader-fallback')).toBeNull();
    expect(screen.getByText(summary)).toBeTruthy();
    const note = screen.getByTestId('news-reader-partial');
    expect(note.textContent).toContain('This is only the part of the story that Northwind Daily shares in its feed.');
    expect(screen.queryByTestId('news-reader-summary')).toBeNull();
    // The end block still follows, and the note sits between the text and it.
    const end = screen.getByTestId('news-reader-end');
    expect(note.compareDocumentPosition(end) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    await fireEvent.click(within(note).getByRole('button', { name: 'Open in browser for the full story' }));
    await waitFor(() => expect(h.calls('news_open_original')).toEqual([{ storyId: hex(1) }]));
  });

  it('Open in browser (bar and source note) asks Rust with the story id and shows no toast', async () => {
    const { h } = await openReader();
    await fireEvent.click(await screen.findByRole('button', { name: 'Open in browser' }));
    await fireEvent.click(screen.getByRole('button', { name: 'the original page' }));
    await waitFor(() => expect(h.calls('news_open_original')).toEqual([{ storyId: hex(1) }, { storyId: hex(1) }]));
    expect(screen.queryByTestId('news-toast')).toBeNull();
  });
});

describe('states', () => {
  it('loading: busy skeleton with the source and headline already shown', async () => {
    await openReader({ article: () => new Promise(() => undefined) });
    expect(reader().dataset.status).toBe('loading');
    expect(reader().querySelector('[aria-busy="true"]')).not.toBeNull();
    expect(screen.getByRole('heading', { level: 1, name: TUNNEL })).toBeTruthy();
    expect(screen.getByText('Loading the story')).toBeTruthy();
  });

  it('unsupported: "This story can\'t be shown here"; Back to stories returns focus to the row', async () => {
    await openReader({ article: () => newsArticle('unsupported') });
    const fallback = await screen.findByTestId('news-reader-fallback');
    expect(fallback.textContent).toContain("This story can't be shown here");
    expect(fallback.textContent).toContain('No readable text could be found for this story from Northwind Daily. Open the original to read it.');
    expect(within(fallback).getByRole('button', { name: 'Open in browser' })).toBeTruthy();
    await fireEvent.click(within(fallback).getByRole('button', { name: 'Back to stories' }));
    await waitFor(() => expect(document.activeElement).toBe(hitFor(1)));
  });

  it('paywall: head, dek and the first paragraph hidden from AT, then the subscribers card', async () => {
    await openReader({ article: () => newsArticle('paywall') });
    const fallback = await screen.findByTestId('news-reader-fallback');
    expect(fallback.textContent).toContain('Northwind Daily keeps this story for subscribers');
    expect(screen.getByText('The vote ended a debate that began last spring.')).toBeTruthy();
    const faded = reader().querySelector('.news-rd-fade');
    expect(faded?.getAttribute('aria-hidden')).toBe('true');
    expect(within(fallback).getByRole('button', { name: 'Back to stories' })).toBeTruthy();
  });

  it('error: "Couldn\'t load this story" with Try again as the primary action, which fetches again', async () => {
    let fail = true;
    const { h } = await openReader({ article: () => { if (fail) throw newsFailure('offline'); return newsArticle('ok'); } });
    const fallback = await screen.findByTestId('news-reader-fallback');
    expect(fallback.textContent).toContain("Couldn't load this story");
    expect(within(fallback).queryByRole('button', { name: 'Back to stories' })).toBeNull();
    fail = false;
    await fireEvent.click(within(fallback).getByRole('button', { name: 'Try again' }));
    await waitFor(() => expect(reader().dataset.status).toBe('ok'));
    expect(h.calls('news_article')).toHaveLength(2);
  });
});

describe('text options', () => {
  it('Aa opens a non-modal dialog with a Text size radiogroup; arrows change the size and it persists', async () => {
    const { h } = await openReader({ news: newsState() });
    const aa = await screen.findByRole('button', { name: 'Text options' });
    await fireEvent.click(aa);
    expect(aa.getAttribute('aria-expanded')).toBe('true');
    const dialog = screen.getByRole('dialog', { name: 'Text options' });
    const sizes = within(within(dialog).getByRole('radiogroup', { name: 'Text size' })).getAllByRole('radio');
    expect(sizes.map((radio) => radio.getAttribute('aria-label'))).toEqual(['Small', 'Medium', 'Large', 'Extra large']);
    expect(sizes[1].getAttribute('aria-checked')).toBe('true');
    expect(document.activeElement).toBe(sizes[1]);
    fireEvent.keyDown(sizes[1], { key: 'ArrowRight' });
    await waitFor(() => expect(within(dialog).getByRole('radio', { name: 'Large' }).getAttribute('aria-checked')).toBe('true'));
    expect(reader().style.getPropertyValue('--news-fs')).toBe('19px');
    await h.flush();
    expect(h.stored().reader).toEqual({ size: 'l', width: 'normal' });
  });

  it('Line width is hidden below the medium tier, with a note', async () => {
    await openReader();
    await fireEvent.click(await screen.findByRole('button', { name: 'Text options' }));
    const dialog = screen.getByRole('dialog', { name: 'Text options' });
    expect(within(dialog).queryByRole('radiogroup', { name: 'Line width' })).toBeNull();
    expect(dialog.textContent).toContain('Line width applies when the panel is wider.');
  });

  it('Line width shows from the medium tier and persists', async () => {
    const { h } = await openReader({ width: 760 });
    await fireEvent.click(await screen.findByRole('button', { name: 'Text options' }));
    const group = screen.getByRole('radiogroup', { name: 'Line width' });
    await fireEvent.click(within(group).getByRole('radio', { name: 'Wide' }));
    expect(reader().style.getPropertyValue('--news-mw')).toBe('760px');
    await h.flush();
    expect(h.stored().reader.width).toBe('wide');
  });

  it('Esc step 2 closes the text options first (focus to Aa), then step 3 closes the reader', async () => {
    await openReader();
    const aa = await screen.findByRole('button', { name: 'Text options' });
    await fireEvent.click(aa);
    screen.getByRole('radio', { name: 'Medium' }).focus();
    expect(escape().defaultPrevented).toBe(true);
    await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Text options' })).toBeNull());
    expect(document.activeElement).toBe(aa);
    expect(screen.getByTestId('news-reader')).toBeTruthy();
    expect(escape().defaultPrevented).toBe(true);
    await waitFor(() => expect(screen.queryByTestId('news-reader')).toBeNull());
  });
});

describe('leaving the News tab with the reader open', () => {
  it('closes the reader: controller state cleared, story read, dwell signal counted', async () => {
    const { h } = await openReader();
    expect(h.controller.readerOpen).toBe(true);
    h.unmountView();
    expect(h.controller.readerOpen).toBe(false);
    expect(h.controller.article).toBeNull();
    expect(h.controller.isRead(hex(1))).toBe(true);
    expect(h.controller.announcement).toBe('Back to News');
    // A second open starts clean (digit keys are not held by a stale reader).
    h.controller.openReader(h.controller.story(hex(2))!);
    expect(h.controller.readerOpen).toBe(true);
    h.controller.closeReader();
    expect(h.controller.readerOpen).toBe(false);
  });
});
