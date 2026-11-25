// Tier 3 item 6 behaviour tests: focus-loss dismissal vs the launcher click on the top bar.
// Rust dismisses a panel at the request (`on_dismissed` sends `<panel>:closed` to the top bar at once, only the native hide
// waits for the exit motion), so the top bar sees exactly the order it saw before closing motion existed. These tests pin
// that order for every anchored panel: a launcher press that blurs an open panel must neither double toggle nor reopen
// by itself, a click inside the 150-250 ms window behaves like a click at any other time, and a late `closed` event can
// never flip a panel that the user just reopened or closed.
import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import TopBar from '../../src/components/TopBar.svelte';
import { createShellFeed } from '../support/settingsFeed';
import type { FakeStateFeed } from '../support/mockStateFeed';
import { tauriMocks } from './setup';

vi.mock('@tauri-apps/api/window', async () => {
  const { tauriMocks } = await import('./setup');
  return { getCurrentWindow: () => ({ label: 'top-bar', listen: tauriMocks().listen, onDragDropEvent: vi.fn().mockResolvedValue(vi.fn()) }) };
});
vi.mock('@tauri-apps/api/webviewWindow', async () => {
  const { tauriMocks } = await import('./setup');
  return { getCurrentWebviewWindow: () => ({ label: 'top-bar', listen: (name: string, callback: unknown) => tauriMocks().listen(name, callback, {}) }) };
});

type Handler = (event: { payload: unknown }) => void;
let handlers: Map<string, Handler>;
let feed: FakeStateFeed;

const PANELS: Array<{ name: string; launcher: string | RegExp; show: string; hide: string; closed: string }> = [
  { name: 'audio', launcher: 'Open sound controls', show: 'show_audio_panel', hide: 'hide_audio_panel', closed: 'audio-panel:closed' },
  { name: 'tray', launcher: 'Open notification area icons', show: 'show_tray_panel', hide: 'hide_tray_panel', closed: 'tray-panel:closed' },
  { name: 'calendar', launcher: /^Open calendar/, show: 'show_calendar_panel', hide: 'hide_calendar_panel', closed: 'calendar-panel:closed' },
  { name: 'command', launcher: 'Open quick commands', show: 'show_command_panel', hide: 'hide_command_panel', closed: 'command-panel:closed' }
];

beforeEach(() => {
  handlers = new Map();
  const tauri = tauriMocks();
  tauri.listen.mockImplementation(async (name: string, handler: Handler) => { handlers.set(name, handler); return vi.fn(); });
  // Rust owns settings (and the other shared state the bar follows): the bar starts from its state feed.
  feed = createShellFeed({ settings: { ui: { searchMode: 'centeredHotkey', lockTopBarHeight: true }, search: {}, quickCommands: { entries: [], history: [] } } });
  tauri.invoke.mockImplementation(feed.wrap(() => Promise.resolve([]), 'top-bar'));
});

async function mount() {
  render(TopBar);
  await screen.findByRole('button', { name: 'Open search' });
  // Loaded once every topic the bar subscribed to delivered (and was acknowledged) its first frame.
  await waitFor(() => expect(feed.ackCalls.some((ack) => ack.topic === 'settings')).toBe(true));
  await waitFor(() => expect(feed.subscribeCalls.every((call) => feed.ackCalls.some((ack) => ack.topic === call.topic))).toBe(true));
}
const commands = () => tauriMocks().invoke.mock.calls.map(([name]) => name as string);
const count = (command: string) => commands().filter((name) => name === command).length;
const pause = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));
const sendClosed = async (event: string) => {
  await waitFor(() => expect(handlers.has(event)).toBe(true));
  handlers.get(event)!({ payload: null });
};

describe.each(PANELS)('$name panel: focus-loss dismissal against its launcher', ({ launcher, show, hide, closed }) => {
  async function openIt() {
    await mount();
    const button = screen.getByRole('button', { name: launcher });
    await fireEvent.click(button);
    await waitFor(() => expect(commands()).toContain(show));
    await waitFor(() => expect(button.getAttribute('aria-expanded')).toBe('true'));
    tauriMocks().invoke.mockClear();
    return button;
  }

  it('the blur-time closed event collapses the control and sends no hide of its own', async () => {
    const button = await openIt();
    await sendClosed(closed);
    await waitFor(() => expect(button.getAttribute('aria-expanded')).toBe('false'));
    expect(count(hide)).toBe(0);
    expect(count(show)).toBe(0);
  });

  it.each([0, 150, 250])('a launcher click %i ms after the blur reopens exactly once and never hides', async (delay) => {
    const button = await openIt();
    await sendClosed(closed);
    await waitFor(() => expect(button.getAttribute('aria-expanded')).toBe('false'));
    await pause(delay);
    await fireEvent.click(button);
    await waitFor(() => expect(count(show)).toBe(1));
    await waitFor(() => expect(button.getAttribute('aria-expanded')).toBe('true'));
    expect(count(hide)).toBe(0);
    await pause(60);
    expect(count(show)).toBe(1);
  });

  it('a click that beats the closed event closes once, and the late closed event does not flip it back', async () => {
    const button = await openIt();
    await fireEvent.click(button);
    await waitFor(() => expect(count(hide)).toBe(1));
    expect(button.getAttribute('aria-expanded')).toBe('false');
    await sendClosed(closed);
    await pause(30);
    expect(button.getAttribute('aria-expanded')).toBe('false');
    expect(count(hide)).toBe(1);
    expect(count(show)).toBe(0);
  });

  it('a late closed event of the earlier session after a reopen does not leave a phantom state (single toggle each way)', async () => {
    const button = await openIt();
    await fireEvent.click(button);
    await waitFor(() => expect(count(hide)).toBe(1));
    await fireEvent.click(button);
    await waitFor(() => expect(count(show)).toBe(1));
    await waitFor(() => expect(button.getAttribute('aria-expanded')).toBe('true'));
    // Rust's `closed` of the first dismissal is already in flight. It carries no session, so the control follows it.
    await sendClosed(closed);
    await waitFor(() => expect(button.getAttribute('aria-expanded')).toBe('false'));
    expect(count(hide)).toBe(1);
    expect(count(show)).toBe(1);
  });

  it('a double toggle on an open panel is close then open, never close then close', async () => {
    const button = await openIt();
    await fireEvent.click(button);
    await fireEvent.click(button);
    await waitFor(() => expect(count(show)).toBe(1));
    expect(count(hide)).toBe(1);
    const order = commands().filter((name) => name === show || name === hide);
    expect(order).toEqual([hide, show]);
  });
});
