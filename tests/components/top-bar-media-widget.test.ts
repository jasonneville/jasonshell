import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import TopBar from '../../src/components/TopBar.svelte';
import { installTopBarEnv, type TopBarEnv } from '../support/topBarHarness';

// PRD-33: now-playing widget in the top bar. Rust owns the `media` feed topic (top-bar window only) and the
// `media_control` command. The renderer shows a fixed role=group "Now playing" (truncated "Title - Artist" text whose
// `title` attribute carries the full label, plus Previous / Play-or-Pause / Next buttons) immediately BEFORE the
// "System status" group (before the clock when that group is absent). It is hidden when the session is null or the
// `mediaWidget` preference is off, and the bar subscribes to `media` only while the preference is on.
vi.mock('@tauri-apps/api/event', async () => (await import('../support/topBarHarness')).eventMockFactory());
vi.mock('@tauri-apps/api/window', async () => (await import('../support/topBarHarness')).windowMockFactory());
vi.mock('@tauri-apps/api/webviewWindow', async () => (await import('../support/topBarHarness')).webviewMockFactory());

const session = (over: Record<string, unknown> = {}) => ({
  appName: 'Spotify', title: 'Song', artist: 'Artist', album: 'Album', status: 'playing',
  canPlayPause: true, canNext: true, canPrevious: true, ...over
});
const snapshot = (over: Record<string, unknown> | null = {}) => ({ session: over === null ? null : session(over) });
const LABEL = 'Song — Artist';

let env: TopBarEnv;
beforeEach(() => { env = installTopBarEnv(); });
afterEach(() => { vi.restoreAllMocks(); });

const NO_FRAME = Symbol('no frame');
async function mount(payload: unknown = snapshot(), preference: boolean | undefined = undefined) {
  if (preference !== undefined) env.uiState.seed('preferences', { mediaWidget: preference });
  if (payload !== NO_FRAME) env.feed.publish('media', payload);
  render(TopBar);
  await waitFor(() => expect(env.feed.subscribers('stack-pins').map((sub) => sub.label)).toEqual(['top-bar']));
  await waitFor(() => expect(env.feed.ackCalls.some((ack) => ack.topic === 'settings')).toBe(true));
  await new Promise((resolve) => setTimeout(resolve, 40));
}
const group = () => screen.queryByRole('group', { name: 'Now playing' });
const button = (name: string) => within(group()!).getByRole('button', { name });
const subscribed = () => env.feed.subscribers('media').map((sub) => sub.label);
const mediaCalls = () => env.ipc.argsOf('media_control' as never);

describe('PRD-33 now-playing widget', () => {
  it('renders the track, the full label as a tooltip and the three transport buttons by default', async () => {
    await mount();
    await waitFor(() => expect(group()).toBeTruthy());
    expect(group()!.textContent).toContain(LABEL);
    expect(group()!.querySelector(`[title="${LABEL}"]`)).toBeTruthy();
    expect(button('Previous track')).toBeTruthy();
    expect(button('Pause')).toBeTruthy();
    expect(button('Next track')).toBeTruthy();
    expect(within(group()!).getAllByRole('button')).toHaveLength(3);
    expect(subscribed()).toEqual(['top-bar']);
  });

  it('is never a reorderable control and sits after the controls, before the clock', async () => {
    await mount();
    const widget = await screen.findByRole('group', { name: 'Now playing' });
    expect(widget.querySelector('[data-top-bar-control]')).toBeNull();
    const controls = Array.from(document.querySelectorAll('[data-top-bar-control]'));
    expect(controls.length).toBeGreaterThanOrEqual(6);
    for (const control of controls) {
      expect(control.compareDocumentPosition(widget) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    }
    const clock = screen.getByRole('button', { name: /^Open calendar/ });
    expect(widget.compareDocumentPosition(clock) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });

  it('sits immediately before the System status group when both are shown', async () => {
    env.feed.publish('system-status', {
      battery: null, network: { state: 'connected', kind: 'wifi' }, cpuPercent: 12, memoryPercent: 63, disk: null
    });
    await mount();
    const media = await screen.findByRole('group', { name: 'Now playing' });
    const systemStatus = await screen.findByRole('group', { name: 'System status' });
    expect(media.compareDocumentPosition(systemStatus) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(media.nextElementSibling === systemStatus || media.parentElement?.nextElementSibling === systemStatus || media.parentElement === systemStatus.parentElement).toBe(true);
    const between = Array.from(document.querySelectorAll('[role="group"], button, [data-top-bar-control]')).filter((node) => (
      media.compareDocumentPosition(node) & Node.DOCUMENT_POSITION_FOLLOWING
      && node.compareDocumentPosition(systemStatus) & Node.DOCUMENT_POSITION_FOLLOWING
      && !media.contains(node) && !systemStatus.contains(node)
    ));
    expect(between).toEqual([]);
  });

  it('shows the Play label and play-pause state for a paused session', async () => {
    await mount(snapshot({ status: 'paused' }));
    await waitFor(() => expect(group()).toBeTruthy());
    expect(button('Play')).toBeTruthy();
    expect(within(group()!).queryByRole('button', { name: 'Pause' })).toBeNull();
  });

  it('falls back to the title, then the app name, when the artist or title is blank', async () => {
    await mount(snapshot({ artist: '' }));
    await waitFor(() => expect(group()!.textContent).toContain('Song'));
    expect(group()!.textContent).not.toContain('—');
    env.feed.publish('media', snapshot({ title: '', artist: '' }));
    await waitFor(() => expect(group()!.textContent).toContain('Spotify'));
  });

  it('follows new frames in place: text, toggle label and enabled state', async () => {
    await mount();
    await waitFor(() => expect(group()).toBeTruthy());
    env.feed.publish('media', snapshot({ title: 'Other', artist: 'Band', status: 'paused', canNext: false, canPrevious: false }));
    await waitFor(() => expect(group()!.textContent).toContain('Other — Band'));
    expect(button('Play')).toBeTruthy();
    expect((button('Next track') as HTMLButtonElement).disabled).toBe(true);
    expect((button('Previous track') as HTMLButtonElement).disabled).toBe(true);
    expect((button('Play') as HTMLButtonElement).disabled).toBe(false);
    env.feed.publish('media', snapshot({ status: 'playing' }));
    await waitFor(() => expect(within(group()!).queryByRole('button', { name: 'Pause' })).toBeTruthy());
    expect((button('Next track') as HTMLButtonElement).disabled).toBe(false);
  });

  it.each([
    ['Previous track', { canPrevious: false }],
    ['Pause', { canPlayPause: false }],
    ['Next track', { canNext: false }]
  ])('%s is disabled only when its capability is false and does not call media_control', async (name, over) => {
    await mount(snapshot(over));
    await waitFor(() => expect(group()).toBeTruthy());
    const target = button(name) as HTMLButtonElement;
    expect(target.disabled).toBe(true);
    for (const other of within(group()!).getAllByRole('button')) {
      if (other !== target) expect((other as HTMLButtonElement).disabled).toBe(false);
    }
    env.ipc.reset();
    await fireEvent.click(target);
    await new Promise((resolve) => setTimeout(resolve, 30));
    expect(mediaCalls()).toEqual([]);
  });

  it.each([
    ['Previous track', 'previous'],
    ['Pause', 'playPause'],
    ['Next track', 'next']
  ])('clicking %s sends media_control { action: %s } exactly once', async (name, action) => {
    await mount();
    await waitFor(() => expect(group()).toBeTruthy());
    env.ipc.reset();
    await fireEvent.click(button(name));
    await waitFor(() => expect(mediaCalls()).toHaveLength(1));
    expect(mediaCalls()[0]).toEqual({ action });
  });

  it('a paused session still sends playPause from the Play button', async () => {
    await mount(snapshot({ status: 'paused' }));
    await waitFor(() => expect(group()).toBeTruthy());
    env.ipc.reset();
    await fireEvent.click(button('Play'));
    await waitFor(() => expect(mediaCalls()).toEqual([{ action: 'playPause' }]));
  });

  it('keyboard activation of a transport button sends the command', async () => {
    await mount();
    await waitFor(() => expect(group()).toBeTruthy());
    env.ipc.reset();
    const next = button('Next track');
    next.focus();
    expect(document.activeElement).toBe(next);
    await fireEvent.click(next, { detail: 0 });
    await waitFor(() => expect(mediaCalls()).toEqual([{ action: 'next' }]));
  });

  it('a failing media_control is caught and logged; the widget keeps working', async () => {
    const error = vi.spyOn(console, 'error').mockImplementation(() => {});
    await mount();
    await waitFor(() => expect(group()).toBeTruthy());
    env.ipc.on('media_control' as never, (() => Promise.reject({ code: 'unavailable', message: 'no session' })) as never);
    await fireEvent.click(button('Next track'));
    await waitFor(() => expect(error).toHaveBeenCalled());
    expect(group()).toBeTruthy();
    expect((button('Next track') as HTMLButtonElement).disabled).toBe(false);
  });

  it('a null session hides the group and a later session brings it back without a remount', async () => {
    await mount();
    await waitFor(() => expect(group()).toBeTruthy());
    env.feed.publish('media', snapshot(null));
    await waitFor(() => expect(group()).toBeNull());
    expect(subscribed()).toEqual(['top-bar']);
    env.feed.publish('media', snapshot({ title: 'Back' }));
    await waitFor(() => expect(group()!.textContent).toContain('Back'));
  });

  it('no frame yet shows nothing', async () => {
    await mount(NO_FRAME);
    await new Promise((resolve) => setTimeout(resolve, 60));
    expect(group()).toBeNull();
  });

  it('malformed payloads and feed errors hide the widget and never throw or render NaN/undefined', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    await mount();
    await waitFor(() => expect(group()).toBeTruthy());
    env.feed.publish('media', { session: { title: 5, status: 'buffering' } });
    await waitFor(() => expect(group()).toBeNull());
    expect(screen.queryByText(/NaN|undefined/)).toBeNull();
    env.feed.publish('media', snapshot());
    await waitFor(() => expect(group()).toBeTruthy());
    env.feed.fail('media', 'failed');
    await waitFor(() => expect(group()).toBeNull());
    expect(screen.getByRole('button', { name: /^Open calendar/ })).toBeTruthy();
  });

  it('long titles are text only: the label is rendered as text, never as markup', async () => {
    const hostile = '<img src=x onerror=alert(1)>' + 'x'.repeat(400);
    await mount(snapshot({ title: hostile, artist: '' }));
    await waitFor(() => expect(group()).toBeTruthy());
    expect(group()!.querySelector('img')).toBeNull();
    expect(group()!.textContent).toContain('<img');
  });
});

describe('PRD-33 mediaWidget preference', () => {
  it('preference off: no group and no media subscription at all', async () => {
    await mount(snapshot(), false);
    await new Promise((resolve) => setTimeout(resolve, 80));
    expect(group()).toBeNull();
    expect(subscribed()).toEqual([]);
    expect(env.feed.subscribeCalls.filter((call) => call.topic === 'media')).toEqual([]);
  });

  it('toggling the preference live subscribes, shows, then releases the subscription and hides', async () => {
    await mount(snapshot(), false);
    expect(subscribed()).toEqual([]);
    env.uiState.seed('preferences', { mediaWidget: true });
    await waitFor(() => expect(subscribed()).toEqual(['top-bar']));
    await waitFor(() => expect(group()).toBeTruthy());
    env.uiState.seed('preferences', { mediaWidget: false });
    await waitFor(() => expect(subscribed()).toEqual([]));
    expect(group()).toBeNull();
  });

  it('a non-boolean saved value behaves as on', async () => {
    env.uiState.seed('preferences', { mediaWidget: 'false' });
    await mount();
    await waitFor(() => expect(group()).toBeTruthy());
  });

  it('is independent of the status-widget preference', async () => {
    env.uiState.seed('preferences', { topBarWidgets: { battery: false, network: false, cpu: false, memory: false, disk: false } });
    await mount();
    await waitFor(() => expect(group()).toBeTruthy());
    expect(screen.queryByRole('group', { name: 'System status' })).toBeNull();
    const clock = screen.getByRole('button', { name: /^Open calendar/ });
    expect(group()!.compareDocumentPosition(clock) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });

  it('unmounting the bar releases the subscription', async () => {
    env.feed.publish('media', snapshot());
    const view = render(TopBar);
    await waitFor(() => expect(subscribed()).toEqual(['top-bar']));
    view.unmount();
    await waitFor(() => expect(subscribed()).toEqual([]));
  });
});
