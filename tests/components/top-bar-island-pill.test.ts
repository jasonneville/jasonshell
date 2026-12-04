import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import TopBar from '../../src/components/TopBar.svelte';
import { installTopBarEnv, type TopBarEnv } from '../support/topBarHarness';

// Island pill (replaces the PRD-33 "Now playing" widget and the PRD-34 CPU/memory chips in the top bar).
// Contract (src/components/TopBarIslandPill.svelte, rendered by TopBar.svelte):
//  * ONE `<button>` absolutely centered in the bar, outside `[data-top-bar-control]` and the flex-end row, with
//    aria-haspopup="dialog", aria-controls="island-panel", aria-expanded = open state, accessible name from
//    islandAriaLabel ("Now playing: Song by Artist. CPU 12%, memory 63%" | "Nothing playing. ...").
//  * `data-state` = idle | playing | paused (islandPillState); `data-alert` = cpu | memory | both when a value is >= 85
//    (attribute absent otherwise). No digits in the visible text (the numbers live in the name and the panel).
//  * data: the bar's `media` and `system-status` feed subscriptions, held while the `mediaWidget` preference is on.
//  * click -> `show_island_panel { request: { anchorLeft, anchorWidth, toggle: true } }` with the pill's rect; click while
//    open -> `hide_island_panel`; the `island-panel:closed` event collapses it without another hide.
//  * middle click (`auxclick`, button 1) -> `media_control { action: 'playPause' }` only when the session canPlayPause.
//  * the media group and the CPU / memory chips are gone from the bar; disk / network / battery stay.
vi.mock('@tauri-apps/api/event', async () => (await import('../support/topBarHarness')).eventMockFactory());
vi.mock('@tauri-apps/api/window', async () => (await import('../support/topBarHarness')).windowMockFactory());
vi.mock('@tauri-apps/api/webviewWindow', async () => (await import('../support/topBarHarness')).webviewMockFactory());

const session = (over: Record<string, unknown> = {}) => ({
  appName: 'Spotify', title: 'Song', artist: 'Artist', album: 'Album', status: 'playing',
  canPlayPause: true, canNext: true, canPrevious: true, ...over
});
const media = (over: Record<string, unknown> | null = {}) => ({ session: over === null ? null : session(over) });
const status = (over: Record<string, unknown> = {}) => ({
  battery: { percent: 80, charging: false, onAc: false, saver: false, minutesRemaining: null },
  network: { state: 'connected', kind: 'wifi' },
  cpuPercent: 12,
  memoryPercent: 63,
  disk: { root: 'C:\\', freePercent: 41, freeBytes: 128849018880 },
  ...over
});
const PILL_RECT = { left: 412, width: 72 };

let env: TopBarEnv;
let restoreRect: () => void;
beforeEach(() => {
  env = installTopBarEnv();
  const original = Element.prototype.getBoundingClientRect;
  Element.prototype.getBoundingClientRect = function (this: Element) {
    if (this.getAttribute('aria-controls') === 'island-panel' || this.classList.contains('top-bar-island-capsule')) {
      return { x: PILL_RECT.left, y: 4, left: PILL_RECT.left, top: 4, right: PILL_RECT.left + PILL_RECT.width, bottom: 28, width: PILL_RECT.width, height: 24, toJSON: () => ({}) } as DOMRect;
    }
    return original.call(this);
  };
  restoreRect = () => { Element.prototype.getBoundingClientRect = original; };
});
afterEach(() => { restoreRect(); vi.restoreAllMocks(); });

const NO_FRAME = Symbol('no frame');
async function mount(opts: { media?: unknown; status?: unknown; preference?: boolean; widgets?: Record<string, boolean> } = {}) {
  const { media: mediaPayload = media(), status: statusPayload = status(), preference, widgets } = opts;
  if (preference !== undefined) env.uiState.seed('preferences', { mediaWidget: preference });
  if (widgets) env.uiState.seed('preferences', { ...(preference !== undefined ? { mediaWidget: preference } : {}), topBarWidgets: widgets });
  if (mediaPayload !== NO_FRAME) env.feed.publish('media', mediaPayload);
  if (statusPayload !== NO_FRAME) env.feed.publish('system-status', statusPayload);
  render(TopBar);
  await waitFor(() => expect(env.feed.subscribers('stack-pins').map((sub) => sub.label)).toEqual(['top-bar']));
  await waitFor(() => expect(env.feed.ackCalls.some((ack) => ack.topic === 'settings')).toBe(true));
  await new Promise((resolve) => setTimeout(resolve, 40));
}
const pill = () => screen.queryByRole('button', { name: /^(Now playing|Nothing playing)/ }) as HTMLButtonElement | null;
const mediaSubs = () => env.feed.subscribers('media').map((sub) => sub.label);
const statusSubs = () => env.feed.subscribers('system-status').map((sub) => sub.label);
const settle = (ms = 40) => new Promise((resolve) => setTimeout(resolve, ms));
const count = (command: string) => env.ipc.callsOf(command as never).length;
const mediaCalls = () => env.ipc.argsOf('media_control' as never);
const ALL_ON = { battery: true, network: true, cpu: true, memory: true, disk: true };
const ALL_OFF = { battery: false, network: false, cpu: false, memory: false, disk: false };

describe('structure and accessibility', () => {
  it('renders one centered popup button, outside the reorderable controls and the status group', async () => {
    await mount();
    await waitFor(() => expect(pill()).toBeTruthy());
    const target = pill()!;
    expect(target.tagName).toBe('BUTTON');
    expect(target.getAttribute('aria-haspopup')).toBe('dialog');
    expect(target.getAttribute('aria-controls')).toBe('island-panel');
    expect(target.getAttribute('aria-expanded')).toBe('false');
    expect(target.closest('[data-top-bar-control]')).toBeNull();
    expect(target.querySelector('[data-top-bar-control]')).toBeNull();
    expect(document.querySelectorAll('[aria-controls="island-panel"]')).toHaveLength(1);
    const statusGroup = screen.queryByRole('group', { name: 'System status' });
    if (statusGroup) expect(statusGroup.contains(target)).toBe(false);
    for (const control of Array.from(document.querySelectorAll('[data-top-bar-control]'))) {
      expect(control.contains(target)).toBe(false);
    }
  });

  it('is named from the track and both metrics', async () => {
    await mount();
    await waitFor(() => expect(pill()).toBeTruthy());
    expect(pill()!.getAttribute('aria-label') ?? pill()!.textContent).toBe('Now playing: Song by Artist. CPU 12%, memory 63%');
  });

  it('says Nothing playing for an empty session and still reports the metrics', async () => {
    await mount({ media: media(null) });
    await waitFor(() => expect(pill()).toBeTruthy());
    expect(pill()!.getAttribute('aria-label')).toBe('Nothing playing. CPU 12%, memory 63%');
    expect(pill()!.getAttribute('data-state')).toBe('idle');
  });

  it('shows no digits in its visible text and never renders NaN/undefined', async () => {
    await mount();
    await waitFor(() => expect(pill()).toBeTruthy());
    const visible = (pill()!.textContent ?? '').replace(/\s+/g, '');
    expect(visible).not.toMatch(/\d/);
    expect(visible).not.toMatch(/NaN|undefined|null/);
    expect(pill()!.getAttribute('aria-label')).not.toMatch(/NaN|undefined|null/);
  });

  it('is keyboard reachable and a native, enabled button', async () => {
    await mount();
    await waitFor(() => expect(pill()).toBeTruthy());
    pill()!.focus();
    expect(document.activeElement).toBe(pill());
    expect(pill()!.disabled).toBe(false);
    expect(pill()!.tabIndex).toBeGreaterThanOrEqual(0);
  });

  it('has no markup injection from hostile track text', async () => {
    const hostile = '<img src=x onerror=alert(1)>' + 'x'.repeat(400);
    await mount({ media: media({ title: hostile, artist: '' }) });
    await waitFor(() => expect(pill()).toBeTruthy());
    expect(pill()!.querySelector('img')).toBeNull();
    expect(document.querySelector('img[src="x"]')).toBeNull();
  });
});

describe('resting states and alert', () => {
  it('data-state follows the media frame: playing, paused, idle, and back', async () => {
    await mount();
    await waitFor(() => expect(pill()?.getAttribute('data-state')).toBe('playing'));
    env.feed.publish('media', media({ status: 'paused' }));
    await waitFor(() => expect(pill()?.getAttribute('data-state')).toBe('paused'));
    env.feed.publish('media', media(null));
    await waitFor(() => expect(pill()?.getAttribute('data-state')).toBe('idle'));
    env.feed.publish('media', media({ title: 'Back' }));
    await waitFor(() => expect(pill()?.getAttribute('data-state')).toBe('playing'));
    expect(pill()!.getAttribute('aria-label')).toMatch(/^Now playing: Back by Artist/);
  });

  it('is an idle dot before any media frame arrives and keeps the metrics in its name', async () => {
    await mount({ media: NO_FRAME });
    await waitFor(() => expect(pill()).toBeTruthy());
    expect(pill()!.getAttribute('data-state')).toBe('idle');
  });

  it('has no data-alert below 85 percent', async () => {
    await mount({ status: status({ cpuPercent: 84, memoryPercent: 84 }) });
    await waitFor(() => expect(pill()).toBeTruthy());
    expect(pill()!.hasAttribute('data-alert')).toBe(false);
  });

  it.each([
    ['cpu', { cpuPercent: 85, memoryPercent: 84 }],
    ['memory', { cpuPercent: 84, memoryPercent: 85 }],
    ['both', { cpuPercent: 85, memoryPercent: 99 }]
  ])('data-alert is %s at the 85 percent boundary', async (expected, over) => {
    await mount({ status: status(over) });
    await waitFor(() => expect(pill()?.getAttribute('data-alert')).toBe(expected));
  });

  it('the alert follows new frames and clears again', async () => {
    await mount();
    await waitFor(() => expect(pill()).toBeTruthy());
    env.feed.publish('system-status', status({ cpuPercent: 91 }));
    await waitFor(() => expect(pill()!.getAttribute('data-alert')).toBe('cpu'));
    env.feed.publish('system-status', status({ cpuPercent: 40 }));
    await waitFor(() => expect(pill()!.hasAttribute('data-alert')).toBe(false));
  });

  it('a null metric (first CPU sample) neither alerts nor breaks the name', async () => {
    await mount({ status: status({ cpuPercent: null, memoryPercent: 70 }) });
    await waitFor(() => expect(pill()).toBeTruthy());
    expect(pill()!.hasAttribute('data-alert')).toBe(false);
    expect(pill()!.getAttribute('aria-label')).not.toMatch(/NaN|undefined|null|CPU/);
  });

  it('malformed frames never throw or alert; a feed error leaves an idle pill and the bar alive', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    await mount();
    await waitFor(() => expect(pill()?.getAttribute('data-state')).toBe('playing'));
    env.feed.publish('media', { session: { title: 5, status: 'buffering' } });
    env.feed.publish('system-status', { cpuPercent: 'lots', memoryPercent: 500 });
    await settle(80);
    expect(pill()?.getAttribute('data-state') ?? 'idle').toBe('idle');
    expect(pill()?.hasAttribute('data-alert') ?? false).toBe(false);
    env.feed.fail('media', 'failed');
    await settle(40);
    expect(screen.getByRole('button', { name: /^Open calendar/ })).toBeTruthy();
    env.feed.fail('media', null);
    env.feed.publish('media', media({ title: 'Recovered' }));
    await waitFor(() => expect(pill()?.getAttribute('data-state')).toBe('playing'));
  });
});

describe('opening and closing the panel', () => {
  it('click shows the panel with the pill rect and toggle, and marks the pill expanded', async () => {
    await mount();
    await waitFor(() => expect(pill()).toBeTruthy());
    env.ipc.reset();
    await fireEvent.click(pill()!);
    await waitFor(() => expect(count('show_island_panel')).toBe(1));
    const { request } = env.ipc.argsOf('show_island_panel' as never)[0] as { request: { anchorLeft: number; anchorWidth: number; toggle: boolean } };
    expect(request).toEqual({ anchorLeft: PILL_RECT.left, anchorWidth: PILL_RECT.width, toggle: true });
    await waitFor(() => expect(pill()!.getAttribute('aria-expanded')).toBe('true'));
    expect(count('hide_island_panel')).toBe(0);
  });

  it('click while open hides the panel instead of showing it again', async () => {
    await mount();
    await waitFor(() => expect(pill()).toBeTruthy());
    env.ipc.reset();
    await fireEvent.click(pill()!);
    await waitFor(() => expect(pill()!.getAttribute('aria-expanded')).toBe('true'));
    await fireEvent.click(pill()!);
    await waitFor(() => expect(count('hide_island_panel')).toBe(1));
    expect(count('show_island_panel')).toBe(1);
  });

  it('the native closed event collapses the pill without another hide, and the next click shows again', async () => {
    await mount();
    await waitFor(() => expect(pill()).toBeTruthy());
    env.ipc.reset();
    await fireEvent.click(pill()!);
    await waitFor(() => expect(pill()!.getAttribute('aria-expanded')).toBe('true'));
    await env.events.emit('island-panel:closed');
    await waitFor(() => expect(pill()!.getAttribute('aria-expanded')).toBe('false'));
    expect(count('hide_island_panel')).toBe(0);
    await fireEvent.click(pill()!);
    await waitFor(() => expect(count('show_island_panel')).toBe(2));
    expect(count('hide_island_panel')).toBe(0);
  });

  it('a failing show is logged, the pill is not left expanded and still works', async () => {
    const error = vi.spyOn(console, 'error').mockImplementation(() => {});
    await mount();
    await waitFor(() => expect(pill()).toBeTruthy());
    env.ipc.on('show_island_panel' as never, (() => Promise.reject({ code: 'failed', message: 'no window' })) as never);
    await fireEvent.click(pill()!);
    await waitFor(() => expect(error).toHaveBeenCalled());
    await waitFor(() => expect(pill()!.getAttribute('aria-expanded')).toBe('false'));
    env.ipc.on('show_island_panel' as never, (() => undefined) as never);
    env.ipc.reset();
    await fireEvent.click(pill()!);
    await waitFor(() => expect(count('show_island_panel')).toBe(1));
  });

  it('opens from the keyboard like any other button', async () => {
    await mount();
    await waitFor(() => expect(pill()).toBeTruthy());
    env.ipc.reset();
    pill()!.focus();
    await fireEvent.click(pill()!, { detail: 0 });
    await waitFor(() => expect(count('show_island_panel')).toBe(1));
  });
});

describe('middle click', () => {
  const middle = (target: Element) => fireEvent(target, new MouseEvent('auxclick', { bubbles: true, cancelable: true, button: 1 }));

  it('sends playPause when the session can play or pause, and never opens the panel', async () => {
    await mount();
    await waitFor(() => expect(pill()).toBeTruthy());
    env.ipc.reset();
    await middle(pill()!);
    await waitFor(() => expect(mediaCalls()).toEqual([{ action: 'playPause' }]));
    expect(count('show_island_panel')).toBe(0);
  });

  it('does nothing when the session cannot play or pause', async () => {
    await mount({ media: media({ canPlayPause: false }) });
    await waitFor(() => expect(pill()).toBeTruthy());
    env.ipc.reset();
    await middle(pill()!);
    await settle();
    expect(mediaCalls()).toEqual([]);
    expect(count('show_island_panel')).toBe(0);
  });

  it('does nothing when nothing is playing', async () => {
    await mount({ media: media(null) });
    await waitFor(() => expect(pill()).toBeTruthy());
    env.ipc.reset();
    await middle(pill()!);
    await settle();
    expect(mediaCalls()).toEqual([]);
  });

  it('ignores other auxiliary buttons', async () => {
    await mount();
    await waitFor(() => expect(pill()).toBeTruthy());
    env.ipc.reset();
    await fireEvent(pill()!, new MouseEvent('auxclick', { bubbles: true, cancelable: true, button: 2 }));
    await settle();
    expect(mediaCalls()).toEqual([]);
  });

  it('a failing media_control is caught and logged; the pill keeps working', async () => {
    const error = vi.spyOn(console, 'error').mockImplementation(() => {});
    await mount();
    await waitFor(() => expect(pill()).toBeTruthy());
    env.ipc.on('media_control' as never, (() => Promise.reject({ code: 'unavailable', message: 'no session' })) as never);
    await middle(pill()!);
    await waitFor(() => expect(error).toHaveBeenCalled());
    expect(pill()).toBeTruthy();
  });
});

describe('mediaWidget preference now toggles the island', () => {
  it('off: no pill and no media subscription at all', async () => {
    await mount({ preference: false });
    await settle(80);
    expect(pill()).toBeNull();
    expect(document.querySelector('[aria-controls="island-panel"]')).toBeNull();
    expect(mediaSubs()).toEqual([]);
    expect(env.feed.subscribeCalls.filter((call) => call.topic === 'media')).toEqual([]);
  });

  it('on (default): the pill holds the media and system-status subscriptions even with every status chip off', async () => {
    await mount({ widgets: ALL_OFF });
    await waitFor(() => expect(pill()).toBeTruthy());
    expect(mediaSubs()).toEqual(['top-bar']);
    expect(statusSubs()).toEqual(['top-bar']);
  });

  it('off with every chip off: no system-status subscription either (no polling cost)', async () => {
    await mount({ preference: false, widgets: ALL_OFF });
    await settle(80);
    expect(statusSubs()).toEqual([]);
    expect(mediaSubs()).toEqual([]);
  });

  it('toggling live subscribes and shows, then releases and hides', async () => {
    await mount({ preference: false });
    expect(mediaSubs()).toEqual([]);
    env.uiState.seed('preferences', { mediaWidget: true });
    await waitFor(() => expect(mediaSubs()).toEqual(['top-bar']));
    await waitFor(() => expect(pill()).toBeTruthy());
    env.uiState.seed('preferences', { mediaWidget: false });
    await waitFor(() => expect(mediaSubs()).toEqual([]));
    expect(pill()).toBeNull();
  });

  it('turning it off while the panel is open drops the expanded state with the pill', async () => {
    await mount();
    await waitFor(() => expect(pill()).toBeTruthy());
    await fireEvent.click(pill()!);
    await waitFor(() => expect(pill()!.getAttribute('aria-expanded')).toBe('true'));
    env.uiState.seed('preferences', { mediaWidget: false });
    await waitFor(() => expect(pill()).toBeNull());
    env.uiState.seed('preferences', { mediaWidget: true });
    await waitFor(() => expect(pill()).toBeTruthy());
    expect(pill()!.getAttribute('aria-expanded')).toBe('false');
  });

  it('a non-boolean saved value behaves as on', async () => {
    env.uiState.seed('preferences', { mediaWidget: 'false' });
    await mount();
    await waitFor(() => expect(pill()).toBeTruthy());
  });

  it('unmounting the bar releases the subscriptions', async () => {
    env.feed.publish('media', media());
    env.feed.publish('system-status', status());
    const view = render(TopBar);
    await waitFor(() => expect(mediaSubs()).toEqual(['top-bar']));
    view.unmount();
    await waitFor(() => expect(mediaSubs()).toEqual([]));
    await waitFor(() => expect(statusSubs()).toEqual([]));
  });
});

describe('what left the bar', () => {
  it('has no Now playing group, no transport buttons and no media text outside the pill', async () => {
    await mount();
    await waitFor(() => expect(pill()).toBeTruthy());
    expect(screen.queryByRole('group', { name: 'Now playing' })).toBeNull();
    // The pill's own Play/Pause button is the only transport control left in the bar (see 'play button' below).
    for (const name of ['Previous track', 'Next track']) {
      expect(screen.queryByRole('button', { name }), name).toBeNull();
    }
    expect(screen.queryAllByRole('button', { name: /^(Pause|Play)$/ }).every((button) => button.closest('.top-bar-island-capsule'))).toBe(true);
    expect(screen.queryByText('Song — Artist')).toBeNull();
  });

  it('renders no CPU or memory chip even with both flags on, while disk, network and battery still render', async () => {
    await mount({ widgets: ALL_ON });
    await waitFor(() => expect(pill()).toBeTruthy());
    await screen.findByRole('group', { name: 'System status' });
    expect(screen.queryByRole('button', { name: /^CPU usage/ })).toBeNull();
    expect(screen.queryByRole('button', { name: /^Memory usage/ })).toBeNull();
    expect(screen.queryByText(/^CPU \d+%/)).toBeNull();
    expect(screen.queryByText(/^RAM \d+%/)).toBeNull();
    expect(screen.getByLabelText(/^Battery \d+%/)).toBeTruthy();
    expect(screen.getByLabelText(/^Network /)).toBeTruthy();
    expect(screen.getByRole('button', { name: /^Disk C:/ })).toBeTruthy();
  });

  it('keeps the status group (disk, network, battery) between the controls and the clock, after nothing of the pill', async () => {
    await mount({ widgets: ALL_ON });
    const group = await screen.findByRole('group', { name: 'System status' });
    const clock = screen.getByRole('button', { name: /^Open calendar/ });
    expect(group.compareDocumentPosition(clock) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(group.contains(pill())).toBe(false);
  });

  it('the status group still hides when only the removed chips were enabled', async () => {
    await mount({ widgets: { ...ALL_OFF, cpu: true, memory: true } });
    await waitFor(() => expect(pill()).toBeTruthy());
    await settle(60);
    expect(screen.queryByRole('group', { name: 'System status' })).toBeNull();
  });
});

// Live waveform (island pill, `audio-peak` feed). Contract (src/components/TopBarIslandPill.svelte):
//  * the `audio-peak` feed (label `top-bar`) is held ONLY while data-state is `playing`, the pill is enabled and the user
//    has no `prefers-reduced-motion: reduce`; it is released on pause, idle, disable and unmount.
//  * `.top-bar-island-eq` holds exactly WAVEFORM_BARS (7..9) `<i>` bars (aria-hidden decoration; the accessible name never changes).
//  * `.top-bar-island-eq[data-waveform]` = `live` once a valid peak arrived and the feed has no error, `fallback` while
//    playing with feed error / invalid or missing payload (the old CSS keyframe animation runs, bars carry no inline
//    transform). The attribute is ABSENT when paused, idle or under reduced motion (static bars).
//  * live: each bar's inline style is `transform: scaleY(<0..1>)`, history newest on the RIGHT (last `<i>`), from
//    pushLevel(history, shapeLevel(peak)).
describe('live waveform from the audio-peak feed', () => {
  const peakSubs = () => env.feed.subscribers('audio-peak').map((sub) => sub.label);
  const eq = () => pill()?.querySelector('.top-bar-island-eq') as HTMLElement | null;
  const bars = () => Array.from(eq()?.querySelectorAll('i') ?? []) as HTMLElement[];
  const scaleOf = (bar: HTMLElement) => {
    const match = /scaleY\(\s*([0-9.eE+-]+)\s*\)/.exec(bar.style.transform);
    return match ? Number(match[1]) : null;
  };
  const scales = () => bars().map(scaleOf);
  const reduceMotion = () => {
    vi.stubGlobal('matchMedia', (media: string) => Object.assign(new EventTarget(), {
      matches: media.includes('prefers-reduced-motion'), media, onchange: null,
      addListener() {}, removeListener() {}, dispatchEvent: EventTarget.prototype.dispatchEvent
    }));
  };

  it('holds the feed only while playing and releases it on pause, idle and back', async () => {
    await mount();
    await waitFor(() => expect(pill()?.getAttribute('data-state')).toBe('playing'));
    await waitFor(() => expect(peakSubs()).toEqual(['top-bar']));
    env.feed.publish('media', media({ status: 'paused' }));
    await waitFor(() => expect(peakSubs()).toEqual([]));
    env.feed.publish('media', media({ title: 'Again' }));
    await waitFor(() => expect(peakSubs()).toEqual(['top-bar']));
    env.feed.publish('media', media(null));
    await waitFor(() => expect(peakSubs()).toEqual([]));
  });

  it('never starts the feed for a paused or idle pill', async () => {
    await mount({ media: media({ status: 'paused' }) });
    await waitFor(() => expect(pill()?.getAttribute('data-state')).toBe('paused'));
    await settle(80);
    expect(env.feed.subscribeCalls.filter((call) => call.topic === 'audio-peak')).toEqual([]);
    expect(eq()?.hasAttribute('data-waveform') ?? false).toBe(false);
  });

  it('releases the feed when the pill is disabled and when the bar unmounts', async () => {
    env.feed.publish('media', media());
    env.feed.publish('system-status', status());
    const view = render(TopBar);
    await waitFor(() => expect(peakSubs()).toEqual(['top-bar']));
    env.uiState.seed('preferences', { mediaWidget: false });
    await waitFor(() => expect(peakSubs()).toEqual([]));
    env.uiState.seed('preferences', { mediaWidget: true });
    await waitFor(() => expect(peakSubs()).toEqual(['top-bar']));
    view.unmount();
    await waitFor(() => expect(peakSubs()).toEqual([]));
  });

  it('is off entirely when the preference is off: no audio-peak subscribe call', async () => {
    await mount({ preference: false });
    await settle(80);
    expect(env.feed.subscribeCalls.filter((call) => call.topic === 'audio-peak')).toEqual([]);
  });

  it('under reduced motion the feed is never started and the bars stay static', async () => {
    reduceMotion();
    await mount();
    await waitFor(() => expect(pill()?.getAttribute('data-state')).toBe('playing'));
    await settle(80);
    expect(env.feed.subscribeCalls.filter((call) => call.topic === 'audio-peak')).toEqual([]);
    expect(eq()!.hasAttribute('data-waveform')).toBe(false);
    expect(bars().every((bar) => bar.style.transform === '')).toBe(true);
  });

  it('renders a bar per history slot, live, newest on the right', async () => {
    env.feed.publish('audio-peak', { peak: 0 });
    await mount();
    await waitFor(() => expect(eq()?.getAttribute('data-waveform')).toBe('live'));
    // WAVEFORM_BARS (7..9, pinned in island-waveform.test.ts); not imported here so this file still loads before waveform.ts exists.
    expect(bars().length).toBeGreaterThanOrEqual(7);
    expect(bars().length).toBeLessThanOrEqual(9);
    await waitFor(() => expect(scales().every((value) => value !== null)).toBe(true));
    env.feed.publish('audio-peak', { peak: 1 });
    await waitFor(() => expect(Math.max(...scales().map((value) => value!))).toBe(scaleOf(bars().at(-1)!)));
    const loud = scales();
    // newest on the right: the loud frame is strictly taller than every older (silent) slot
    expect(loud.slice(0, -1).every((value) => value! < loud.at(-1)!)).toBe(true);
    env.feed.publish('audio-peak', { peak: 0 });
    await waitFor(() => expect(scaleOf(bars().at(-1)!)!).toBeLessThan(loud.at(-1)!));
    const after = scales();
    // the loud bar scrolled one slot to the left and is still the tallest
    expect(after.at(-2)!).toBe(loud.at(-1)!);
    expect(after.at(-2)!).toBe(Math.max(...after.map((value) => value!)));
    for (const value of after) {
      expect(Number.isFinite(value!)).toBe(true);
      expect(value!).toBeGreaterThanOrEqual(0);
      expect(value!).toBeLessThanOrEqual(1);
    }
  });

  it('keeps the accessible name and aria-hidden decoration unchanged while live', async () => {
    env.feed.publish('audio-peak', { peak: 0.8 });
    await mount();
    await waitFor(() => expect(eq()?.getAttribute('data-waveform')).toBe('live'));
    expect(pill()!.getAttribute('aria-label')).toBe('Now playing: Song by Artist. CPU 12%, memory 63%');
    expect(eq()!.getAttribute('aria-hidden')).toBe('true');
    expect(within(pill()!).queryAllByRole('img')).toHaveLength(0);
  });

  it('falls back to the CSS animation when the peak feed errors, and recovers when it heals', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    env.feed.publish('audio-peak', { peak: 0.6 });
    await mount();
    await waitFor(() => expect(eq()?.getAttribute('data-waveform')).toBe('live'));
    env.feed.fail('audio-peak', 'failed');
    await waitFor(() => expect(eq()?.getAttribute('data-waveform')).toBe('fallback'));
    expect(bars().every((bar) => bar.style.transform === '')).toBe(true);
    expect(pill()!.getAttribute('data-state')).toBe('playing');
    expect(pill()!.getAttribute('aria-label')).toBe('Now playing: Song by Artist. CPU 12%, memory 63%');
    env.feed.fail('audio-peak', null);
    env.feed.publish('audio-peak', { peak: 0.7 });
    await waitFor(() => expect(eq()?.getAttribute('data-waveform')).toBe('live'));
  });

  it('uses the fallback before any valid frame and for malformed frames, never NaN styles', async () => {
    env.feed.publish('audio-peak', { peak: 'loud' });
    await mount();
    await waitFor(() => expect(eq()).toBeTruthy());
    expect(eq()!.getAttribute('data-waveform')).toBe('fallback');
    env.feed.publish('audio-peak', { peak: Number.NaN });
    await settle(60);
    expect(eq()!.getAttribute('data-waveform')).toBe('fallback');
    for (const bar of bars()) expect(bar.getAttribute('style') ?? '').not.toMatch(/NaN|undefined|null/);
  });

  it('returns to static bars on pause (attribute gone, no inline transform)', async () => {
    env.feed.publish('audio-peak', { peak: 0.9 });
    await mount();
    await waitFor(() => expect(eq()?.getAttribute('data-waveform')).toBe('live'));
    env.feed.publish('media', media({ status: 'paused' }));
    await waitFor(() => expect(pill()?.getAttribute('data-state')).toBe('paused'));
    expect(eq()!.hasAttribute('data-waveform')).toBe(false);
    expect(bars().every((bar) => bar.style.transform === '')).toBe(true);
  });
});

describe('waveform settles on a constant level', () => {
  const eq = () => pill()?.querySelector('.top-bar-island-eq') as HTMLElement | null;
  const bars = () => Array.from(eq()?.querySelectorAll('i') ?? []) as HTMLElement[];
  const scales = () => bars().map((bar) => Number(/scaleY\(\s*([0-9.eE+-]+)\s*\)/.exec(bar.style.transform)?.[1] ?? Number.NaN));
  const peakAcks = () => env.feed.ackCalls.filter((ack) => ack.topic === 'audio-peak').length;

  // The Rust source keeps notifying for a dozen polls after the level stops changing; each is a separate applied
  // snapshot with an equal payload and must still step the history, so loud-then-silent ends flat at the silence level.
  it('loud then silent: a run of identical silent snapshots scrolls every bar down to the silence level', async () => {
    env.feed.publish('audio-peak', { peak: 0 });
    await mount();
    await waitFor(() => expect(eq()?.getAttribute('data-waveform')).toBe('live'));
    await waitFor(() => expect(scales().every(Number.isFinite)).toBe(true));
    const silence = scales()[0]!;
    expect(scales().every((value) => value === silence)).toBe(true);
    const deliver = async (peak: number) => {
      const before = peakAcks();
      env.feed.publish('audio-peak', { peak });
      await waitFor(() => expect(peakAcks()).toBeGreaterThan(before));
    };
    await deliver(0.9);
    await deliver(0.9);
    await waitFor(() => expect(scales().at(-1)!).toBeGreaterThan(silence));
    await deliver(0);
    for (let i = 0; i < 12; i += 1) await deliver(0);
    await waitFor(() => expect(scales().every((value) => value === silence)).toBe(true));
    expect(bars().length).toBeGreaterThanOrEqual(7);
  });
});


// Pill structure (capsule + play/pause button). Contract (src/components/TopBarIslandPill.svelte):
//  * `.top-bar-island-capsule` (non-button wrapper) owns the centered capsule and the collision attach; inside it,
//    `button.top-bar-island-play` comes first, then the main `button.top-bar-island` (name, aria-*, data-* unchanged).
//  * `.top-bar-island-art` is gone. The play button exists only while playing/paused: aria-label "Pause" (playing) /
//    "Play" (paused), `disabled` when the session cannot play/pause, aria-hidden svg icon inside.
//  * click -> media_control { action: 'playPause' } exactly once; never show/hide_island_panel; aria-expanded stays.
//  * crowded: the whole capsule is hidden (`data-crowded` on the capsule and the main button).
describe('play/pause button and capsule', () => {
  const capsule = () => document.querySelector('.top-bar-island-capsule') as HTMLElement | null;
  const play = () => document.querySelector('button.top-bar-island-play') as HTMLButtonElement | null;

  it('wraps the play button and the main button in a non-button capsule, play first, with no art square', async () => {
    await mount();
    await waitFor(() => expect(pill()).toBeTruthy());
    expect(capsule()).toBeTruthy();
    expect(capsule()!.tagName).not.toBe('BUTTON');
    const buttons = Array.from(capsule()!.querySelectorAll(':scope > button'));
    expect(buttons).toEqual([play(), pill()]);
    expect(pill()!.closest('button.top-bar-island-play')).toBeNull();
    expect(document.querySelector('.top-bar-island-art')).toBeNull();
    expect(capsule()!.closest('[data-top-bar-control]')).toBeNull();
    expect(pill()!.getAttribute('aria-label')).toBe('Now playing: Song by Artist. CPU 12%, memory 63%');
  });

  it('is labelled Pause while playing and Play while paused, absent when idle, with an aria-hidden svg', async () => {
    await mount();
    await waitFor(() => expect(play()).toBeTruthy());
    expect(play()!.getAttribute('aria-label')).toBe('Pause');
    expect(screen.getByRole('button', { name: 'Pause' })).toBe(play());
    expect(play()!.querySelector('svg')?.getAttribute('aria-hidden')).toBe('true');
    expect(play()!.getAttribute('type')).toBe('button');
    env.feed.publish('media', media({ status: 'paused' }));
    await waitFor(() => expect(play()?.getAttribute('aria-label')).toBe('Play'));
    env.feed.publish('media', media(null));
    await waitFor(() => expect(pill()?.getAttribute('data-state')).toBe('idle'));
    expect(play()).toBeNull();
    expect(document.querySelector('.top-bar-island-art')).toBeNull();
  });

  it('is disabled when the session cannot play or pause', async () => {
    await mount({ media: media({ canPlayPause: false }) });
    await waitFor(() => expect(play()).toBeTruthy());
    expect(play()!.disabled).toBe(true);
    env.ipc.reset();
    await fireEvent.click(play()!);
    await settle();
    expect(mediaCalls()).toEqual([]);
  });

  it('click sends playPause exactly once and never opens or hides the panel', async () => {
    await mount();
    await waitFor(() => expect(play()).toBeTruthy());
    env.ipc.reset();
    await fireEvent.click(play()!);
    await waitFor(() => expect(mediaCalls()).toEqual([{ action: 'playPause' }]));
    await settle();
    expect(count('show_island_panel')).toBe(0);
    expect(count('hide_island_panel')).toBe(0);
    expect(pill()!.getAttribute('aria-expanded')).toBe('false');
  });

  it('clicking it while the panel is open neither closes nor re-shows the panel', async () => {
    await mount();
    await waitFor(() => expect(play()).toBeTruthy());
    await fireEvent.click(pill()!);
    await waitFor(() => expect(pill()!.getAttribute('aria-expanded')).toBe('true'));
    env.ipc.reset();
    await fireEvent.click(play()!);
    await waitFor(() => expect(mediaCalls()).toEqual([{ action: 'playPause' }]));
    await settle();
    expect(count('hide_island_panel')).toBe(0);
    expect(count('show_island_panel')).toBe(0);
    expect(pill()!.getAttribute('aria-expanded')).toBe('true');
  });

  it('a failing media_control is caught and logged; the pill keeps working', async () => {
    const error = vi.spyOn(console, 'error').mockImplementation(() => {});
    await mount();
    await waitFor(() => expect(play()).toBeTruthy());
    env.ipc.on('media_control' as never, (() => Promise.reject({ code: 'unavailable', message: 'no session' })) as never);
    await fireEvent.click(play()!);
    await waitFor(() => expect(error).toHaveBeenCalled());
    expect(pill()).toBeTruthy();
  });

  it('is keyboard reachable and removed with the pill when the preference is off', async () => {
    await mount();
    await waitFor(() => expect(play()).toBeTruthy());
    play()!.focus();
    expect(document.activeElement).toBe(play());
    env.uiState.seed('preferences', { mediaWidget: false });
    await waitFor(() => expect(capsule()).toBeNull());
    expect(play()).toBeNull();
  });
});

describe('capsule geometry and focus hand-off', () => {
  const play = () => document.querySelector('button.top-bar-island-play') as HTMLButtonElement | null;

  it('anchors the panel on the capsule rect, not the main button rect', async () => {
    const wrapped = Element.prototype.getBoundingClientRect;
    Element.prototype.getBoundingClientRect = function (this: Element) {
      if (this.classList.contains('top-bar-island-capsule')) {
        return { x: 400, y: 4, left: 400, top: 4, right: 490, bottom: 28, width: 90, height: 24, toJSON: () => ({}) } as DOMRect;
      }
      return wrapped.call(this);
    };
    try {
      await mount();
      await waitFor(() => expect(pill()).toBeTruthy());
      env.ipc.reset();
      await fireEvent.click(pill()!);
      await waitFor(() => expect(count('show_island_panel')).toBe(1));
      const { request } = env.ipc.argsOf('show_island_panel' as never)[0] as { request: { anchorLeft: number; anchorWidth: number; toggle: boolean } };
      expect(request).toEqual({ anchorLeft: 400, anchorWidth: 90, toggle: true });
      expect(request.anchorLeft).not.toBe(PILL_RECT.left);
    } finally {
      Element.prototype.getBoundingClientRect = wrapped;
    }
  });

  it('moves focus to the main button when the focused play button unmounts (session goes idle)', async () => {
    await mount();
    await waitFor(() => expect(play()).toBeTruthy());
    play()!.focus();
    expect(document.activeElement).toBe(play());
    env.feed.publish('media', media(null));
    await waitFor(() => expect(play()).toBeNull());
    expect(document.activeElement).toBe(pill());
  });

  it('leaves focus alone when something else had it as the play button unmounts', async () => {
    await mount();
    await waitFor(() => expect(play()).toBeTruthy());
    pill()!.focus();
    env.feed.publish('media', media(null));
    await waitFor(() => expect(play()).toBeNull());
    expect(document.activeElement).toBe(pill());
  });
});
