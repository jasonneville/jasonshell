import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { createFakeStateFeed, type FakeStateFeed } from '../support/mockStateFeed';
import { createMockEvents, createMockIpc } from '../support/mockIpc';
import { resetStateFeedsForTests } from '../../src/lib/stateFeed.svelte';
import { tauriMocks } from './setup';
import IslandPanelSurface from '../../src/components/IslandPanelSurface.svelte';
import { installPanelObserver, setWindowSize, useDefaultWindow } from '../support/panelSize';

// Island panel (window `island-panel`, src/components/IslandPanelSurface.svelte). Rust owns the data; the surface follows
// the `media` and `system-status` feeds only while open.
//  * role="dialog" named "Media and weather" (carousel: Media + Weather tabs, see island-panel-carousel.test.ts); the media
//    card below is the Media tabpanel and keeps every behaviour it had. `island-panel:open` starts the feeds, `island-panel:closed` and unmount
//    release them (no subscription before the first open).
//  * Media card: art tile `data-testid="island-art"` (first letter of the app name), title, "Artist · Album" (album and
//    separator drop out when absent), the app name, and native buttons "Previous track" / "Pause"|"Play" / "Next track"
//    that send `media_control { action }` and are disabled by canPrevious / canPlayPause / canNext.
//    Empty state (null session): the text "Nothing playing" and no transport buttons.
//  * System row: `data-testid="island-ring-cpu"` and `island-ring-ram`, each containing its label (CPU / RAM) and the
//    whole-percent text ("23%"); a null value shows "—" and the word "unavailable"; `data-alert="true"` at >= 85
//    (attribute absent below).
//  * Escape -> `hide_island_panel` (no args). All text is rendered as text, never markup.
const session = (over: Record<string, unknown> = {}) => ({
  appName: 'Spotify', title: 'Song', artist: 'Artist', album: 'Album', status: 'playing',
  canPlayPause: true, canNext: true, canPrevious: true, ...over
});
const media = (over: Record<string, unknown> | null = {}) => ({ session: over === null ? null : session(over) });
const status = (over: Record<string, unknown> = {}) => ({
  battery: null, network: { state: 'connected', kind: 'wifi' }, cpuPercent: 23, memoryPercent: 41, disk: null, ...over
});

let ipc = createMockIpc();
let events = createMockEvents();
let server: FakeStateFeed;

beforeEach(() => {
  useDefaultWindow(); // jsdom reports 1024x768: pin the default 380x600 flyout as the fallback panel size
  resetStateFeedsForTests();
  server = createFakeStateFeed({ media: media(), 'system-status': status() });
  ipc = createMockIpc({
    media_control: () => undefined,
    hide_island_panel: () => undefined
  } as never, { strict: false });
  events = createMockEvents();
  const tauri = tauriMocks();
  tauri.invoke.mockImplementation(server.wrap(ipc.invoke as never, 'island-panel'));
  tauri.listen.mockImplementation(events.listen);
});
afterEach(() => {
  vi.restoreAllMocks();
  resetStateFeedsForTests();
});

const calls = (command: string) => ipc.callsOf(command as never);
const args = (command: string) => ipc.argsOf(command as never);
const dialog = () => screen.getByRole('dialog', { name: 'Media and weather' });
const ring = (kind: 'cpu' | 'ram') => screen.getByTestId(`island-ring-${kind}`);
const button = (name: string) => within(dialog()).getByRole('button', { name }) as HTMLButtonElement;
// The carousel header adds its own buttons ("Next: Weather"); the transport lives in the Media tabpanel.
const mediaPanel = () => screen.getByRole('tabpanel');
const settle = (ms = 40) => new Promise((resolve) => setTimeout(resolve, ms));

async function open(frames: { media?: unknown; status?: unknown } = {}) {
  if (frames.media !== undefined) server.publish('media', frames.media);
  if (frames.status !== undefined) server.publish('system-status', frames.status);
  const view = render(IslandPanelSurface);
  await waitFor(() => expect(events.listenerCount('island-panel:open')).toBe(1));
  await events.emit('island-panel:open');
  return view;
}
const subs = (topic: string) => server.subscribers(topic).map((sub) => sub.label);

describe('media card', () => {
  it('is a dialog with the title, artist and album, the app and the app-initial art tile', async () => {
    await open();
    await screen.findByText('Song');
    const d = within(dialog());
    expect(d.getByText('Spotify')).toBeTruthy();
    expect(d.getByText(/Artist\s*·\s*Album/)).toBeTruthy();
    expect(screen.getByTestId('island-art').textContent?.trim()).toBe('S');
    expect(d.queryByText('Nothing playing')).toBeNull();
  });

  it('drops the album and the separator when there is no album', async () => {
    await open({ media: media({ album: null }) });
    await screen.findByText('Artist');
    expect(within(dialog()).queryByText(/·/)).toBeNull();
  });

  it('shows Nothing playing and no transport buttons for an empty session', async () => {
    await open({ media: media(null) });
    expect(await screen.findByText('Nothing playing')).toBeTruthy();
    for (const name of ['Previous track', 'Pause', 'Play', 'Next track']) {
      expect(within(dialog()).queryByRole('button', { name }), name).toBeNull();
    }
    expect(screen.queryByTestId('island-art')).toBeNull();
  });

  it('keeps the system rings visible while nothing is playing', async () => {
    await open({ media: media(null) });
    await screen.findByText('Nothing playing');
    expect(ring('cpu').textContent).toContain('23%');
    expect(ring('ram').textContent).toContain('41%');
  });

  it('follows the next frames in place: text, toggle label and the empty state both ways', async () => {
    await open();
    await screen.findByText('Song');
    server.publish('media', media({ title: 'Other', artist: 'Band', status: 'paused', appName: 'Groove' }));
    await screen.findByText('Other');
    expect(button('Play')).toBeTruthy();
    expect(screen.getByTestId('island-art').textContent?.trim()).toBe('G');
    server.publish('media', media(null));
    await screen.findByText('Nothing playing');
    server.publish('media', media({ title: 'Again' }));
    await screen.findByText('Again');
    expect(button('Pause')).toBeTruthy();
  });

  it('renders hostile text as text, never as markup', async () => {
    await open({ media: media({ title: '<b id="pwn">bold</b>', artist: '<img src=x onerror="window.__pwn=1">', album: null }) });
    await screen.findByText('<b id="pwn">bold</b>');
    expect(document.getElementById('pwn')).toBeNull();
    expect(dialog().querySelector('img')).toBeNull();
    expect((window as unknown as { __pwn?: number }).__pwn).toBeUndefined();
  });

  it('keeps a very long title in one node (clamped by CSS) with the full text available', async () => {
    const title = 'T'.repeat(300);
    await open({ media: media({ title }) });
    expect(await screen.findByText(title)).toBeTruthy();
  });

  it('a blank title falls back to the app name without an empty heading', async () => {
    await open({ media: media({ title: '', artist: '' }) });
    await screen.findAllByText('Spotify');
    expect(within(dialog()).queryByText(/NaN|undefined|null/)).toBeNull();
  });
});

describe('transport', () => {
  it.each([
    ['Previous track', 'previous'],
    ['Pause', 'playPause'],
    ['Next track', 'next']
  ])('%s sends media_control { action: %s } exactly once', async (name, action) => {
    await open();
    await screen.findByText('Song');
    await fireEvent.click(button(name));
    await waitFor(() => expect(calls('media_control')).toHaveLength(1));
    expect(args('media_control')).toEqual([{ action }]);
  });

  it('a paused session sends playPause from the Play button and the label waits for the next frame', async () => {
    await open({ media: media({ status: 'paused' }) });
    await screen.findByText('Song');
    await fireEvent.click(button('Play'));
    await waitFor(() => expect(args('media_control')).toEqual([{ action: 'playPause' }]));
    expect(button('Play')).toBeTruthy();
    server.publish('media', media({ status: 'playing' }));
    await waitFor(() => expect(button('Pause')).toBeTruthy());
  });

  it.each([
    ['Previous track', { canPrevious: false }],
    ['Pause', { canPlayPause: false }],
    ['Next track', { canNext: false }]
  ])('%s is disabled only when its capability is false and sends nothing', async (name, over) => {
    await open({ media: media(over) });
    await screen.findByText('Song');
    const target = button(name);
    expect(target.disabled).toBe(true);
    for (const other of within(mediaPanel()).getAllByRole('button')) {
      if (other !== target) expect((other as HTMLButtonElement).disabled).toBe(false);
    }
    await fireEvent.click(target);
    await settle();
    expect(calls('media_control')).toHaveLength(0);
  });

  it('every transport control is a native, focusable button', async () => {
    await open();
    await screen.findByText('Song');
    const controls = within(mediaPanel()).getAllByRole('button');
    expect(controls).toHaveLength(3);
    for (const control of controls) {
      expect(control.tagName).toBe('BUTTON');
      expect(control.tabIndex).toBeGreaterThanOrEqual(0);
    }
    const next = button('Next track');
    next.focus();
    expect(document.activeElement).toBe(next);
    await fireEvent.click(next, { detail: 0 });
    await waitFor(() => expect(args('media_control')).toEqual([{ action: 'next' }]));
  });

  it('a failing media_control is caught and logged; the panel keeps working', async () => {
    const error = vi.spyOn(console, 'error').mockImplementation(() => {});
    ipc = createMockIpc({
      media_control: () => { throw { code: 'unavailable', message: 'no session' }; },
      hide_island_panel: () => undefined
    } as never, { strict: false });
    tauriMocks().invoke.mockImplementation(server.wrap(ipc.invoke as never, 'island-panel'));
    await open();
    await screen.findByText('Song');
    await fireEvent.click(button('Next track'));
    await waitFor(() => expect(error).toHaveBeenCalled());
    expect(button('Next track').disabled).toBe(false);
  });
});

describe('CPU and RAM rings', () => {
  it('show whole-percent text with their labels', async () => {
    await open();
    await screen.findByText('Song');
    expect(ring('cpu').textContent).toMatch(/CPU/);
    expect(ring('cpu').textContent).toContain('23%');
    expect(ring('ram').textContent).toMatch(/RAM/);
    expect(ring('ram').textContent).toContain('41%');
    expect(ring('cpu').hasAttribute('data-alert')).toBe(false);
    expect(ring('ram').hasAttribute('data-alert')).toBe(false);
  });

  it('draw an SVG arc each', async () => {
    await open();
    await screen.findByText('Song');
    expect(ring('cpu').querySelector('svg')).toBeTruthy();
    expect(ring('ram').querySelector('svg')).toBeTruthy();
  });

  it('a null value shows a dash and the word unavailable, only for that ring', async () => {
    await open({ status: status({ cpuPercent: null }) });
    await screen.findByText('Song');
    expect(ring('cpu').textContent).toContain('—');
    expect(ring('cpu').textContent?.toLowerCase()).toContain('unavailable');
    expect(ring('cpu').hasAttribute('data-alert')).toBe(false);
    expect(ring('ram').textContent).toContain('41%');
    expect(ring('ram').textContent?.toLowerCase()).not.toContain('unavailable');
  });

  it.each([
    [84, false],
    [85, true],
    [100, true]
  ])('%i percent: alert is %s', async (value, alert) => {
    await open({ status: status({ cpuPercent: value, memoryPercent: value }) });
    await screen.findByText('Song');
    expect(ring('cpu').getAttribute('data-alert')).toBe(alert ? 'true' : null);
    expect(ring('ram').getAttribute('data-alert')).toBe(alert ? 'true' : null);
  });

  it('alerts independently per ring and clears with the next frame', async () => {
    await open({ status: status({ cpuPercent: 90, memoryPercent: 30 }) });
    await screen.findByText('Song');
    expect(ring('cpu').getAttribute('data-alert')).toBe('true');
    expect(ring('ram').hasAttribute('data-alert')).toBe(false);
    server.publish('system-status', status({ cpuPercent: 10, memoryPercent: 95 }));
    await waitFor(() => expect(ring('ram').getAttribute('data-alert')).toBe('true'));
    expect(ring('cpu').hasAttribute('data-alert')).toBe(false);
    expect(ring('cpu').textContent).toContain('10%');
  });

  it('malformed or failed system-status frames never render NaN and the media card survives', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    await open();
    await screen.findByText('Song');
    server.publish('system-status', { cpuPercent: 'lots', memoryPercent: 500 });
    await settle(60);
    expect(dialog().textContent).not.toMatch(/NaN|undefined/);
    server.fail('system-status', 'failed');
    await settle(40);
    expect(screen.getByText('Song')).toBeTruthy();
    server.fail('system-status', null);
    server.publish('system-status', status({ cpuPercent: 7 }));
    await waitFor(() => expect(ring('cpu').textContent).toContain('7%'));
  });
});

describe('lifecycle and keyboard', () => {
  it('does not subscribe before the open event, then follows both feeds as the island-panel window', async () => {
    render(IslandPanelSurface);
    await waitFor(() => expect(events.listenerCount('island-panel:open')).toBe(1));
    await settle(40);
    expect(subs('media')).toEqual([]);
    expect(subs('system-status')).toEqual([]);
    await events.emit('island-panel:open');
    await waitFor(() => expect(subs('media')).toEqual(['island-panel']));
    await waitFor(() => expect(subs('system-status')).toEqual(['island-panel']));
  });

  it('releases both subscriptions on the closed event and resubscribes on the next open', async () => {
    await open();
    await waitFor(() => expect(subs('media')).toEqual(['island-panel']));
    await events.emit('island-panel:closed');
    await waitFor(() => expect(subs('media')).toEqual([]));
    await waitFor(() => expect(subs('system-status')).toEqual([]));
    await events.emit('island-panel:open');
    await waitFor(() => expect(subs('media')).toEqual(['island-panel']));
    await waitFor(() => expect(subs('system-status')).toEqual(['island-panel']));
    await screen.findByText('Song');
  });

  it('unmounting releases both subscriptions and the event listeners', async () => {
    const view = await open();
    await waitFor(() => expect(subs('media')).toEqual(['island-panel']));
    view.unmount();
    await waitFor(() => expect(subs('media')).toEqual([]));
    await waitFor(() => expect(subs('system-status')).toEqual([]));
    await waitFor(() => expect(events.listenerCount('island-panel:open')).toBe(0));
    await waitFor(() => expect(events.listenerCount('island-panel:closed')).toBe(0));
  });

  it('Escape asks the shell to hide the panel; other keys do not', async () => {
    await open();
    await screen.findByText('Song');
    await fireEvent.keyDown(dialog(), { key: 'a' });
    await fireEvent.keyDown(dialog(), { key: 'Enter' });
    expect(calls('hide_island_panel')).toHaveLength(0);
    await fireEvent.keyDown(dialog(), { key: 'Escape' });
    await waitFor(() => expect(calls('hide_island_panel')).toHaveLength(1));
    expect(args('hide_island_panel')[0] ?? {}).toEqual({});
  });

  it('Escape works from a focused transport button too', async () => {
    await open();
    await screen.findByText('Song');
    const next = button('Next track');
    next.focus();
    await fireEvent.keyDown(next, { key: 'Escape' });
    await waitFor(() => expect(calls('hide_island_panel')).toHaveLength(1));
  });

  it('a failing hide is caught and logged', async () => {
    const error = vi.spyOn(console, 'error').mockImplementation(() => {});
    ipc = createMockIpc({ hide_island_panel: () => { throw { code: 'failed', message: 'x' }; }, media_control: () => undefined } as never, { strict: false });
    tauriMocks().invoke.mockImplementation(server.wrap(ipc.invoke as never, 'island-panel'));
    await open();
    await screen.findByText('Song');
    await fireEvent.keyDown(dialog(), { key: 'Escape' });
    await waitFor(() => expect(error).toHaveBeenCalled());
    expect(dialog()).toBeTruthy();
  });
});

// Resizable panel: the root (#island-panel, the dialog) exposes the layout tier of its measured CONTENT box (window minus the
// 2px border) as data-panel-tier = compact (< 518) | medium (518..677) | wide (>= 678); the same literals drive the CSS
// @container rules (island-source-guard.test.ts). Without a measurement it falls back to window.innerWidth/innerHeight.
describe('data-panel-tier', () => {
  const tierOf = () => dialog().getAttribute('data-panel-tier');

  it('is compact in the default 380x600 window (fallback)', async () => {
    await open();
    await screen.findByText('Song');
    expect(tierOf()).toBe('compact');
  });

  it('follows the observed content box at the 517/518 and 677/678 boundaries, on the Media tab too', async () => {
    const observer = installPanelObserver();
    await open();
    await screen.findByText('Song');
    expect(observer.observed(), 'the dialog root is observed').toBeGreaterThan(0);
    for (const [width, expected] of [[378, 'compact'], [517, 'compact'], [518, 'medium'], [677, 'medium'], [678, 'wide'], [758, 'wide'], [1037, 'wide'], [1038, 'xwide'], [1598, 'xwide'], [517, 'compact']] as const) {
      observer.fire(width, 698);
      await waitFor(() => expect(tierOf(), `${width}`).toBe(expected));
    }
  });

  it('falls back to the window size (minus nothing exotic) when nothing was measured', async () => {
    setWindowSize(760, 900);
    await open();
    await screen.findByText('Song');
    expect(tierOf()).toBe('wide');
  });

  it('keeps the panel box and the media content while the tier changes (no remount, track text stays)', async () => {
    const observer = installPanelObserver();
    await open();
    await screen.findByText('Song');
    const before = dialog();
    observer.fire(758, 898);
    await waitFor(() => expect(tierOf()).toBe('wide'));
    expect(dialog()).toBe(before);
    expect(screen.getByText('Song')).toBeTruthy();
    expect(ring('cpu').textContent).toContain('23%');
  });

  it('the Media tab stays a single centred column at every size (no weather layout classes leak in)', async () => {
    const observer = installPanelObserver();
    await open();
    await screen.findByText('Song');
    observer.fire(758, 898);
    await waitFor(() => expect(tierOf()).toBe('wide'));
    expect(screen.queryByRole('tablist', { name: 'Graph metric' })).toBeNull();
    expect(within(mediaPanel()).getByRole('button', { name: 'Next track' })).toBeTruthy();
  });
});
