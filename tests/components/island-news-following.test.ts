import { fireEvent, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { mountNewsTab, stopNewsTab } from '../support/newsTabHarness';
import { newsState } from '../support/newsFixtures';

// NewsFollowing (plan 3.6): follow and unfollow topics, suggestions from reading, Hide / Show per outlet, Pause learning and
// Forget my reading (undoable). Every change is persisted through `save_news_state` only.
afterEach(() => {
  stopNewsTab();
  vi.restoreAllMocks();
});

async function openFollowing(news?: unknown) {
  const h = await mountNewsTab(news ? { news } : {});
  await screen.findAllByTestId('news-cluster');
  await fireEvent.click(screen.getByRole('tab', { name: 'Following' }));
  await screen.findByTestId('news-following');
  return h;
}
const group = (name: string) => screen.getByRole('group', { name });

describe('Following', () => {
  it('lists followed topics (pressed), the other topics, every source and the privacy box', async () => {
    await openFollowing(newsState({ followed: ['tech'] }));
    expect(within(group('Topics you follow')).getByRole('button', { name: 'Tech' }).getAttribute('aria-pressed')).toBe('true');
    expect(within(group('More topics')).getAllByRole('button').map((button) => button.textContent?.trim())).toEqual(['Science', 'Space', 'World', 'Business', 'Climate', 'Health', 'Sports']);
    expect(screen.getAllByTestId('news-source-row')).toHaveLength(5);
    expect(screen.getByText(/For you learns from what you open and read on this PC/)).toBeTruthy();
  });

  it('lists the keyboard shortcuts as a plain list', async () => {
    await openFollowing();
    expect(screen.getByRole('heading', { name: 'Keyboard' })).toBeTruthy();
    const items = within(screen.getByRole('list', { name: 'Keyboard shortcuts' })).getAllByRole('listitem');
    expect(items.map((item) => item.querySelector('kbd')?.textContent)).toEqual(['j / k', 'm', 'r', '[ / ]', 'Esc']);
  });

  it('following a topic moves it up, toasts, and saves; clicking it again unfollows', async () => {
    const h = await openFollowing();
    expect(screen.getByText('None yet. Followed topics get a boost in For you.')).toBeTruthy();
    await fireEvent.click(within(group('More topics')).getByRole('button', { name: 'Space' }));
    await waitFor(() => expect(within(group('Topics you follow')).getByRole('button', { name: 'Space' }).getAttribute('aria-pressed')).toBe('true'));
    expect(screen.getByTestId('news-toast').textContent).toContain('Following Space');
    await h.flush();
    expect(h.stored().followed).toEqual(['space']);
    await fireEvent.click(within(group('Topics you follow')).getByRole('button', { name: 'Space' }));
    await waitFor(() => expect(screen.getByTestId('news-toast').textContent).toContain('Unfollowed Space'));
    await h.flush();
    expect(h.stored().followed).toEqual([]);
  });

  it('a topic past the suggestion threshold shows under "Suggested from your reading" as a dashed chip', async () => {
    await openFollowing(newsState({ topics: { science: { w: 0.6, at: Date.now() - 1000 } } }));
    const suggested = within(group('Suggested from your reading')).getByRole('button', { name: 'Science' });
    expect(suggested.className).toContain('is-suggest');
  });

  it('Hide and Show a source', async () => {
    const h = await openFollowing();
    await fireEvent.click(screen.getByRole('button', { name: 'Hide stories from Harbor Post' }));
    await screen.findByRole('button', { name: 'Show stories from Harbor Post' });
    expect(screen.getByTestId('news-toast').textContent).toContain('Hidden: Harbor Post');
    await h.flush();
    expect(h.stored().hiddenOutlets).toEqual(['harbor']);
    await fireEvent.click(screen.getByRole('button', { name: 'Show stories from Harbor Post' }));
    await screen.findByRole('button', { name: 'Hide stories from Harbor Post' });
    await h.flush();
    expect(h.stored().hiddenOutlets).toEqual([]);
  });

  it('marks an outlet read often (outlet weight at least 0.2)', async () => {
    await openFollowing(newsState({ outlets: { orbit: { w: 0.5, at: Date.now() - 1000 } } }));
    const row = screen.getAllByTestId('news-source-row').find((element) => element.textContent?.includes('Orbit Weekly'))!;
    expect(row.textContent).toContain('you read this often');
  });

  it('Pause learning is a toggle (aria-pressed) persisted as learning: false', async () => {
    const h = await openFollowing();
    const pause = screen.getByRole('button', { name: 'Pause learning' });
    expect(pause.getAttribute('aria-pressed')).toBe('false');
    await fireEvent.click(pause);
    await waitFor(() => expect(screen.getByRole('button', { name: 'Pause learning' }).getAttribute('aria-pressed')).toBe('true'));
    await h.flush();
    expect(h.stored().learning).toBe(false);
  });

  it('Forget my reading clears weights and read marks, keeps follows, and Undo restores everything', async () => {
    const initial = newsState({ followed: ['tech'], topics: { world: { w: 0.4, at: Date.now() - 1000 } }, read: [{ id: '0000000000000001', at: Date.now() - 1000 }] });
    const h = await openFollowing(initial);
    await fireEvent.click(screen.getByRole('button', { name: 'Forget my reading' }));
    const toast = await screen.findByTestId('news-toast');
    expect(toast.textContent).toContain('Reading history forgotten');
    await h.flush();
    expect(h.stored().topics).toEqual({});
    expect(h.stored().read).toEqual([]);
    expect(h.stored().followed).toEqual(['tech']);
    await fireEvent.click(within(toast).getByRole('button', { name: 'Undo' }));
    await h.flush();
    expect(h.stored()).toEqual(initial);
  });
});
