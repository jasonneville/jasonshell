import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { createFakeStateFeed, type FakeStateFeed } from '../support/mockStateFeed';
import { createMockEvents, createMockIpc } from '../support/mockIpc';
import { resetStateFeedsForTests } from '../../src/lib/stateFeed.svelte';
import { resetIconFailures } from '../../src/lib/iconFailures.svelte';
import { PANEL_WAVEFORM_BARS } from '../../src/features/island/waveform';
import { tauriMocks } from './setup';
import IslandPanelSurface from '../../src/components/IslandPanelSurface.svelte';
import { useDefaultWindow } from '../support/panelSize';

// D1 duotone island panel (src/components/IslandPanelSurface.svelte). Contract (tests/../d1-contract.md "Frontend 4"):
//  * `data-testid="island-backdrop"` with `data-art="image"` (valid artUrl) or `"app"` (no / invalid art); only while a session
//    exists (absent for Nothing playing and while loading). An inline SVG gradient map (`feColorMatrix` + `feComponentTransfer`)
//    does the duotone.
//  * `data-testid="island-art"`: the 52px art thumbnail `<img>` when artUrl, else the app icon, else the app initial.
//  * source line: `<img class="island-media-app-icon" alt="">` (16px) before the app name when appIconUrl is valid and has not
//    failed; NO green playing dot (no `.is-playing`); paused adds `<span class="island-media-state">Paused</span>`.
//  * `data-testid="island-waveform"` strip: aria-hidden, exactly 32 `<i>` bars (PANEL_WAVEFORM_BARS), its OWN row between the
//    meta row and the transport; `data-state="playing|paused"`, `data-waveform="live|idle|static"`; bars `transform: scaleY(n)`
//    with n in [0.16, 1], newest on the right.
//  * the `audio-peak` feed (label `island-panel`) is held ONLY while the panel is open AND status === 'playing' AND the user
//    has no `prefers-reduced-motion: reduce`; released on pause, close, unmount, reduced motion; a paused strip stays frozen,
//    a vanished session clears it.
// Layout (centring, fade, colours) needs a real engine: tests/browser/specs/top-bar-island.spec.mjs.
const ICON = `http://icon.localhost/${'a'.repeat(32)}`;
const ART = `http://icon.localhost/${'0123456789abcdef'.repeat(2)}`;
const PALETTE = { dominant: '#e8553a', secondary: '#1a3c8f' };
const session = (over: Record<string, unknown> = {}) => ({
  appName: 'Spotify', title: 'Song', artist: 'Artist', album: 'Album', status: 'playing',
  canPlayPause: true, canNext: true, canPrevious: true,
  appIconUrl: '', artUrl: '', artPalette: null, ...over
});
/** A full `media` frame with icon, art and palette. */
const rich = (over: Record<string, unknown> = {}) => ({ session: session({ appIconUrl: ICON, artUrl: ART, artPalette: PALETTE, ...over }) });
const media = (over: Record<string, unknown> | null = {}) => ({ session: over === null ? null : session(over) });
const status = () => ({ battery: null, network: { state: 'connected', kind: 'wifi' }, cpuPercent: 23, memoryPercent: 41, disk: null });

let ipc = createMockIpc();
let events = createMockEvents();
let server: FakeStateFeed;

beforeEach(() => {
  useDefaultWindow(); // jsdom reports 1024x768: pin the default 380x600 flyout as the fallback panel size
  resetStateFeedsForTests();
  resetIconFailures();
  server = createFakeStateFeed({ media: media(), 'system-status': status() });
  ipc = createMockIpc({ media_control: () => undefined, hide_island_panel: () => undefined } as never, { strict: false });
  events = createMockEvents();
  const tauri = tauriMocks();
  tauri.invoke.mockImplementation(server.wrap(ipc.invoke as never, 'island-panel'));
  tauri.listen.mockImplementation(events.listen);
});
afterEach(() => {
  vi.restoreAllMocks();
  resetStateFeedsForTests();
  resetIconFailures();
});

const settle = (ms = 40) => new Promise((resolve) => setTimeout(resolve, ms));
const dialog = () => screen.getByRole('dialog', { name: 'Media and weather' });
const backdrop = () => screen.queryByTestId('island-backdrop');
const strip = () => screen.queryByTestId('island-waveform') as HTMLElement | null;
const bars = () => Array.from(strip()?.querySelectorAll('i') ?? []) as HTMLElement[];
const scaleOf = (bar: HTMLElement) => {
  const match = /scaleY\(\s*([0-9.eE+-]+)\s*\)/.exec(bar.style.transform);
  return match ? Number(match[1]) : null;
};
const scales = () => bars().map(scaleOf);
const peakSubs = () => server.subscribers('audio-peak').map((sub) => sub.label);
const peakSubscribeCalls = () => server.subscribeCalls.filter((call) => call.topic === 'audio-peak');
const reduceMotion = () => {
  vi.stubGlobal('matchMedia', (media: string) => Object.assign(new EventTarget(), {
    matches: media.includes('prefers-reduced-motion'), media, onchange: null,
    addListener() {}, removeListener() {}
  }));
};

async function open(frame?: unknown) {
  if (frame !== undefined) server.publish('media', frame);
  const view = render(IslandPanelSurface);
  await waitFor(() => expect(events.listenerCount('island-panel:open')).toBe(1));
  await events.emit('island-panel:open');
  return view;
}

describe('PANEL_WAVEFORM_BARS', () => {
  it('is 48 and the strip renders exactly that many bars', async () => {
    expect(PANEL_WAVEFORM_BARS).toBe(48);
    await open();
    await waitFor(() => expect(bars()).toHaveLength(PANEL_WAVEFORM_BARS));
  });
});

describe('duotone backdrop', () => {
  it('uses data-art=image with the art URL and an SVG gradient map when the session has art', async () => {
    await open(rich());
    await screen.findByText('Song');
    const layer = backdrop();
    expect(layer).toBeTruthy();
    expect(layer!.getAttribute('data-art')).toBe('image');
    expect(dialog().innerHTML).toContain(ART);
    expect(document.querySelector('feColorMatrix')).toBeTruthy();
    expect(document.querySelector('feComponentTransfer')).toBeTruthy();
    expect(within(layer!).queryAllByRole('button')).toHaveLength(0);
  });

  it('falls back to data-art=app (duotone over the app icon / initial) without art', async () => {
    await open(media({ appIconUrl: ICON }));
    await screen.findByText('Song');
    expect(backdrop()!.getAttribute('data-art')).toBe('app');
    expect(document.querySelector('feColorMatrix')).toBeTruthy();
  });

  it('is app-driven for a session with no icon, no art and no palette at all', async () => {
    await open();
    await screen.findByText('Song');
    expect(backdrop()!.getAttribute('data-art')).toBe('app');
  });

  it('art with an unusable palette still renders as image (the duotone is derived from the app instead)', async () => {
    await open(media({ artUrl: ART, artPalette: { dominant: 'red', secondary: '#12' } }));
    await screen.findByText('Song');
    expect(backdrop()!.getAttribute('data-art')).toBe('image');
    expect(dialog().innerHTML).not.toMatch(/NaN|undefined/);
  });

  it('never renders a hostile art or icon URL; the backdrop falls back to the app palette', async () => {
    await open(media({ artUrl: 'javascript:alert(1)', appIconUrl: 'https://evil.test/x.png' }));
    await screen.findByText('Song');
    expect(backdrop()!.getAttribute('data-art')).toBe('app');
    expect(dialog().innerHTML).not.toContain('javascript:');
    expect(dialog().innerHTML).not.toContain('evil.test');
  });

  it('is absent for Nothing playing and while the first frame is loading', async () => {
    server.hold('media');
    await open();
    await settle(60);
    expect(backdrop()).toBeNull();
    expect(strip()).toBeNull();
    server.publish('media', media(null));
    server.release('media');
    await screen.findByText('Nothing playing');
    expect(backdrop()).toBeNull();
    expect(strip()).toBeNull();
    server.publish('media', rich());
    await waitFor(() => expect(backdrop()).toBeTruthy());
  });

  it('follows the track in place: art to app and back, and disappears with the session', async () => {
    await open(rich());
    await waitFor(() => expect(backdrop()?.getAttribute('data-art')).toBe('image'));
    server.publish('media', media({ title: 'Other' }));
    await waitFor(() => expect(backdrop()?.getAttribute('data-art')).toBe('app'));
    server.publish('media', media(null));
    await waitFor(() => expect(backdrop()).toBeNull());
  });
});

describe('art tile and source line', () => {
  it('the tile is the art image itself (decorative, no initial) when artUrl is valid', async () => {
    await open(rich());
    await screen.findByText('Song');
    const tile = screen.getByTestId('island-art');
    const img = tile.querySelector('img');
    expect(img?.getAttribute('src')).toBe(ART);
    expect(img?.getAttribute('alt')).toBe('');
    expect(tile.textContent?.trim()).toBe('');
  });

  it('the tile shows the app icon when there is no art, and the initial when there is neither', async () => {
    await open(media({ appIconUrl: ICON }));
    await screen.findByText('Song');
    const tile = screen.getByTestId('island-art');
    expect(tile.querySelector('img')?.getAttribute('src')).toBe(ICON);
    expect(tile.textContent?.trim()).toBe('');
    server.publish('media', media());
    await waitFor(() => expect(screen.getByTestId('island-art').textContent?.trim()).toBe('S'));
    expect(screen.getByTestId('island-art').querySelector('img')).toBeNull();
  });

  it('a failed art load falls back to the icon, then to the initial, without breaking the panel', async () => {
    await open(rich());
    await screen.findByText('Song');
    await fireEvent.error(screen.getByTestId('island-art').querySelector('img')!);
    await waitFor(() => expect(screen.getByTestId('island-art').querySelector('img')?.getAttribute('src')).toBe(ICON));
    await fireEvent.error(screen.getByTestId('island-art').querySelector(`img[src="${ICON}"]`)!);
    await waitFor(() => expect(screen.getByTestId('island-art').textContent?.trim()).toBe('S'));
    expect(screen.getByText('Song')).toBeTruthy();
  });

  it('puts a 16px app icon img (alt empty) before the app name in the source line', async () => {
    await open(rich());
    await screen.findByText('Song');
    const icon = dialog().querySelector('img.island-media-app-icon') as HTMLImageElement | null;
    expect(icon).toBeTruthy();
    expect(icon!.getAttribute('src')).toBe(ICON);
    expect(icon!.getAttribute('alt')).toBe('');
    const name = within(dialog()).getByText('Spotify');
    expect(icon!.compareDocumentPosition(name) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(icon!.closest('.island-media-meta')).toBeTruthy();
  });

  it('omits the source icon without a valid appIconUrl and when it fails to load', async () => {
    await open(media());
    await screen.findByText('Song');
    expect(dialog().querySelector('img.island-media-app-icon')).toBeNull();
    server.publish('media', media({ appIconUrl: ICON }));
    await waitFor(() => expect(dialog().querySelector('img.island-media-app-icon')).toBeTruthy());
    await fireEvent.error(dialog().querySelector('img.island-media-app-icon')!);
    await waitFor(() => expect(dialog().querySelector('img.island-media-app-icon')).toBeNull());
  });

  it('has no green playing dot: nothing carries the is-playing marker, playing or not', async () => {
    await open(rich());
    await screen.findByText('Song');
    expect(dialog().querySelector('.is-playing')).toBeNull();
    server.publish('media', rich({ status: 'paused' }));
    await screen.findByText('Paused');
    expect(dialog().querySelector('.is-playing')).toBeNull();
  });

  it('shows the word Paused (island-media-state) only while paused', async () => {
    await open(rich());
    await screen.findByText('Song');
    expect(within(dialog()).queryByText('Paused')).toBeNull();
    server.publish('media', rich({ status: 'paused' }));
    const word = await within(dialog()).findByText('Paused');
    expect(word.classList.contains('island-media-state')).toBe(true);
    const name = within(dialog()).getByText('Spotify');
    expect(name.compareDocumentPosition(word) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    server.publish('media', rich({ status: 'playing' }));
    await waitFor(() => expect(within(dialog()).queryByText('Paused')).toBeNull());
  });

  it('keeps the transport and the dialog name unchanged with the new decoration', async () => {
    await open(rich());
    await screen.findByText('Song');
    for (const name of ['Previous track', 'Pause', 'Next track']) expect(within(dialog()).getByRole('button', { name })).toBeTruthy();
    expect(within(screen.getByRole('tabpanel')).getAllByRole('button')).toHaveLength(3);
  });
});

describe('waveform strip structure and state', () => {
  it('is an aria-hidden wave of exactly PANEL_WAVEFORM_BARS bars, outside the meta row', async () => {
    await open(rich());
    await screen.findByText('Song');
    await waitFor(() => expect(strip()).toBeTruthy());
    expect(strip()!.getAttribute('aria-hidden')).toBe('true');
    expect(bars()).toHaveLength(PANEL_WAVEFORM_BARS);
    expect(strip()!.textContent?.trim()).toBe('');
    expect(strip()!.closest('.island-media-meta')).toBeNull();
    const art = screen.getByTestId('island-art');
    expect(art.parentElement!.contains(strip()!)).toBe(false);
    const previous = within(dialog()).getByRole('button', { name: 'Previous track' });
    expect(art.compareDocumentPosition(strip()!) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(strip()!.compareDocumentPosition(previous) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(strip()!.contains(previous)).toBe(false);
    expect(within(dialog()).queryAllByRole('img')).toHaveLength(0);
  });

  it('is idle while playing without a first frame, live after one, idle again on a feed error, live when healed', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    server.hold('audio-peak');
    await open(rich());
    await waitFor(() => expect(peakSubs()).toEqual(['island-panel']));
    await waitFor(() => expect(strip()).toBeTruthy());
    expect(strip()!.getAttribute('data-state')).toBe('playing');
    expect(strip()!.getAttribute('data-waveform')).toBe('idle');
    server.release('audio-peak');
    server.publish('audio-peak', { peak: 0.6 });
    await waitFor(() => expect(strip()!.getAttribute('data-waveform')).toBe('live'));
    server.fail('audio-peak', 'failed');
    await waitFor(() => expect(strip()!.getAttribute('data-waveform')).toBe('idle'));
    server.fail('audio-peak', null);
    server.publish('audio-peak', { peak: 0.7 });
    await waitFor(() => expect(strip()!.getAttribute('data-waveform')).toBe('live'));
  });

  it('live bars: scaleY in [0.16, 1], silence at the 0.16 floor, newest (rightmost) tallest, history scrolls left', async () => {
    server.publish('audio-peak', { peak: 0 });
    await open(rich());
    await waitFor(() => expect(strip()?.getAttribute('data-waveform')).toBe('live'));
    await waitFor(() => expect(scales().every((value) => value !== null)).toBe(true));
    for (const value of scales()) expect(value!).toBeCloseTo(0.16, 2);
    server.publish('audio-peak', { peak: 1 });
    await waitFor(() => expect(scaleOf(bars().at(-1)!)!).toBeGreaterThan(0.16));
    const loud = scales();
    expect(loud.slice(0, -1).every((value) => value! < loud.at(-1)!)).toBe(true);
    server.publish('audio-peak', { peak: 0 });
    await waitFor(() => expect(scaleOf(bars().at(-1)!)!).toBeLessThan(loud.at(-1)!));
    const after = scales();
    expect(after.at(-2)!).toBe(loud.at(-1)!);
    expect(after.at(-2)!).toBe(Math.max(...after.map((value) => value!)));
    for (const value of after) {
      expect(Number.isFinite(value!)).toBe(true);
      expect(value!).toBeGreaterThanOrEqual(0.16 - 1e-9);
      expect(value!).toBeLessThanOrEqual(1);
    }
  });

  it('malformed or out-of-range peaks never put NaN/undefined into a bar style', async () => {
    await open(rich());
    await waitFor(() => expect(peakSubs()).toEqual(['island-panel']));
    for (const payload of [{ peak: 'loud' }, { peak: Number.NaN }, { peak: 50 }, { peak: -3 }, null, { level: 1 }]) {
      server.publish('audio-peak', payload);
      await settle(25);
    }
    for (const bar of bars()) expect(bar.getAttribute('style') ?? '').not.toMatch(/NaN|undefined|null|Infinity/);
    for (const value of scales().filter((entry) => entry !== null)) expect(value!).toBeLessThanOrEqual(1);
  });

  it('paused: static + data-state=paused, frozen bars, feed released and later peaks ignored', async () => {
    await open(rich());
    await waitFor(() => expect(peakSubs()).toEqual(['island-panel']));
    server.publish('audio-peak', { peak: 0.2 });
    server.publish('audio-peak', { peak: 1 });
    await waitFor(() => expect(strip()!.getAttribute('data-waveform')).toBe('live'));
    await waitFor(() => expect(scaleOf(bars().at(-1)!)!).toBeGreaterThan(0.16));
    server.publish('media', rich({ status: 'paused' }));
    await waitFor(() => expect(strip()!.getAttribute('data-state')).toBe('paused'));
    expect(strip()!.getAttribute('data-waveform')).toBe('static');
    await waitFor(() => expect(peakSubs()).toEqual([]));
    // A2: a paused wave settles toward the floor (sinks, not frozen); later peaks are ignored.
    server.publish('audio-peak', { peak: 0.05 });
    await waitFor(() => expect(scaleOf(bars().at(-1)!)!).toBeLessThan(0.25), { timeout: 4000 });
    expect(scaleOf(bars().at(-1)!)!).toBeGreaterThanOrEqual(0.16 - 1e-9);
    expect(bars()).toHaveLength(PANEL_WAVEFORM_BARS);
  });

  it('paused from the first frame: strip is present, static, 48 bars, and the feed is never subscribed', async () => {
    await open(rich({ status: 'paused' }));
    await waitFor(() => expect(strip()).toBeTruthy());
    expect(strip()!.getAttribute('data-state')).toBe('paused');
    expect(strip()!.getAttribute('data-waveform')).toBe('static');
    expect(bars()).toHaveLength(PANEL_WAVEFORM_BARS);
    await settle(80);
    expect(peakSubscribeCalls()).toEqual([]);
  });

  it('resuming resubscribes and goes live again', async () => {
    await open(rich({ status: 'paused' }));
    await waitFor(() => expect(strip()).toBeTruthy());
    server.publish('media', rich({ status: 'playing' }));
    await waitFor(() => expect(peakSubs()).toEqual(['island-panel']));
    server.publish('audio-peak', { peak: 0.5 });
    await waitFor(() => expect(strip()!.getAttribute('data-waveform')).toBe('live'));
    expect(strip()!.getAttribute('data-state')).toBe('playing');
  });

  it('a vanished session clears the strip, and the next track starts from silence', async () => {
    await open(rich());
    await waitFor(() => expect(peakSubs()).toEqual(['island-panel']));
    server.publish('audio-peak', { peak: 1 });
    await waitFor(() => expect(scaleOf(bars().at(-1)!)!).toBeGreaterThan(0.16));
    server.publish('media', media(null));
    await waitFor(() => expect(strip()).toBeNull());
    await waitFor(() => expect(peakSubs()).toEqual([]));
    server.publish('media', rich({ title: 'Again' }));
    await waitFor(() => expect(strip()).toBeTruthy());
    await waitFor(() => expect(peakSubs()).toEqual(['island-panel']));
    server.publish('audio-peak', { peak: 0 });
    await waitFor(() => expect(strip()!.getAttribute('data-waveform')).toBe('live'));
    await waitFor(() => expect(scales().every((value) => value !== null)).toBe(true));
    for (const value of scales()) expect(value!, 'no stale loud bar from the previous track').toBeCloseTo(0.16, 2);
  });
});

describe('audio-peak subscription lifecycle', () => {
  it('is not subscribed before the open event; open + playing subscribes as the island-panel window', async () => {
    render(IslandPanelSurface);
    await waitFor(() => expect(events.listenerCount('island-panel:open')).toBe(1));
    await settle(60);
    expect(peakSubscribeCalls()).toEqual([]);
    await events.emit('island-panel:open');
    await waitFor(() => expect(peakSubs()).toEqual(['island-panel']));
  });

  it('releases on pause and resubscribes on play', async () => {
    await open(rich());
    await waitFor(() => expect(peakSubs()).toEqual(['island-panel']));
    server.publish('media', rich({ status: 'paused' }));
    await waitFor(() => expect(peakSubs()).toEqual([]));
    server.publish('media', rich({ status: 'playing' }));
    await waitFor(() => expect(peakSubs()).toEqual(['island-panel']));
  });

  it.each(['stopped', 'changing', 'closed', 'opened', 'unknown'])('does not hold the feed for status %s', async (state) => {
    await open(rich({ status: state }));
    await screen.findByText('Song');
    await settle(80);
    expect(peakSubscribeCalls()).toEqual([]);
  });

  it('never subscribes for Nothing playing or while loading', async () => {
    server.hold('media');
    await open();
    await settle(60);
    expect(peakSubscribeCalls()).toEqual([]);
    server.publish('media', media(null));
    server.release('media');
    await screen.findByText('Nothing playing');
    await settle(60);
    expect(peakSubscribeCalls()).toEqual([]);
  });

  it('releases on the closed event and resubscribes on the next open (history restarts)', async () => {
    await open(rich());
    await waitFor(() => expect(peakSubs()).toEqual(['island-panel']));
    await events.emit('island-panel:closed');
    await waitFor(() => expect(peakSubs()).toEqual([]));
    await events.emit('island-panel:open');
    await waitFor(() => expect(peakSubs()).toEqual(['island-panel']));
  });

  it('a media frame arriving while the panel is closed does not start the feed', async () => {
    await open(rich({ status: 'paused' }));
    await screen.findByText('Song');
    await events.emit('island-panel:closed');
    server.publish('media', rich({ status: 'playing' }));
    await settle(80);
    expect(peakSubs()).toEqual([]);
    await events.emit('island-panel:open');
    await waitFor(() => expect(peakSubs()).toEqual(['island-panel']));
  });

  it('unmounting releases the feed', async () => {
    const view = await open(rich());
    await waitFor(() => expect(peakSubs()).toEqual(['island-panel']));
    view.unmount();
    await waitFor(() => expect(peakSubs()).toEqual([]));
  });

  it('reduced motion: never subscribes, strip is static, bars carry no scaleY', async () => {
    reduceMotion();
    await open(rich());
    await waitFor(() => expect(strip()).toBeTruthy());
    await settle(80);
    expect(peakSubscribeCalls()).toEqual([]);
    expect(strip()!.getAttribute('data-waveform')).toBe('static');
    expect(bars()).toHaveLength(PANEL_WAVEFORM_BARS);
    expect(scales().every((value) => value === null || Math.abs(value - 0.16) < 1e-9)).toBe(true);
  });

  it('turning reduced motion on while live releases the feed and freezes the strip', async () => {
    const query = Object.assign(new EventTarget(), {
      matches: false, media: '(prefers-reduced-motion: reduce)', onchange: null as unknown, addListener() {}, removeListener() {}
    });
    vi.stubGlobal('matchMedia', (media: string) => (media.includes('prefers-reduced-motion') ? query : Object.assign(new EventTarget(), { matches: false, media, addListener() {}, removeListener() {} })));
    await open(rich());
    await waitFor(() => expect(peakSubs()).toEqual(['island-panel']));
    server.publish('audio-peak', { peak: 0.9 });
    await waitFor(() => expect(strip()!.getAttribute('data-waveform')).toBe('live'));
    query.matches = true;
    query.dispatchEvent(new Event('change'));
    await waitFor(() => expect(peakSubs()).toEqual([]));
    expect(strip()!.getAttribute('data-waveform')).toBe('static');
  });

  it('a subscribe failure for audio-peak leaves the panel working and the strip idle', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    server.fail('audio-peak', 'unavailable');
    await open(rich());
    await screen.findByText('Song');
    await waitFor(() => expect(strip()?.getAttribute('data-waveform')).toBe('idle'));
    expect(within(dialog()).getByRole('button', { name: 'Pause' })).toBeTruthy();
  });
});
