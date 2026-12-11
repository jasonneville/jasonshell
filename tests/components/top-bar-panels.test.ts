import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import TopBar from '../../src/components/TopBar.svelte';
import { createShellFeed } from '../support/settingsFeed';
import type { FakeStateFeed } from '../support/mockStateFeed';
import { tauriMocks } from './setup';

// Characterization of TopBar behaviour that must survive the runes migration / decomposition: which IPC each
// control issues, that opening one panel closes the others (mutual exclusion) and that Search is blanked first.
// Role/label queries and IPC ledger only: no classes, DOM shape or private names.
vi.mock('@tauri-apps/api/window', async () => {
  const { tauriMocks } = await import('./setup');
  return { getCurrentWindow: () => ({ label: 'top-bar', listen: tauriMocks().listen, onDragDropEvent: vi.fn().mockResolvedValue(vi.fn()) }) };
});
vi.mock('@tauri-apps/api/webviewWindow', async () => {
  const { tauriMocks } = await import('./setup');
  return { getCurrentWebviewWindow: () => ({ label: 'top-bar', listen: (name: string, callback: unknown) => tauriMocks().listen(name, callback, {}) }) };
});

const ALL_PANEL_HIDES = ['hide_audio_panel', 'hide_tray_panel', 'hide_command_panel', 'hide_terminal_panel', 'hide_calendar_panel'];

let feed: FakeStateFeed;

beforeEach(() => {
  const tauri = tauriMocks();
  tauri.listen.mockResolvedValue(vi.fn());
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
  tauriMocks().invoke.mockClear();
}
const commands = () => tauriMocks().invoke.mock.calls.map(([name]) => name as string);
const argsOf = (command: string) => tauriMocks().invoke.mock.calls.filter(([name]) => name === command).map(([, args]) => args);

describe('TopBar panel toggles', () => {
  const panels: Array<[string | RegExp, string, string]> = [
    ['Open persistent terminal', 'show_terminal_panel', 'hide_terminal_panel'],
    ['Open quick commands', 'show_command_panel', 'hide_command_panel'],
    ['Open notification area icons', 'show_tray_panel', 'hide_tray_panel'],
    ['Open sound controls', 'show_audio_panel', 'hide_audio_panel'],
    [/^Open calendar/, 'show_calendar_panel', 'hide_calendar_panel'],
  ];

  for (const [name, show, ownHide] of panels) {
    it(`${String(name)} shows its panel anchored to the button, expands the control and hides nothing that is closed`, async () => {
      await mount();
      const button = screen.getByRole('button', { name });
      await fireEvent.click(button);
      await waitFor(() => expect(commands()).toContain(show));
      const request = (argsOf(show)[0] as { request: { anchorLeft: number; anchorWidth: number } }).request;
      expect(typeof request.anchorLeft).toBe('number');
      expect(typeof request.anchorWidth).toBe('number');
      expect(button.getAttribute('aria-expanded')).toBe('true');
      // Siblings that are not open are not asked to hide (no needless native round trips).
      // (Quick Commands keeps its unconditional sibling hides: its open path is serialised and out of this change.)
      if (name !== 'Open quick commands') for (const hide of ALL_PANEL_HIDES) expect(commands(), `${hide} on ${String(name)}`).not.toContain(hide);
      expect(commands()).not.toContain(ownHide);
    });
  }

  // Mutual exclusion where the sibling IS open: [opened first, opened second, hide the second must issue].
  const exclusions: Array<[string | RegExp, string | RegExp, string]> = [
    ['Open notification area icons', 'Open persistent terminal', 'hide_tray_panel'],
    [/^Open calendar/, 'Open notification area icons', 'hide_calendar_panel'],
    ['Open notification area icons', /^Open calendar/, 'hide_tray_panel'],
    ['Open sound controls', 'Open quick commands', 'hide_audio_panel'],
    ['Open notification area icons', 'Open sound controls', 'hide_tray_panel'],
    ['Open persistent terminal', 'Open notification area icons', 'hide_terminal_panel'],
  ];
  for (const [first, second, hide] of exclusions) {
    it(`opening ${String(second)} while ${String(first)} is open hides only the open one`, async () => {
      await mount();
      await fireEvent.click(screen.getByRole('button', { name: first }));
      await waitFor(() => expect(screen.getByRole('button', { name: first }).getAttribute('aria-expanded')).toBe('true'));
      tauriMocks().invoke.mockClear();
      await fireEvent.click(screen.getByRole('button', { name: second }));
      await waitFor(() => expect(screen.getByRole('button', { name: second }).getAttribute('aria-expanded')).toBe('true'));
      const hidden = commands().filter((name) => name.startsWith('hide_') && name !== 'hide_search_panel');
      if (second === 'Open quick commands') expect(hidden).toContain(hide);
      else expect(hidden).toEqual([hide]);
      expect(screen.getByRole('button', { name: first }).getAttribute('aria-expanded')).toBe('false');
    });
  }

  it('opening a panel while Search is open blanks Search results before hiding it', async () => {
    await mount();
    const search = screen.getByRole('button', { name: 'Open search' });
    await fireEvent.click(search);
    await waitFor(() => expect(search.getAttribute('aria-expanded')).toBe('true'));
    tauriMocks().invoke.mockClear();
    await fireEvent.click(screen.getByRole('button', { name: /^Open calendar/ }));
    await waitFor(() => expect(commands()).toContain('show_calendar_panel'));
    const list = commands();
    expect(list.indexOf('publish_search_panel')).toBeGreaterThanOrEqual(0);
    expect(list.indexOf('publish_search_panel')).toBeLessThan(list.indexOf('hide_search_panel'));
    expect((argsOf('publish_search_panel')[0] as { payload: { query: string; results: unknown[] } }).payload).toMatchObject({ query: '', results: [] });
  });
});

describe('TopBar other controls', () => {
  it('Stack Browser button toggles the popup and closes every anchored panel and Search', async () => {
    await mount();
    await fireEvent.click(screen.getByRole('button', { name: 'Toggle Stack Browser' }));
    await waitFor(() => expect(commands()).toContain('toggle_stack_popup'));
    for (const hide of [...ALL_PANEL_HIDES, 'hide_search_panel']) await waitFor(() => expect(commands()).toContain(hide));
  });

  it('settings button asks the shell to show Settings and closes Search first', async () => {
    await mount();
    await fireEvent.click(screen.getByRole('button', { name: 'Open JasonShell settings' }));
    await waitFor(() => expect(commands()).toContain('show_settings_panel'));
    expect(commands()).toContain('hide_search_panel');
  });

  it('snip button starts a screen snip and touches no panel', async () => {
    await mount();
    await fireEvent.click(screen.getByRole('button', { name: 'Capture screen region' }));
    await waitFor(() => expect(commands()).toContain('start_snip'));
    expect(commands().filter((name) => name.startsWith('show_'))).toEqual([]);
  });

  it('opening Search expands the control and a second click collapses it again', async () => {
    await mount();
    const search = screen.getByRole('button', { name: 'Open search' });
    await fireEvent.click(search);
    await waitFor(() => expect(search.getAttribute('aria-expanded')).toBe('true'));
    await fireEvent.click(search);
    await waitFor(() => expect(search.getAttribute('aria-expanded')).toBe('false'));
  });

  it('exposes the mic control with its idle label', async () => {
    await mount();
    expect(screen.getByRole('button', { name: 'Start recording and transcribe' })).toBeTruthy();
  });
});

describe('TopBar tray hover preview', () => {
  const trayButton = () => screen.getByRole('button', { name: 'Open notification area icons' });
  const hover = (type: 'pointerenter' | 'pointerleave') => (trayButton().closest('.tray-control') as HTMLElement).dispatchEvent(new MouseEvent(type));
  const wait = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));

  it('hovering the tray control shows the tray panel non-activating; leaving hides it', async () => {
    await mount();
    hover('pointerenter');
    await waitFor(() => expect(commands()).toContain('show_tray_panel'), { timeout: 1000 });
    expect((argsOf('show_tray_panel')[0] as { request: { activate?: boolean } }).request.activate).toBe(false);
    expect(commands()).not.toContain('hide_calendar_panel');
    hover('pointerleave');
    await waitFor(() => expect(commands()).toContain('hide_tray_panel'), { timeout: 1000 });
  });

  it('clicking during the hover keeps the panel: activating show, no hide after leaving', async () => {
    await mount();
    hover('pointerenter');
    await waitFor(() => expect(commands()).toContain('show_tray_panel'), { timeout: 1000 });
    await fireEvent.click(trayButton());
    await waitFor(() => expect(argsOf('show_tray_panel')).toHaveLength(2));
    expect((argsOf('show_tray_panel')[1] as { request: { activate?: boolean } }).request.activate).not.toBe(false);
    hover('pointerleave');
    await wait(400);
    expect(commands()).not.toContain('hide_tray_panel');
    expect(trayButton().getAttribute('aria-expanded')).toBe('true');
  });
});
