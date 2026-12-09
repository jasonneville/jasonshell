import { render, screen, waitFor, fireEvent } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { createFakeStateFeed, type FakeStateFeed } from '../support/mockStateFeed';
import { createMockEvents, createMockIpc } from '../support/mockIpc';
import { resetStateFeedsForTests } from '../../src/lib/stateFeed.svelte';
import { PANEL_WAVEFORM_BARS } from '../../src/features/island/waveform';
import { tauriMocks } from './setup';
import IslandPanelSurface from '../../src/components/IslandPanelSurface.svelte';
import { useDefaultWindow } from '../support/panelSize';

// A2 Scrub Preview wiring through the production IslandPanelSurface (feeds, waveform history, commands).
//  * the media frame parses positionMs / durationMs / positionUpdatedAtMs / canSeek / volume and reaches the tab;
//  * seek commit -> `media_seek { positionMs }`, volume -> `media_set_volume { percent }`, mute -> `media_set_mute { muted }`;
//  * PANEL_WAVEFORM_BARS is 48; the wave holds still while dragging the seek bar; paused = "settle" (bars sink toward a low
//    tide line, they do not freeze) unless reduced motion (then nothing animates).
// The new commands are recorded by a local wrapper so these tests do not depend on the generated command inventory.
const NEW_COMMANDS = new Set(['media_seek', 'media_set_volume', 'media_set_mute']);
const NOW = 1_700_000_000_000;
const session = (over: Record<string, unknown> = {}) => ({
  appName: 'Spotify', title: 'Song', artist: 'Artist', album: 'Album', status: 'playing',
  canPlayPause: true, canNext: true, canPrevious: true, appIconUrl: '', artUrl: '', artPalette: null,
  positionMs: 83_000, durationMs: 225_000, positionUpdatedAtMs: Date.now(), canSeek: true, volume: { percent: 67, muted: false }, ...over
});
const media = (over: Record<string, unknown> = {}) => ({ session: session(over) });
const status = () => ({ battery: null, network: { state: 'connected', kind: 'wifi' }, cpuPercent: 23, memoryPercent: 41, disk: null });

let ipc = createMockIpc();
let events = createMockEvents();
let server: FakeStateFeed;
let extra: Array<{ command: string; args: Record<string, unknown> }> = [];

beforeEach(() => {
  useDefaultWindow();
  resetStateFeedsForTests();
  extra = [];
  server = createFakeStateFeed({ media: media(), 'system-status': status() });
  ipc = createMockIpc({ media_control: () => undefined, hide_island_panel: () => undefined } as never, { strict: false });
  events = createMockEvents();
  const tauri = tauriMocks();
  const wrapped = server.wrap(ipc.invoke as never, 'island-panel');
  tauri.invoke.mockImplementation(((command: string, args: Record<string, unknown>) => {
    if (NEW_COMMANDS.has(command)) { extra.push({ command, args: args ?? {} }); return Promise.resolve(undefined); }
    return (wrapped as (...a: unknown[]) => unknown)(command, args);
  }) as never);
  tauri.listen.mockImplementation(events.listen);
  if (!('PointerEvent' in window)) {
    (window as unknown as Record<string, unknown>).PointerEvent = class extends MouseEvent {
      pointerId: number; pointerType: string; isPrimary: boolean;
      constructor(type: string, init: Record<string, unknown> = {}) {
        super(type, init as MouseEventInit);
        this.pointerId = Number(init.pointerId ?? 1); this.pointerType = String(init.pointerType ?? 'mouse'); this.isPrimary = true;
      }
    };
  }
  for (const method of ['setPointerCapture', 'releasePointerCapture', 'hasPointerCapture']) (Element.prototype as unknown as Record<string, unknown>)[method] = () => true;
  vi.spyOn(Element.prototype, 'getBoundingClientRect').mockImplementation(function (this: Element) {
    const inSlider = this.closest('[role="slider"]') !== null;
    const width = inSlider ? 200 : 0;
    return { x: 0, y: 0, left: 0, top: 0, right: width, bottom: inSlider ? 12 : 0, width, height: inSlider ? 12 : 0, toJSON: () => ({}) } as DOMRect;
  });
});
afterEach(() => { vi.restoreAllMocks(); resetStateFeedsForTests(); });

const sent = (command: string) => extra.filter((entry) => entry.command === command).map((entry) => entry.args);
const seekEl = () => screen.getByRole('slider', { name: 'Seek' });
const volEl = () => screen.getByRole('slider', { name: 'Volume' });
const strip = () => screen.getByTestId('island-waveform');
const bars = () => Array.from(strip().querySelectorAll('i')) as HTMLElement[];
const scaleOf = (bar: HTMLElement) => Number(/scaleY\(\s*([0-9.eE+-]+)\s*\)/.exec(bar.style.transform)?.[1] ?? NaN);
const scales = () => bars().map(scaleOf);
const ptr = (target: Element, type: string, x: number) => target.dispatchEvent(new (window as unknown as { PointerEvent: new (type: string, init: Record<string, unknown>) => Event }).PointerEvent(type, { bubbles: true, cancelable: true, clientX: x, clientY: 5, button: 0, pointerId: 1, pointerType: 'mouse' }));
const reduceMotion = () => vi.stubGlobal('matchMedia', (query: string) => Object.assign(new EventTarget(), {
  matches: query.includes('prefers-reduced-motion'), media: query, onchange: null, addListener() {}, removeListener() {}
}));

async function open(frame?: unknown) {
  if (frame !== undefined) server.publish('media', frame);
  const view = render(IslandPanelSurface);
  await waitFor(() => expect(events.listenerCount('island-panel:open')).toBe(1));
  await events.emit('island-panel:open');
  await screen.findByText('Song');
  return view;
}

describe('wave size', () => {
  it('PANEL_WAVEFORM_BARS is 48 and the strip renders 48 tinted bars', async () => {
    expect(PANEL_WAVEFORM_BARS).toBe(48);
    await open();
    await waitFor(() => expect(bars()).toHaveLength(48));
    for (const bar of bars()) expect(bar.hasAttribute('data-tint')).toBe(true);
  });
});

describe('command wiring', () => {
  it('seek keyboard commit sends media_seek { positionMs }', async () => {
    await open(media({ status: 'paused', positionMs: 83_000 }));
    await fireEvent.keyDown(seekEl(), { key: 'ArrowRight' });
    await waitFor(() => expect(sent('media_seek')).toHaveLength(1));
    expect(Object.keys(sent('media_seek')[0])).toEqual(['positionMs']);
    expect(sent('media_seek')[0].positionMs).toBeCloseTo(88_000, -3);
  });

  it('a drag sends exactly one media_seek on release', async () => {
    await open(media({ status: 'paused' }));
    ptr(seekEl(), 'pointerdown', 100);
    ptr(seekEl(), 'pointermove', 150);
    await new Promise((resolve) => setTimeout(resolve, 30));
    expect(sent('media_seek')).toEqual([]);
    ptr(seekEl(), 'pointerup', 150);
    await waitFor(() => expect(sent('media_seek')).toHaveLength(1));
    expect(sent('media_seek')[0].positionMs).toBeCloseTo(168_750, -3);
  });

  it('volume keys and drag send media_set_volume { percent } with integers 0..100', async () => {
    await open();
    await fireEvent.keyDown(volEl(), { key: 'ArrowRight' });
    await waitFor(() => expect(sent('media_set_volume')).toEqual([{ percent: 72 }]));
    ptr(volEl(), 'pointerdown', 100);
    await waitFor(() => expect(sent('media_set_volume').at(-1)).toEqual({ percent: 50 }));
    ptr(volEl(), 'pointerup', 100);
  });

  it('mute sends media_set_mute { muted: true } and, once the feed says muted, { muted: false }', async () => {
    await open();
    await fireEvent.click(screen.getByRole('button', { name: 'Mute' }));
    await waitFor(() => expect(sent('media_set_mute')).toEqual([{ muted: true }]));
    server.publish('media', media({ volume: { percent: 67, muted: true } }));
    await fireEvent.click(await screen.findByRole('button', { name: 'Unmute' }));
    await waitFor(() => expect(sent('media_set_mute')).toEqual([{ muted: true }, { muted: false }]));
  });

  it('a new media frame moves the slider (feed -> tab) and the elapsed label', async () => {
    await open(media({ status: 'paused', positionMs: 83_000 }));
    expect(seekEl().getAttribute('aria-valuetext')).toBe('1:23 of 3:45');
    server.publish('media', media({ status: 'paused', positionMs: 150_000 }));
    await waitFor(() => expect(seekEl().getAttribute('aria-valuetext')).toBe('2:30 of 3:45'));
    server.publish('media', media({ volume: { percent: 30, muted: false } }));
    await waitFor(() => expect(volEl().getAttribute('aria-valuenow')).toBe('30'));
  });

  it('a live frame (isLive, durationMs null) shows the LIVE badge and a disabled seek', async () => {
    await open(media({ durationMs: null, positionMs: null, canSeek: false, positionUpdatedAtMs: null, isLive: true }));
    expect(screen.getByText('LIVE')).toBeTruthy();
    expect(seekEl().getAttribute('aria-disabled')).toBe('true');
  });

  it('a frame with no timeline but not live shows no LIVE badge, no times, and a plain disabled seek', async () => {
    await open(media({ durationMs: null, positionMs: null, canSeek: false, positionUpdatedAtMs: null, isLive: false }));
    expect(screen.queryByText('LIVE')).toBeNull();
    expect(screen.queryByTestId('island-elapsed')).toBeNull();
    expect(seekEl().getAttribute('aria-disabled')).toBe('true');
    expect(seekEl().getAttribute('aria-valuetext')).toBe('Seeking unavailable');
  });

  it('a frame without any of the new fields (older backend) does not crash and sends nothing', async () => {
    await open({ session: { appName: 'Spotify', title: 'Song', artist: 'Artist', album: 'Album', status: 'playing', canPlayPause: true, canNext: true, canPrevious: true } });
    expect(screen.getByText('Song')).toBeTruthy();
    expect(extra).toEqual([]);
  });
});

describe('wave motion', () => {
  const peakFrames = async (values: number[]) => {
    for (const peak of values) { server.publish('audio-peak', { peak }); await Promise.resolve(); }
  };

  it('holds still while the seek bar is dragged, then moves again after release', async () => {
    await open();
    await waitFor(() => expect(server.subscribers('audio-peak')).toHaveLength(1));
    await peakFrames([0.3, 0.9, 0.5, 0.8]);
    await waitFor(() => expect(scaleOf(bars().at(-1)!)).toBeGreaterThan(0.2));
    ptr(seekEl(), 'pointerdown', 100);
    const held = scales();
    await peakFrames([1, 0.2, 1, 0.2, 0.6]);
    await new Promise((resolve) => setTimeout(resolve, 150));
    expect(scales()).toEqual(held);
    ptr(seekEl(), 'pointerup', 100);
    await peakFrames([0.05, 0.05, 0.05]);
    await waitFor(() => expect(scales()).not.toEqual(held));
  });

  it('canSeek turning false mid-drag unfreezes the wave and sends no media_seek', async () => {
    await open();
    await waitFor(() => expect(server.subscribers('audio-peak')).toHaveLength(1));
    await peakFrames([0.3, 0.9, 0.5, 0.8]);
    ptr(seekEl(), 'pointerdown', 100);
    await peakFrames([1, 0.2, 1]);
    const held = scales();
    await new Promise((resolve) => setTimeout(resolve, 60));
    expect(scales()).toEqual(held);
    server.publish('media', media({ canSeek: false }));
    await waitFor(() => expect(seekEl().getAttribute('aria-disabled')).toBe('true'));
    await peakFrames([0.05, 0.95, 0.05]);
    await waitFor(() => expect(scales()).not.toEqual(held));
    ptr(seekEl(), 'pointerup', 100);
    await new Promise((resolve) => setTimeout(resolve, 30));
    expect(sent('media_seek')).toEqual([]);
  });

  it('settle stops scheduling once the bars sit on the low line', async () => {
    await open();
    await waitFor(() => expect(server.subscribers('audio-peak')).toHaveLength(1));
    await peakFrames([0.2, 1, 1, 1]);
    vi.useFakeTimers();
    server.publish('media', media({ status: 'paused' }));
    await vi.advanceTimersByTimeAsync(6000);
    const settled = scales();
    expect(Math.max(...settled)).toBeLessThan(0.25);
    const idleTimers = vi.getTimerCount();
    await vi.advanceTimersByTimeAsync(1000);
    expect(scales()).toEqual(settled);
    expect(vi.getTimerCount()).toBeLessThanOrEqual(idleTimers);
    // Nothing re-arms a 62 ms step: every pending timer is either immediate or a slower one.
    for (let step = 0; step < 4; step += 1) {
      const before = Date.now();
      vi.advanceTimersToNextTimer();
      const waited = Date.now() - before;
      expect(waited === 0 || waited > 100, `next timer after ${waited} ms`).toBe(true);
    }
    vi.useRealTimers();
  });

  it('paused = settle: bars sink toward a low tide line instead of freezing', async () => {
    await open();
    await waitFor(() => expect(server.subscribers('audio-peak')).toHaveLength(1));
    await peakFrames([0.2, 1, 1, 1, 1]);
    await waitFor(() => expect(scaleOf(bars().at(-1)!)).toBeGreaterThan(0.6));
    const start = scaleOf(bars().at(-1)!);
    vi.useFakeTimers();
    server.publish('media', media({ status: 'paused' }));
    await vi.advanceTimersByTimeAsync(130);
    const mid = scaleOf(bars().at(-1)!);
    expect(mid).toBeLessThan(start - 0.02);
    expect(mid).toBeGreaterThan(0.3);
    await vi.advanceTimersByTimeAsync(4000);
    const end = scaleOf(bars().at(-1)!);
    expect(end).toBeLessThan(0.25);
    expect(end).toBeGreaterThanOrEqual(0.16 - 1e-9);
    vi.useRealTimers();
  });

  it('reduced motion: no wave animation tick, a paused strip stays exactly as it was', async () => {
    reduceMotion();
    await open();
    await new Promise((resolve) => setTimeout(resolve, 30));
    vi.useFakeTimers();
    const before = scales();
    server.publish('media', media({ status: 'paused' }));
    await vi.advanceTimersByTimeAsync(3000);
    expect(scales()).toEqual(before);
    vi.useRealTimers();
  });
});
