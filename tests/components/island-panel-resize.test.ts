import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { resetStateFeedsForTests } from '../../src/lib/stateFeed.svelte';
import { setUiStateClientForTests } from '../../src/lib/uiState';
import { createWeatherHarness, pinDate, stateWith, type WeatherHarness } from '../support/weatherPanelHarness';
import { NOW_MS, SEATTLE } from '../support/weatherFixtures';
import { installPanelObserver, setWindowSize, useDefaultWindow, type PanelObserver } from '../support/panelSize';
import { tauriMocks } from './setup';
import IslandPanelSurface from '../../src/components/IslandPanelSurface.svelte';
import { resizeIslandPanel } from '../../src/lib/islandPanel';

// Resizable island panel, renderer half (window `island-panel`). Rust owns the window; the panel asks for a size with
// `resize_island_panel { request: { width, height, commit } }` (logical px, WINDOW size; the content box is 2px smaller per axis).
// Contract pinned here:
//   * Grip: a button named "Resize panel, <W> by <H>. Arrow keys resize, Shift for larger steps, Home resets." (the aria-label
//     tracks the requested size, and follows a size Rust reports through the root ResizeObserver, #island-panel, content box).
//     It is on both tabs. A size tag (test id island-size-tag, "W × H") and a polite live region announce the size.
//   * Pointer: width = startW + 2*dx (centred under the pill), height = startH + dy, dx/dy from SCREEN coordinates (the window
//     moves while resizing, so client coordinates would drift). Moves are coalesced to animation frames with ONE request in flight
//     (latest size wins). pointerup / pointercancel send exactly one `commit: true` if the size changed; a drag that never changes
//     the size sends nothing.
//   * Keys on the grip: arrows 20px, Shift 100, End 760x900 (commit:false, then one trailing commit:true ~400ms after the last
//     step), Home / double-click reset 380x600 with an immediate commit:true that supersedes any pending trailing commit. Handled
//     keys (arrows, Home, End) stop propagating so the carousel does not also react. `island-panel:closed` flushes a pending commit.
type Request = { width: number; height: number; commit: boolean };
let h: WeatherHarness;
let ro: PanelObserver;
let requests: Request[];
let gate: ((request: Request) => Promise<void> | undefined) | null;

beforeEach(() => {
  pinDate(NOW_MS);
  useDefaultWindow();
  ro = installPanelObserver();
  h = createWeatherHarness({ weather: stateWith([SEATTLE], { units: 'metric', lastTab: 'weather' }) });
  requests = [];
  gate = null;
  const tauri = tauriMocks();
  const base = tauri.invoke.getMockImplementation()!;
  tauri.invoke.mockImplementation(async (command: string, args: unknown, ...rest: unknown[]) => {
    if (command === 'resize_island_panel') {
      const request = structuredClone((args as { request: Request }).request);
      requests.push(request);
      return gate?.(request);
    }
    return (base as (...all: unknown[]) => unknown)(command, args, ...rest);
  });
  for (const target of [HTMLElement.prototype as unknown as Record<string, unknown>]) {
    target.setPointerCapture = vi.fn();
    target.releasePointerCapture = vi.fn();
    target.hasPointerCapture = () => true;
  }
});
afterEach(() => {
  h.stop();
  vi.restoreAllMocks();
  resetStateFeedsForTests();
  setUiStateClientForTests(null);
});

const settle = (ms = 40) => new Promise((resolve) => setTimeout(resolve, ms));
const gripName = /^Resize panel, \d+ by \d+\. Arrow keys resize, Shift for larger steps, Home resets\.$/;
const grip = () => screen.getByRole('button', { name: gripName });
const gripLabel = () => grip().getAttribute('aria-label');
const commits = () => requests.filter((request) => request.commit);
const live = (): Request[] => requests.filter((request) => !request.commit);
const panel = () => document.getElementById('island-panel')!;

async function open(tab: 'weather' | 'media' = 'weather', window: { w: number; h: number } = { w: 378, h: 598 }) {
  h.server.publish('media', { session: { appName: 'Spotify', title: 'Song', artist: 'Artist', album: 'Album', status: 'playing', canPlayPause: true, canNext: true, canPrevious: true } });
  if (tab === 'media') h.seed(stateWith([SEATTLE], { units: 'metric', lastTab: 'media' }));
  const view = render(IslandPanelSurface);
  await waitFor(() => expect(h.events.listenerCount('island-panel:open')).toBe(1));
  await h.events.emit('island-panel:open');
  expect(ro.observed(), 'the panel root (#island-panel) must be observed with a ResizeObserver').toBeGreaterThan(0);
  ro.fire(window.w, window.h);
  await screen.findByRole('button', { name: gripName });
  return view;
}

/** A pointer event with SCREEN coordinates (client coordinates stay 0: they would lie while the window resizes). */
function pointer(type: string, target: Element, screenX: number, screenY: number, init: Record<string, unknown> = {}) {
  const event = new MouseEvent(type, { bubbles: true, cancelable: true, button: 0, buttons: type === 'pointerup' ? 0 : 1, screenX, screenY, clientX: 0, clientY: 0, ...init });
  Object.defineProperty(event, 'pointerId', { value: 7 });
  Object.defineProperty(event, 'isPrimary', { value: true });
  Object.defineProperty(event, 'pointerType', { value: 'mouse' });
  target.dispatchEvent(event);
}

describe('grip', () => {
  it('is a button named with the current window size and the keyboard help, on the Weather tab', async () => {
    await open('weather');
    expect(grip().tagName.toLowerCase()).toBe('button');
    expect(gripLabel()).toBe('Resize panel, 380 by 600. Arrow keys resize, Shift for larger steps, Home resets.');
  });

  it('is on the Media tab too', async () => {
    await open('media');
    expect(gripLabel()).toBe('Resize panel, 380 by 600. Arrow keys resize, Shift for larger steps, Home resets.');
  });

  it('follows a size reported by Rust (for example a shrink to fit a short work area)', async () => {
    await open();
    ro.fireWindow(500, 700);
    await waitFor(() => expect(gripLabel()).toMatch(/^Resize panel, 500 by 700\./));
    await fireEvent.keyDown(grip(), { key: 'ArrowRight' });
    await waitFor(() => expect(live().at(-1)).toEqual({ width: 520, height: 700, commit: false }));
  });

  it('sends nothing on its own: no resize request just from opening and measuring', async () => {
    await open();
    ro.fireWindow(560, 760);
    await settle(500);
    expect(requests).toEqual([]);
  });

  it('observes the panel root and releases the observer on unmount', async () => {
    const view = await open();
    expect(ro.observed()).toBeGreaterThan(0);
    view.unmount();
    expect(ro.observed()).toBe(0);
  });
});

describe('keyboard', () => {
  it('Arrow keys step the window by 20 px: right/left width, down/up height, live (commit:false) first', async () => {
    await open();
    ro.fireWindow(500, 700);
    grip().focus();
    await fireEvent.keyDown(grip(), { key: 'ArrowRight' });
    await waitFor(() => expect(requests.at(-1)).toEqual({ width: 520, height: 700, commit: false }));
    await fireEvent.keyDown(grip(), { key: 'ArrowDown' });
    await waitFor(() => expect(requests.at(-1)).toEqual({ width: 520, height: 720, commit: false }));
    await fireEvent.keyDown(grip(), { key: 'ArrowLeft' });
    await waitFor(() => expect(requests.at(-1)).toEqual({ width: 500, height: 720, commit: false }));
    await fireEvent.keyDown(grip(), { key: 'ArrowUp' });
    await waitFor(() => expect(requests.at(-1)).toEqual({ width: 500, height: 700, commit: false }));
    expect(commits()).toEqual([]);
  });

  it('Shift steps by 100', async () => {
    await open();
    ro.fireWindow(500, 700);
    await fireEvent.keyDown(grip(), { key: 'ArrowRight', shiftKey: true });
    await waitFor(() => expect(requests.at(-1)).toEqual({ width: 600, height: 700, commit: false }));
    await fireEvent.keyDown(grip(), { key: 'ArrowDown', shiftKey: true });
    await waitFor(() => expect(requests.at(-1)).toEqual({ width: 600, height: 800, commit: false }));
  });

  it('a burst of steps ends in ONE trailing commit with the final size, about 400 ms after the last key', async () => {
    await open();
    for (const key of ['ArrowRight', 'ArrowRight', 'ArrowDown']) await fireEvent.keyDown(grip(), { key });
    await waitFor(() => expect(live().at(-1)).toEqual({ width: 420, height: 620, commit: false }));
    expect(commits(), 'nothing is saved while the user is still stepping').toEqual([]);
    await waitFor(() => expect(commits()).toHaveLength(1));
    expect(commits()[0]).toEqual({ width: 420, height: 620, commit: true });
    await settle(600);
    expect(commits()).toHaveLength(1);
  });

  it('every step restarts the trailing commit timer', async () => {
    await open();
    await fireEvent.keyDown(grip(), { key: 'ArrowRight' });
    await settle(250);
    await fireEvent.keyDown(grip(), { key: 'ArrowRight' });
    await settle(250);
    expect(commits(), '500 ms after the first key but only 250 ms after the last').toEqual([]);
    await waitFor(() => expect(commits()).toHaveLength(1));
    expect(commits()[0]).toEqual({ width: 420, height: 600, commit: true });
  });

  it('End jumps to 760x900', async () => {
    await open();
    await fireEvent.keyDown(grip(), { key: 'End' });
    await waitFor(() => expect(requests.at(-1)).toMatchObject({ width: 760, height: 900 }));
    await waitFor(() => expect(commits().at(-1)).toEqual({ width: 760, height: 900, commit: true }));
  });

  it('Home resets to 380x600 with an immediate commit and cancels a pending trailing commit of the earlier size', async () => {
    await open();
    await fireEvent.keyDown(grip(), { key: 'End' });
    await waitFor(() => expect(requests.length).toBeGreaterThan(0));
    ro.fireWindow(760, 900);
    await fireEvent.keyDown(grip(), { key: 'Home' });
    await waitFor(() => expect(commits().at(-1)).toEqual({ width: 380, height: 600, commit: true }));
    await settle(600);
    expect(commits().filter((request) => request.width === 760), 'the stale End commit never lands').toEqual([]);
    expect(commits().at(-1)).toEqual({ width: 380, height: 600, commit: true });
  });

  it('keys at the limits send nothing (no change, no request, no commit)', async () => {
    await open();
    await fireEvent.keyDown(grip(), { key: 'ArrowLeft' });
    await fireEvent.keyDown(grip(), { key: 'ArrowUp', shiftKey: true });
    await fireEvent.keyDown(grip(), { key: 'Home' });
    await settle(600);
    expect(requests).toEqual([]);
  });

  it('a double-click on the grip resets to 380x600 with an immediate commit', async () => {
    await open();
    ro.fireWindow(600, 760);
    await fireEvent.dblClick(grip());
    await waitFor(() => expect(commits().at(-1)).toEqual({ width: 380, height: 600, commit: true }));
  });

  it('closing the panel flushes the pending commit at once', async () => {
    await open();
    await fireEvent.keyDown(grip(), { key: 'ArrowRight' });
    await waitFor(() => expect(live()).toHaveLength(1));
    await h.events.emit('island-panel:closed');
    await settle(20);
    expect(commits()).toEqual([{ width: 400, height: 600, commit: true }]);
    await settle(600);
    expect(commits(), 'and only once').toHaveLength(1);
  });

  it('handled keys stop propagating (the carousel and city keys must not also react); other keys keep bubbling', async () => {
    await open();
    const seen: string[] = [];
    const spy = (event: KeyboardEvent) => { seen.push(event.key); };
    window.addEventListener('keydown', spy);
    try {
      for (const key of ['ArrowRight', 'ArrowLeft', 'ArrowDown', 'ArrowUp', 'Home', 'End']) await fireEvent.keyDown(grip(), { key });
      expect(seen).toEqual([]);
      for (const key of ['[', ']', '1', '2', 'Tab']) await fireEvent.keyDown(grip(), { key });
      expect(seen).toEqual(['[', ']', '1', '2', 'Tab']);
    } finally { window.removeEventListener('keydown', spy); }
  });

  it('arrow keys on the grip do not switch the carousel tab', async () => {
    await open('weather');
    await fireEvent.keyDown(grip(), { key: 'ArrowRight' });
    await fireEvent.keyDown(grip(), { key: 'ArrowLeft' });
    await fireEvent.keyDown(grip(), { key: 'Home' });
    expect(screen.getByRole('tab', { name: /^Weather/, selected: true })).toBeTruthy();
  });

  it('updates the label, the size tag and the live announcement with the requested size', async () => {
    await open();
    await fireEvent.keyDown(grip(), { key: 'ArrowRight' });
    await waitFor(() => expect(gripLabel()).toMatch(/^Resize panel, 400 by 600\./));
    expect(screen.getByTestId('island-size-tag').textContent).toMatch(/400\s*[×x]\s*600/);
    const announcements = [...panel().querySelectorAll('[aria-live="polite"]')].map((node) => node.textContent ?? '');
    expect(announcements.join(' ')).toContain('400 by 600');
  });
});

describe('pointer drag', () => {
  it('resizes live from SCREEN deltas: width + 2*dx (centred), height + dy', async () => {
    await open();
    pointer('pointerdown', grip(), 600, 400);
    pointer('pointermove', grip(), 610, 420);
    await waitFor(() => expect(requests.at(-1)).toEqual({ width: 400, height: 620, commit: false }));
    pointer('pointermove', grip(), 630, 450);
    await waitFor(() => expect(requests.at(-1)).toEqual({ width: 440, height: 650, commit: false }));
    expect(commits()).toEqual([]);
    await waitFor(() => expect(gripLabel()).toMatch(/^Resize panel, 440 by 650\./));
    pointer('pointerup', grip(), 630, 450);
  });

  it('pointer up commits the final size exactly once', async () => {
    await open();
    pointer('pointerdown', grip(), 600, 400);
    pointer('pointermove', grip(), 620, 440);
    await waitFor(() => expect(requests.at(-1)).toEqual({ width: 420, height: 640, commit: false }));
    pointer('pointerup', grip(), 620, 440);
    await waitFor(() => expect(commits()).toHaveLength(1));
    expect(commits()[0]).toEqual({ width: 420, height: 640, commit: true });
    await settle(500);
    expect(commits(), 'no trailing duplicate').toHaveLength(1);
  });

  it('clamps at 760x900 and at 380x600', async () => {
    await open();
    pointer('pointerdown', grip(), 600, 400);
    pointer('pointermove', grip(), 5000, 5000);
    await waitFor(() => expect(requests.at(-1)).toEqual({ width: 760, height: 900, commit: false }));
    pointer('pointermove', grip(), -5000, -5000);
    await waitFor(() => expect(requests.at(-1)).toEqual({ width: 380, height: 600, commit: false }));
    for (const request of requests) {
      expect(request.width).toBeGreaterThanOrEqual(380);
      expect(request.width).toBeLessThanOrEqual(760);
      expect(request.height).toBeGreaterThanOrEqual(600);
      expect(request.height).toBeLessThanOrEqual(900);
    }
    pointer('pointerup', grip(), -5000, -5000);
    await settle(100);
    expect(commits().every((request) => request.width === 380 && request.height === 600)).toBe(true);
  });

  it('a drag that never changes the size sends nothing, not even a commit', async () => {
    await open();
    pointer('pointerdown', grip(), 600, 400);
    pointer('pointermove', grip(), 540, 340);
    pointer('pointerup', grip(), 540, 340);
    await settle(200);
    expect(requests).toEqual([]);
  });

  it('a click without movement sends nothing', async () => {
    await open();
    pointer('pointerdown', grip(), 600, 400);
    pointer('pointerup', grip(), 600, 400);
    await settle(200);
    expect(requests).toEqual([]);
  });

  it('a cancelled pointer commits the size the user last saw', async () => {
    await open();
    pointer('pointerdown', grip(), 600, 400);
    pointer('pointermove', grip(), 620, 420);
    await waitFor(() => expect(requests.at(-1)).toEqual({ width: 420, height: 620, commit: false }));
    pointer('pointercancel', grip(), 620, 420);
    await waitFor(() => expect(commits()).toHaveLength(1));
    expect(commits()[0]).toEqual({ width: 420, height: 620, commit: true });
  });

  it('ignores a secondary button', async () => {
    await open();
    pointer('pointerdown', grip(), 600, 400, { button: 2, buttons: 2 });
    pointer('pointermove', grip(), 700, 500);
    await settle(150);
    expect(requests).toEqual([]);
  });

  it('keeps one request in flight and sends only the latest size when it returns', async () => {
    let release: (() => void) | null = null;
    gate = () => new Promise<void>((resolve) => { release = resolve; });
    await open();
    pointer('pointerdown', grip(), 600, 400);
    pointer('pointermove', grip(), 610, 410);
    await waitFor(() => expect(requests).toHaveLength(1));
    pointer('pointermove', grip(), 620, 430);
    pointer('pointermove', grip(), 640, 460);
    pointer('pointermove', grip(), 650, 470);
    await settle(150);
    expect(requests, 'still waiting for the first answer').toHaveLength(1);
    gate = null;
    release!();
    await waitFor(() => expect(requests).toHaveLength(2));
    expect(requests[1]).toEqual({ width: 480, height: 670, commit: false });
    await settle(100);
    expect(requests, 'the skipped sizes are never sent').toHaveLength(2);
    pointer('pointerup', grip(), 650, 470);
    await waitFor(() => expect(commits()).toHaveLength(1));
    expect(commits()[0]).toEqual({ width: 480, height: 670, commit: true });
  });

  it('survives a rejected resize request (the grip keeps working)', async () => {
    gate = () => Promise.reject(Object.assign(new Error('no panel'), { code: 'invalid' }));
    await open();
    pointer('pointerdown', grip(), 600, 400);
    pointer('pointermove', grip(), 620, 420);
    await waitFor(() => expect(requests).toHaveLength(1));
    gate = null;
    pointer('pointermove', grip(), 640, 440);
    await waitFor(() => expect(requests.at(-1)).toEqual({ width: 460, height: 640, commit: false }));
    pointer('pointerup', grip(), 640, 440);
    await waitFor(() => expect(commits()).toHaveLength(1));
  });
});

describe('measured size during a request', () => {
  it('a size reported while a request is in flight shows in the grip label once the request settles', async () => {
    let release: (() => void) | null = null;
    gate = () => new Promise<void>((resolve) => { release = resolve; });
    await open();
    await fireEvent.keyDown(grip(), { key: 'ArrowRight' });
    await waitFor(() => expect(requests).toHaveLength(1));
    ro.fireWindow(520, 700);
    gate = null;
    release!();
    await waitFor(() => expect(gripLabel()).toMatch(/^Resize panel, 520 by 700\./));
    await settle(100);
    expect(gripLabel()).toMatch(/^Resize panel, 520 by 700\./);
    await fireEvent.keyDown(grip(), { key: 'ArrowRight' });
    await waitFor(() => expect(requests.at(-1)).toEqual({ width: 540, height: 700, commit: false }));
  });
});

describe('size source', () => {
  it('uses the observed content box (window minus the 2px border): 518x698 content is medium, 678x598 is wide', async () => {
    await open('weather', { w: 378, h: 598 });
    expect(panel().getAttribute('data-panel-tier')).toBe('compact');
    ro.fire(518, 698);
    await waitFor(() => expect(panel().getAttribute('data-panel-tier')).toBe('medium'));
    ro.fire(678, 598);
    await waitFor(() => expect(panel().getAttribute('data-panel-tier')).toBe('wide'));
    ro.fire(517, 898);
    await waitFor(() => expect(panel().getAttribute('data-panel-tier')).toBe('compact'));
  });

  it('without a measurement it falls back to window.innerWidth/innerHeight (jsdom has no layout)', async () => {
    setWindowSize(600, 720);
    h.server.publish('media', { session: null });
    render(IslandPanelSurface);
    await waitFor(() => expect(h.events.listenerCount('island-panel:open')).toBe(1));
    await h.events.emit('island-panel:open');
    await waitFor(() => expect(panel().getAttribute('data-panel-tier')).toBe('medium'));
  });

  it('and to 378x598 (compact) when the window reports nothing usable', async () => {
    setWindowSize(0, 0);
    render(IslandPanelSurface);
    await waitFor(() => expect(h.events.listenerCount('island-panel:open')).toBe(1));
    await h.events.emit('island-panel:open');
    await waitFor(() => expect(panel().getAttribute('data-panel-tier')).toBe('compact'));
  });
});

describe('resizeIslandPanel (src/lib/islandPanel.ts)', () => {
  it('invokes resize_island_panel with the request object, camelCase keys, and nothing else', async () => {
    await resizeIslandPanel({ width: 500, height: 700, commit: false });
    await resizeIslandPanel({ width: 380, height: 600, commit: true });
    expect(requests).toEqual([{ width: 500, height: 700, commit: false }, { width: 380, height: 600, commit: true }]);
    const calls = tauriMocks().invoke.mock.calls.filter(([command]) => command === 'resize_island_panel');
    for (const [, args] of calls) expect(Object.keys(args as object)).toEqual(['request']);
  });

  it('lets a rejection from Rust reach the caller', async () => {
    gate = () => Promise.reject(Object.assign(new Error('out of range'), { code: 'invalid' }));
    await expect(resizeIslandPanel({ width: 1, height: 1, commit: false })).rejects.toMatchObject({ code: 'invalid' });
  });
});

