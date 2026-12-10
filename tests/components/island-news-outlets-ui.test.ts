import { fireEvent, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { mountNewsTab, stopNewsTab, type NewsTabHarness } from '../support/newsTabHarness';
import { newsFailure, newsFeed, newsState, type NewsFailureKind } from '../support/newsFixtures';

// Following "Add an outlet" (plan 15, P3-B1/B2) at the component level: the labelled https field with Add (busy while Rust
// validates and fetches, off at 5 of 5 with the reason), one plain-words message per refusal kind, the polite announcement,
// focus (stays on the field after an error; back to the field, or the new row's Hide at 5 of 5, after a success), Remove on
// a user-added row (no confirm; Undo through the toast), and the letter shortcuts staying idle while typing in the field.
afterEach(() => {
  observer?.disconnect();
  observer = null;
  stopNewsTab();
  vi.restoreAllMocks();
});

const idOf = (url: string) => `u${[...url].reduce((hash, ch) => Math.imul(hash ^ ch.codePointAt(0)!, 0x01000193) >>> 0, 0x811c9dc5).toString(16).padStart(8, '0')}`;
const entry = (url: string, name: string) => ({ id: idOf(url), name, feedUrl: url });
const URL_A = 'https://blog.example.org/feed.xml';
const URL_B = 'https://news.example.net/rss';

async function openFollowing(news?: unknown): Promise<NewsTabHarness> {
  vi.spyOn(console, 'error').mockImplementation(() => undefined);
  let harness: NewsTabHarness | null = null;
  // Like Rust: the feed lists the saved custom outlets (custom: true).
  const feed = () => newsFeed({ nowMs: Date.now(), customOutlets: (harness?.customSaved() ?? (news as any)?.customOutlets ?? []).map(({ id, name }: any) => ({ id, name })) });
  harness = await mountNewsTab({ ...(news ? { news } : {}), feed });
  await screen.findAllByTestId('news-cluster');
  await fireEvent.click(screen.getByRole('tab', { name: 'Following' }));
  await screen.findByTestId('news-following');
  // Every text the polite live region carried, in order.
  announced = [];
  const region = screen.getByTestId('news-live');
  observer?.disconnect();
  observer = new MutationObserver(() => announced.push(region.textContent ?? ''));
  observer.observe(region, { childList: true, characterData: true, subtree: true });
  return harness;
}
let announced: string[] = [];
let observer: MutationObserver | null = null;

const field = () => screen.getByRole('textbox', { name: 'Feed address' }) as HTMLInputElement;
const addButton = () => within(screen.getByTestId('news-add-outlet')).getByRole('button', { name: /^(Add|Adding…)$/ }) as HTMLButtonElement;
const live = () => screen.getByTestId('news-live').textContent ?? '';
async function submit(value: string) {
  await fireEvent.input(field(), { target: { value } });
  field().focus();
  await fireEvent.submit(screen.getByTestId('news-add-outlet'));
}
const row = (name: string) => screen.getAllByTestId('news-source-row').find((element) => element.textContent?.includes(name));

describe('Add an outlet', () => {
  it('is a labelled form inside Sources with an https field, Add, and the privacy note', async () => {
    await openFollowing();
    const form = screen.getByRole('form', { name: 'Add an outlet' });
    expect(form.compareDocumentPosition(screen.getByRole('list', { name: 'Sources' })) & Node.DOCUMENT_POSITION_PRECEDING).toBeTruthy();
    expect(field().getAttribute('type')).toBe('url');
    expect(field().placeholder).toMatch(/https/);
    expect(field().disabled).toBe(false);
    expect(addButton().disabled).toBe(false);
    expect(screen.getByTestId('news-add-note').textContent).toMatch(/fetched only from their own site and shown only in this panel/);
    expect(field().getAttribute('aria-describedby')).toContain(screen.getByTestId('news-add-note').id);
  });

  it('a non-https address is refused in plain words without a Rust call; focus stays on the field', async () => {
    const h = await openFollowing();
    await submit('ftp://blog.example.org/feed');
    const error = await screen.findByTestId('news-add-error');
    expect(error.textContent).toBe("That isn't a usable address. Use an https link to a news feed.");
    expect(field().getAttribute('aria-invalid')).toBe('true');
    expect(field().getAttribute('aria-describedby')).toContain(error.id);
    expect(document.activeElement).toBe(field());
    expect(live()).toContain("That isn't a usable address");
    expect(h.calls('news_add_outlet')).toHaveLength(0);
    // Typing clears the error.
    await fireEvent.input(field(), { target: { value: 'https://' } });
    expect(screen.queryByTestId('news-add-error')).toBeNull();
    expect(field().getAttribute('aria-invalid')).toBeNull();
  });

  it('an empty submit is the same invalid-address message', async () => {
    await openFollowing();
    await submit('   ');
    expect((await screen.findByTestId('news-add-error')).textContent).toMatch(/isn't a usable address/);
  });

  it.each<[NewsFailureKind, RegExp]>([
    ['invalidInput', /^That isn't a usable address\. Use an https link to a news feed\.$/],
    ['unreachable', /^Couldn't reach that address\./],
    ['notAFeed', /^That address isn't a news feed with recent stories\.$/],
    ['duplicateOutlet', /^You've already added that source\.$/],
    ['tooManyOutlets', /^You can add up to 5 sources\. Remove one to add another\.$/],
    ['offline', /^Couldn't reach that address\./]
  ])('Rust refusing with %s shows its message, keeps the address and focus, and announces it', async (kind, message) => {
    const h = await openFollowing();
    h.onAddOutlet(() => { throw newsFailure(kind); });
    await submit(URL_A);
    const error = await screen.findByTestId('news-add-error');
    expect(error.textContent).toMatch(message);
    expect(field().value).toBe(URL_A);
    expect(document.activeElement).toBe(field());
    expect(live()).toMatch(/^Couldn't add the source\./);
    expect(h.customSaved()).toEqual([]);
  });

  it('a duplicate of a saved outlet is refused before Rust', async () => {
    const h = await openFollowing(newsState({ customOutlets: [entry(URL_A, 'blog.example.org')] } as never));
    await submit(URL_A);
    expect((await screen.findByTestId('news-add-error')).textContent).toBe("You've already added that source.");
    expect(h.calls('news_add_outlet')).toHaveLength(0);
  });

  it('success: sends the trimmed address, clears the field, lists the row with Remove, toasts with Undo, announces, focus on the field', async () => {
    const h = await openFollowing();
    await submit(`  ${URL_A}  `);
    await waitFor(() => expect(field().value).toBe(''));
    await waitFor(() => expect(row('blog.example.org')).toBeTruthy());
    expect(h.calls('news_add_outlet')).toEqual([{ feedUrl: URL_A }]);
    expect(screen.queryByTestId('news-add-error')).toBeNull();
    const added = row('blog.example.org')!;
    expect(added.textContent).toContain('Added by you');
    expect(within(added).getByRole('button', { name: 'Remove blog.example.org' })).toBeTruthy();
    expect(within(added).getByRole('button', { name: 'Hide stories from blog.example.org' })).toBeTruthy();
    const toast = screen.getByTestId('news-toast');
    expect(toast.textContent).toContain('Added blog.example.org');
    expect(within(toast).getByRole('button', { name: 'Undo' })).toBeTruthy();
    // The forced refresh that follows may replace the live text with "Stories updated" later; the add was announced first.
    expect(announced).toContain('Added blog.example.org. Undo available');
    await waitFor(() => expect(document.activeElement).toBe(field()));
    // The fixed outlets have Hide only.
    expect(within(row('Harbor Post')!).queryByRole('button', { name: /^Remove/ })).toBeNull();
  });

  it('a saved outlet the feed does not list yet waits in Sources as Name (host)', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => undefined);
    await mountNewsTab({
      news: newsState({ customOutlets: [entry(URL_A, 'Example Daily')] } as never),
      feed: () => newsFeed({ nowMs: Date.now(), customOutlets: [] })
    });
    await screen.findAllByTestId('news-cluster');
    await fireEvent.click(screen.getByRole('tab', { name: 'Following' }));
    await screen.findByTestId('news-following');
    expect(row('Example Daily (blog.example.org)')).toBeTruthy();
  });

  it('while Rust works the Add button is disabled and aria-busy, the field read-only; a second submit sends nothing', async () => {
    const h = await openFollowing();
    let release!: () => void;
    const gate = new Promise<void>((resolve) => { release = resolve; });
    h.onAddOutlet(async (args) => {
      await gate;
      return { id: idOf(String(args.feedUrl)), name: 'Slow Daily', iconId: null, custom: true };
    });
    await submit(URL_A);
    await waitFor(() => expect(addButton().getAttribute('aria-busy')).toBe('true'));
    expect(addButton().disabled).toBe(true);
    expect(addButton().textContent?.trim()).toBe('Adding…');
    expect(field().readOnly).toBe(true);
    expect(document.activeElement).toBe(field());
    await fireEvent.submit(screen.getByTestId('news-add-outlet'));
    expect(h.calls('news_add_outlet')).toHaveLength(1);
    release();
    await waitFor(() => expect(addButton().getAttribute('aria-busy')).toBeNull());
    expect(addButton().disabled).toBe(false);
    expect(addButton().textContent?.trim()).toBe('Add');
    expect(field().readOnly).toBe(false);
  });

  it('at 5 of 5 the field and Add are disabled with the reason; the fifth add moves focus to the new row\'s Hide', async () => {
    const four = [1, 2, 3, 4].map((n) => entry(`https://n${n}.example.com/feed`, `Outlet ${n}`));
    await openFollowing(newsState({ customOutlets: four } as never));
    expect(screen.getByTestId('news-add-note').textContent).not.toMatch(/5 of 5/);
    await submit(URL_B);
    await waitFor(() => expect(document.activeElement?.getAttribute('aria-label')).toBe('Hide stories from news.example.net'));
    expect(field().disabled).toBe(true);
    expect(addButton().disabled).toBe(true);
    expect(screen.getByTestId('news-add-note').textContent).toMatch(/You've added 5 of 5 sources\. Remove one to add another\./);
    expect(addButton().getAttribute('aria-describedby')).toBe(screen.getByTestId('news-add-note').id);
  });

  it('Remove (no confirm) drops the row, toasts with Undo, returns focus to the field; Undo adds the address again', async () => {
    const h = await openFollowing(newsState({ customOutlets: [entry(URL_A, 'Example Daily')] } as never));
    await waitFor(() => expect(row('Example Daily')).toBeTruthy());
    await fireEvent.click(screen.getByRole('button', { name: 'Remove Example Daily' }));
    await waitFor(() => expect(row('Example Daily')).toBeUndefined());
    expect(h.calls('news_remove_outlet')).toEqual([{ outletId: idOf(URL_A) }]);
    const toast = await screen.findByTestId('news-toast');
    expect(toast.textContent).toContain('Removed Example Daily (blog.example.org)');
    expect(announced).toContain('Removed Example Daily (blog.example.org). Undo available');
    await waitFor(() => expect(document.activeElement).toBe(field()));
    await fireEvent.click(within(toast).getByRole('button', { name: 'Undo' }));
    await waitFor(() => expect(h.calls('news_add_outlet')).toEqual([{ feedUrl: URL_A }]));
    await waitFor(() => expect(h.customSaved().map((saved) => saved.feedUrl)).toEqual([URL_A]));
  });

  it('a failed Remove keeps the row and says so', async () => {
    const h = await openFollowing(newsState({ customOutlets: [entry(URL_A, 'Example Daily')] } as never));
    h.onRemoveOutlet(() => { throw newsFailure('badResponse'); });
    await fireEvent.click(await screen.findByRole('button', { name: 'Remove Example Daily' }));
    expect((await screen.findByTestId('news-remove-error')).textContent).toBe("Example Daily: Couldn't remove that source. Try again.");
    expect(row('Example Daily')).toBeTruthy();
    expect(live()).toContain("Couldn't remove that source");
  });

  it('letter shortcuts (j k m r [ ]) do nothing while typing in the field', async () => {
    const h = await openFollowing();
    const before = h.calls('news_feed').length;
    field().focus();
    for (const key of ['j', 'k', 'm', 'r', '[', ']']) {
      const event = new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true });
      field().dispatchEvent(event);
      expect(event.defaultPrevented, key).toBe(false);
    }
    await new Promise((resolve) => setTimeout(resolve, 50));
    expect(document.activeElement).toBe(field());
    expect(h.calls('news_feed')).toHaveLength(before);
    expect(screen.getByRole('tab', { name: 'Following' }).getAttribute('aria-selected')).toBe('true');
    expect(screen.queryByRole('menu')).toBeNull();
  });
});
