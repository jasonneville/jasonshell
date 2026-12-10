import { fireEvent, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { mountNewsTab, stopNewsTab } from '../support/newsTabHarness';
import { hex, newsState } from '../support/newsFixtures';

// NewsStoryMenu and NewsToast (plan 3.7, 3.10): ⋮ opens a role=menu with roving focus (Up/Down wrap, Home/End), Tab and
// Escape close it back to ⋮; More / Fewer / Hide show one toast with Undo, which restores the exact previous `news` state with
// a revision-checked save; Copy link goes to Rust (`news_copy_link`); the acted row keeps its place in For you.
afterEach(() => {
  stopNewsTab();
  vi.restoreAllMocks();
});

const ready = () => screen.findAllByTestId('news-cluster');
const dotsFor = (title: string) => screen.getByRole('button', { name: `More options for: ${title}` });
const items = () => within(screen.getByRole('menu')).getAllByRole('menuitem');
const live = () => screen.getByTestId('news-live').textContent;
const TUNNEL = 'Harbour tunnel plan approved after a long council debate';

async function openMenu(title = TUNNEL) {
  const dots = dotsFor(title);
  dots.focus();
  await fireEvent.click(dots);
  await screen.findByRole('menu');
  return dots;
}

describe('story menu', () => {
  it('⋮ opens the menu (aria-expanded) and focuses its first item; the items are the four actions', async () => {
    await mountNewsTab();
    await ready();
    const dots = await openMenu();
    expect(dots.getAttribute('aria-expanded')).toBe('true');
    expect(items().map((item) => item.textContent?.trim())).toEqual(['More stories like this', 'Fewer stories like this', 'Hide stories from Northwind Daily', 'Copy link']);
    expect(document.activeElement).toBe(items()[0]);
    expect(screen.getByRole('menu').textContent).toContain('Tunes For you on this PC only');
  });

  it('Down / Up wrap, Home / End jump', async () => {
    await mountNewsTab();
    await ready();
    await openMenu();
    const menu = screen.getByRole('menu');
    fireEvent.keyDown(menu, { key: 'ArrowUp' });
    expect(document.activeElement).toBe(items()[3]);
    fireEvent.keyDown(menu, { key: 'ArrowDown' });
    expect(document.activeElement).toBe(items()[0]);
    fireEvent.keyDown(menu, { key: 'ArrowDown' });
    expect(document.activeElement).toBe(items()[1]);
    fireEvent.keyDown(menu, { key: 'End' });
    expect(document.activeElement).toBe(items()[3]);
    fireEvent.keyDown(menu, { key: 'Home' });
    expect(document.activeElement).toBe(items()[0]);
  });

  it('Tab closes it and returns focus to ⋮', async () => {
    await mountNewsTab();
    await ready();
    const dots = await openMenu();
    const event = new KeyboardEvent('keydown', { key: 'Tab', bubbles: true, cancelable: true });
    items()[1].dispatchEvent(event);
    expect(event.defaultPrevented).toBe(true);
    await waitFor(() => expect(screen.queryByRole('menu')).toBeNull());
    expect(document.activeElement).toBe(dots);
    expect(dots.getAttribute('aria-expanded')).toBe('false');
  });

  it('Escape closes it first (preventDefault) and returns focus to ⋮', async () => {
    await mountNewsTab();
    await ready();
    const dots = await openMenu();
    const event = new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true });
    items()[0].dispatchEvent(event);
    expect(event.defaultPrevented).toBe(true);
    await waitFor(() => expect(screen.queryByRole('menu')).toBeNull());
    expect(document.activeElement).toBe(dots);
  });

  it('ArrowDown on ⋮ opens the menu too', async () => {
    await mountNewsTab();
    await ready();
    const dots = dotsFor(TUNNEL);
    dots.focus();
    fireEvent.keyDown(dots, { key: 'ArrowDown' });
    await screen.findByRole('menu');
    expect(document.activeElement).toBe(items()[0]);
  });

  it('a press outside closes it without moving focus back', async () => {
    await mountNewsTab();
    await ready();
    await openMenu();
    fireEvent.pointerDown(screen.getByTestId('news-header'));
    await waitFor(() => expect(screen.queryByRole('menu')).toBeNull());
  });
});

describe('menu actions, toast and Undo', () => {
  it('Fewer stories like this: toast with Undo, "Undo available" announced, one save; Undo restores the exact state', async () => {
    const initial = newsState({ followed: ['space'], topics: { world: { w: 0.2, at: Date.now() - 1000 } } });
    const h = await mountNewsTab({ news: initial });
    await ready();
    const dots = await openMenu();
    await fireEvent.click(items()[1]);
    const toast = await screen.findByTestId('news-toast');
    expect(toast.textContent).toContain('Fewer stories about World');
    expect(live()).toBe('Fewer stories about World. Undo available');
    await waitFor(() => expect(document.activeElement).toBe(dots));
    await h.flush();
    expect(h.stored().topics.world.w).toBeLessThan(0);
    expect(h.calls('save_news_state')).toHaveLength(1);
    expect(typeof h.calls('save_news_state')[0].expectedRevision).toBe('number');
    await fireEvent.click(within(toast).getByRole('button', { name: 'Undo' }));
    await waitFor(() => expect(screen.queryByTestId('news-toast')).toBeNull());
    await h.flush();
    expect(h.stored()).toEqual(initial);
    expect(h.calls('save_ui_state')).toHaveLength(0);
  });

  it('More stories like this raises the topic and says so', async () => {
    const h = await mountNewsTab();
    await ready();
    await openMenu();
    await fireEvent.click(items()[0]);
    expect((await screen.findByTestId('news-toast')).textContent).toContain('More stories about World');
    await h.flush();
    expect(h.stored().topics.world.w).toBeCloseTo(0.3, 5);
  });

  it('Hide stories from {Outlet} removes its rows at once, focuses Undo, and Undo brings them back', async () => {
    const h = await mountNewsTab();
    await ready();
    await openMenu();
    await fireEvent.click(items()[2]);
    const toast = await screen.findByTestId('news-toast');
    expect(toast.textContent).toContain('Hidden: Northwind Daily');
    expect(document.querySelector(`[data-hit-id="${hex(1)}"]`)).toBeNull();
    await waitFor(() => expect(document.activeElement).toBe(within(toast).getByRole('button', { name: 'Undo' })));
    await h.flush();
    expect(h.stored().hiddenOutlets).toEqual(['northwind']);
    await fireEvent.click(within(toast).getByRole('button', { name: 'Undo' }));
    await waitFor(() => expect(document.querySelector(`[data-hit-id="${hex(1)}"]`)).not.toBeNull());
    await h.flush();
    expect(h.stored().hiddenOutlets).toEqual([]);
  });

  it('Copy link asks Rust with the story id only and toasts "Link copied" (no Undo)', async () => {
    const h = await mountNewsTab();
    await ready();
    await openMenu();
    await fireEvent.click(items()[3]);
    await waitFor(() => expect(h.calls('news_copy_link')).toEqual([{ storyId: hex(1) }]));
    const toast = await screen.findByTestId('news-toast');
    expect(toast.textContent).toContain('Link copied');
    expect(within(toast).queryByRole('button', { name: 'Undo' })).toBeNull();
  });

  it('a new toast replaces the old one (one at a time)', async () => {
    await mountNewsTab();
    await ready();
    await openMenu();
    await fireEvent.click(items()[0]);
    await screen.findByTestId('news-toast');
    await openMenu();
    await fireEvent.click(items()[3]);
    await waitFor(() => expect(screen.getByTestId('news-toast').textContent).toContain('Link copied'));
    expect(screen.getAllByTestId('news-toast')).toHaveLength(1);
  });

  it('in For you, Fewer on a row keeps that row where it was (only rows below re-rank)', async () => {
    await mountNewsTab();
    await ready();
    await fireEvent.click(screen.getByRole('tab', { name: 'For you' }));
    await waitFor(() => expect(screen.getByRole('tab', { name: 'For you' }).getAttribute('aria-selected')).toBe('true'));
    const order = () => [...screen.getByTestId('news-feed').querySelectorAll('[data-hit-id]')].map((element) => element.getAttribute('data-hit-id'));
    const before = order();
    const actedId = before[1]!;
    const title = screen.getByTestId('news-feed').querySelector(`[data-story-id="${actedId}"] h4`)!.textContent!;
    await openMenu(title);
    await fireEvent.click(items()[1]);
    await screen.findByTestId('news-toast');
    const after = order();
    expect(after.slice(0, 2)).toEqual(before.slice(0, 2));
  });
});
