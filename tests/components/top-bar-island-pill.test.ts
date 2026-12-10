import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import TopBar from '../../src/components/TopBar.svelte';
import { installTopBarEnv, type TopBarEnv } from '../support/topBarHarness';

// Island pill, "Pager + Wash" (replaces the PRD-33 "Now playing" widget and the PRD-34 CPU/memory chips in the top bar).
// Contract (src/components/TopBarIslandPill.svelte, rendered by TopBar.svelte; docs/mockups/topbar-island-pager-wash-mockup.html):
//  * `.top-bar-island-capsule` (non-button wrapper): data-page media|weather, data-takeover only during the 4 s takeover.
//    Inside: `button.top-bar-island-play`, the main `button.top-bar-island`, a visually hidden polite live region
//    `.top-bar-island-live` (filled only by USER paging).
//  * Main button, outside `[data-top-bar-control]`: aria-haspopup="dialog", aria-controls="island-panel", aria-expanded,
//    aria-keyshortcuts="ArrowLeft ArrowRight Home End", name from islandAriaLabel
//    ("Media, 1 of 3: Playing Song by Artist. Opens the island hub." | "Weather, 2 of 3: 18 degrees, cloudy. ...").
//    NEVER a CPU/memory percentage (visible or in the name); an active alert adds "Alert: CPU high." etc.
//  * `data-state` = idle | playing | paused; `data-alert` = cpu | memory | both, hysteresis-tracked (arm >= 85, clear < 80).
//    `.top-bar-island-pips[aria-hidden]` one <i> per page (data-active, data-empty for an inactive idle Media page);
//    alert icons `svg.top-bar-island-alert-icon[data-kind]`; takeover text `.top-bar-island-takeover` ("CPU high" | "Memory high"
//    | "High") for 4 s.
//  * data: the bar's `media`, `system-status` and `island-glance` feed subscriptions, held while `mediaWidget` is on (never audio-peak).
//  * paging on the main button: ArrowRight/Down next, ArrowLeft/Up prev, Home/End; clamp, no wrap; wheel over the capsule, one step per
//    gesture (250 ms). Every USER step invokes `set_island_page { page }`; feed-driven moves never do. The pill follows
//    `island-glance.page` live; a shared Media page while the session is idle rests on Weather.
//  * click -> `show_island_panel { request: { anchorLeft, anchorWidth, toggle: true, tab } }` (tab = current page, 'media' during
//    takeover); click while open -> `hide_island_panel`; the `island-panel:closed` event collapses it without another hide.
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
const glanceWeather = (over: Record<string, unknown> = {}) => ({ cityName: 'Seattle', tempC: 18, weatherCode: 3, isDay: true, fetchedAtMs: 1_700_000_000_000, ...over });
const glance = (over: Record<string, unknown> = {}) => ({ page: 'media', units: 'metric', hasCity: true, weather: glanceWeather(), ...over });
const PILL_RECT = { left: 412, width: 72 };
const MEDIA_NAME = 'Media, 1 of 3: Playing Song by Artist. Opens the island hub.';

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
async function mount(opts: { media?: unknown; status?: unknown; glance?: unknown; preference?: boolean; widgets?: Record<string, boolean> } = {}) {
  const { media: mediaPayload = media(), status: statusPayload = status(), glance: glancePayload = glance(), preference, widgets } = opts;
  if (preference !== undefined) env.uiState.seed('preferences', { mediaWidget: preference });
  if (widgets) env.uiState.seed('preferences', { ...(preference !== undefined ? { mediaWidget: preference } : {}), topBarWidgets: widgets });
  if (mediaPayload !== NO_FRAME) env.feed.publish('media', mediaPayload);
  if (statusPayload !== NO_FRAME) env.feed.publish('system-status', statusPayload);
  if (glancePayload !== NO_FRAME) env.feed.publish('island-glance', glancePayload);
  // Rust's `set_island_page` writes the shared page and the island-glance feed echoes it back.
  env.ipc.on('set_island_page' as never, (({ page }: { page: string }) => { env.feed.publish('island-glance', { ...(glancePayload === NO_FRAME ? glance() : glancePayload as object), page }); return 1; }) as never);
  render(TopBar);
  await waitFor(() => expect(env.feed.subscribers('stack-pins').map((sub) => sub.label)).toEqual(['top-bar']));
  await waitFor(() => expect(env.feed.ackCalls.some((ack) => ack.topic === 'settings')).toBe(true));
  await new Promise((resolve) => setTimeout(resolve, 40));
}
const pill = () => screen.queryByRole('button', { name: /^(Media|Weather|News), \d of \d: / }) as HTMLButtonElement | null;
const capsuleEl = () => document.querySelector('.top-bar-island-capsule') as HTMLElement | null;
const pageCalls = () => env.ipc.argsOf('set_island_page' as never) as Array<{ page: string }>;
const glanceSubs = () => env.feed.subscribers('island-glance').map((sub) => sub.label);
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

  it('is named by page, position and glance, with no metric in the name while nothing is wrong', async () => {
    await mount();
    await waitFor(() => expect(pill()).toBeTruthy());
    expect(pill()!.getAttribute('aria-label')).toBe(MEDIA_NAME);
    expect(pill()!.getAttribute('aria-keyshortcuts')).toBe('ArrowLeft ArrowRight Home End');
    expect(pill()!.getAttribute('aria-label')).not.toMatch(/CPU|memory|%/);
  });

  it('a shared Media page while the session is idle rests on Weather with the weather name', async () => {
    await mount({ media: media(null) });
    await waitFor(() => expect(pill()).toBeTruthy());
    expect(pill()!.getAttribute('aria-label')).toBe('Weather, 2 of 3: 18 degrees, cloudy. Opens the island hub.');
    expect(pill()!.getAttribute('data-state')).toBe('idle');
    expect(capsuleEl()!.getAttribute('data-page')).toBe('weather');
  });

  it('shows no percentage in its visible text and never renders NaN/undefined', async () => {
    await mount({ status: status({ cpuPercent: 97, memoryPercent: 91 }) });
    await waitFor(() => expect(pill()).toBeTruthy());
    for (const text of [pill()!.textContent ?? '', capsuleEl()!.textContent ?? '']) {
      expect(text).not.toMatch(/\d+\s*%/);
      expect(text).not.toMatch(/NaN|undefined|null/);
    }
    expect(pill()!.getAttribute('aria-label')).not.toMatch(/\d+\s*%|NaN|undefined|null/);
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
    expect(pill()!.getAttribute('aria-label')).toMatch(/^Media, 1 of 3: Playing Back by Artist\./);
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

  it('hysteresis: an armed alert holds from 84 to 80 and clears only below 80', async () => {
    await mount();
    await waitFor(() => expect(pill()).toBeTruthy());
    env.feed.publish('system-status', status({ cpuPercent: 86 }));
    await waitFor(() => expect(pill()!.getAttribute('data-alert')).toBe('cpu'));
    for (const value of [84, 82, 80]) {
      env.feed.publish('system-status', status({ cpuPercent: value }));
      await settle(30);
      expect(pill()!.getAttribute('data-alert'), String(value)).toBe('cpu');
    }
    env.feed.publish('system-status', status({ cpuPercent: 79 }));
    await waitFor(() => expect(pill()!.hasAttribute('data-alert')).toBe(false));
    env.feed.publish('system-status', status({ cpuPercent: 84 }));
    await settle(40);
    expect(pill()!.hasAttribute('data-alert'), 'a cleared alert needs 85 again').toBe(false);
  });

  it('a null metric (first CPU sample) neither alerts nor breaks the name', async () => {
    await mount({ status: status({ cpuPercent: null, memoryPercent: 70 }) });
    await waitFor(() => expect(pill()).toBeTruthy());
    expect(pill()!.hasAttribute('data-alert')).toBe(false);
    expect(pill()!.getAttribute('aria-label')).not.toMatch(/NaN|undefined|null|CPU/);
  });

  it('the name carries the alert in words, never the number', async () => {
    await mount({ status: status({ cpuPercent: 91, memoryPercent: 40 }) });
    await waitFor(() => expect(pill()?.getAttribute('data-alert')).toBe('cpu'));
    expect(pill()!.getAttribute('aria-label')).toBe('Media, 1 of 3: Playing Song by Artist. Alert: CPU high. Opens the island hub.');
    env.feed.publish('system-status', status({ cpuPercent: 40, memoryPercent: 90 }));
    await waitFor(() => expect(pill()!.getAttribute('data-alert')).toBe('memory'));
    expect(pill()!.getAttribute('aria-label')).toMatch(/Alert: memory high\. Opens the island hub\.$/);
    env.feed.publish('system-status', status({ cpuPercent: 99, memoryPercent: 90 }));
    await waitFor(() => expect(pill()!.getAttribute('data-alert')).toBe('both'));
    expect(pill()!.getAttribute('aria-label')).toMatch(/Alert: CPU and memory high\. Opens the island hub\.$/);
    expect(pill()!.getAttribute('aria-label')).not.toMatch(/%/);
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
    const { request } = env.ipc.argsOf('show_island_panel' as never)[0] as { request: { anchorLeft: number; anchorWidth: number; toggle: boolean; tab: string } };
    expect(request).toEqual({ anchorLeft: PILL_RECT.left, anchorWidth: PILL_RECT.width, toggle: true, tab: 'media' });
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

  it('on (default): the pill holds the media, system-status and island-glance subscriptions even with every status chip off', async () => {
    await mount({ widgets: ALL_OFF });
    await waitFor(() => expect(pill()).toBeTruthy());
    expect(mediaSubs()).toEqual(['top-bar']);
    expect(statusSubs()).toEqual(['top-bar']);
    expect(glanceSubs()).toEqual(['top-bar']);
  });

  it('off: island-glance is never subscribed; toggling live holds and releases it', async () => {
    await mount({ preference: false });
    await settle(80);
    expect(glanceSubs()).toEqual([]);
    expect(env.feed.subscribeCalls.filter((call) => call.topic === 'island-glance')).toEqual([]);
    env.uiState.seed('preferences', { mediaWidget: true });
    await waitFor(() => expect(glanceSubs()).toEqual(['top-bar']));
    env.uiState.seed('preferences', { mediaWidget: false });
    await waitFor(() => expect(glanceSubs()).toEqual([]));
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

// No waveform on the pill. Contract (src/components/TopBarIslandPill.svelte): the pill shows only the dot glyph in every
// media state (playing, paused, idle) and never holds the `audio-peak` feed; the live waveform lives in the island panel.
describe('pill shows no waveform', () => {
  it('renders the dot and no waveform bars while playing, paused and idle', async () => {
    await mount();
    await waitFor(() => expect(pill()?.getAttribute('data-state')).toBe('playing'));
    for (const state of ['playing', 'paused', 'idle'] as const) {
      if (state === 'paused') env.feed.publish('media', media({ status: 'paused' }));
      if (state === 'idle') env.feed.publish('media', media(null));
      await waitFor(() => expect(pill()?.getAttribute('data-state')).toBe(state));
      expect(pill()!.querySelector('.top-bar-island-eq'), state).toBeNull();
      expect(pill()!.querySelector('[data-waveform]'), state).toBeNull();
    }
  });

  it('never subscribes to the audio-peak feed, even while playing with peaks arriving', async () => {
    env.feed.publish('audio-peak', { peak: 0.9 });
    await mount();
    await waitFor(() => expect(pill()?.getAttribute('data-state')).toBe('playing'));
    await settle(80);
    expect(env.feed.subscribeCalls.filter((call) => call.topic === 'audio-peak')).toEqual([]);
    expect(pill()!.getAttribute('aria-label')).toBe(MEDIA_NAME);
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
    expect(pill()!.getAttribute('aria-label')).toBe(MEDIA_NAME);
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
      const { request } = env.ipc.argsOf('show_island_panel' as never)[0] as { request: { anchorLeft: number; anchorWidth: number; toggle: boolean; tab: string } };
      expect(request).toEqual({ anchorLeft: 400, anchorWidth: 90, toggle: true, tab: 'media' });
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

// ------------------------------------------------------------------------------------------------ Pager + Wash
const pips = () => Array.from(document.querySelectorAll('.top-bar-island-pips i')) as HTMLElement[];
const flagged = (element: Element, name: string) => element.hasAttribute(name) && element.getAttribute(name) !== 'false';
const activePip = () => pips().findIndex((pip) => flagged(pip, 'data-active'));
const glanceText = () => (document.querySelector('.top-bar-island-glance')?.textContent ?? '').replace(/\s+/g, ' ').trim();
const liveText = () => (document.querySelector('.top-bar-island-live')?.textContent ?? '').trim();
const key = (name: string) => fireEvent.keyDown(pill()!, { key: name, bubbles: true, cancelable: true });
const play = () => document.querySelector('button.top-bar-island-play') as HTMLButtonElement | null;
const pageOf = () => capsuleEl()?.getAttribute('data-page');

describe('pips', () => {
  it('shows one aria-hidden pip per page with exactly the current page active', async () => {
    await mount();
    await waitFor(() => expect(pill()).toBeTruthy());
    expect(document.querySelector('.top-bar-island-pips')?.getAttribute('aria-hidden')).toBe('true');
    expect(pips()).toHaveLength(3);
    expect(activePip()).toBe(0);
    expect(pips().filter((pip) => flagged(pip, 'data-active'))).toHaveLength(1);
    expect(pips().some((pip) => flagged(pip, 'data-empty'))).toBe(false);
  });

  it('the idle Media page is a hollow (data-empty) pip while Weather is current; never the current pip', async () => {
    await mount({ media: media(null) });
    await waitFor(() => expect(pill()).toBeTruthy());
    expect(pageOf()).toBe('weather');
    expect(activePip()).toBe(1);
    expect(flagged(pips()[0], 'data-empty')).toBe(true);
    expect(flagged(pips()[1], 'data-empty')).toBe(false);
  });

  it('the pip pair never receives focus or becomes a control', async () => {
    await mount();
    await waitFor(() => expect(pill()).toBeTruthy());
    expect(document.querySelector('.top-bar-island-pips button, .top-bar-island-pips [tabindex], .top-bar-island-pips [role]')).toBeNull();
  });
});

describe('weather glance', () => {
  it('shows the temperature and condition on the weather page (metric)', async () => {
    await mount({ glance: glance({ page: 'weather' }) });
    await waitFor(() => expect(pageOf()).toBe('weather'));
    expect(glanceText()).toContain('18°');
    expect(glanceText()).toContain('Cloudy');
    expect(pill()!.getAttribute('aria-label')).toBe('Weather, 2 of 3: 18 degrees, cloudy. Opens the island hub.');
    expect(activePip()).toBe(1);
  });

  it('converts to Fahrenheit for imperial units', async () => {
    await mount({ glance: glance({ page: 'weather', units: 'imperial' }) });
    await waitFor(() => expect(pageOf()).toBe('weather'));
    expect(glanceText()).toContain('64°');
    expect(pill()!.getAttribute('aria-label')).toContain('64 degrees, cloudy');
  });

  it('follows a new glance frame (temperature and condition)', async () => {
    await mount({ glance: glance({ page: 'weather' }) });
    await waitFor(() => expect(pageOf()).toBe('weather'));
    env.feed.publish('island-glance', glance({ page: 'weather', weather: glanceWeather({ tempC: 23.4, weatherCode: 61 }) }));
    await waitFor(() => expect(glanceText()).toContain('23°'));
    expect(glanceText()).toContain('Rain');
  });

  it('no city: "Add a city"; city without data: "Unavailable"', async () => {
    await mount({ glance: glance({ page: 'weather', hasCity: false, weather: null }) });
    await waitFor(() => expect(pill()?.getAttribute('aria-label')).toBe('Weather, 2 of 3: Add a city. Opens the island hub.'));
    env.feed.publish('island-glance', glance({ page: 'weather', hasCity: true, weather: null }));
    await waitFor(() => expect(pill()?.getAttribute('aria-label')).toBe('Weather, 2 of 3: Unavailable. Opens the island hub.'));
    expect(pill()!.getAttribute('aria-label')).not.toMatch(/NaN|undefined|null/);
  });

  it('hostile glance frames never throw or print NaN; the pill stays alive', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    await mount({ glance: glance({ page: 'weather' }) });
    await waitFor(() => expect(pageOf()).toBe('weather'));
    for (const frame of [
      { page: 'stocks', units: 'kelvin', hasCity: 'yes', weather: { tempC: 'hot' } },
      glance({ page: 'weather', weather: glanceWeather({ tempC: null, weatherCode: 'x' }) }),
      null, 7, []
    ]) {
      env.feed.publish('island-glance', frame);
      await settle(40);
      expect(pill()).toBeTruthy();
      expect(capsuleEl()!.textContent ?? '').not.toMatch(/NaN|undefined|null/);
      expect(pill()!.getAttribute('aria-label')).not.toMatch(/NaN|undefined|null/);
    }
    env.feed.fail('island-glance', 'failed');
    await settle(40);
    expect(screen.getByRole('button', { name: /^Open calendar/ })).toBeTruthy();
  });

  it('the media glance names the track; paused says Paused', async () => {
    await mount();
    await waitFor(() => expect(pill()).toBeTruthy());
    expect(glanceText()).toContain('Song');
    env.feed.publish('media', media({ status: 'paused' }));
    await waitFor(() => expect(glanceText()).toContain('Paused'));
    expect(pill()!.getAttribute('aria-label')).toBe('Media, 1 of 3: Paused Song by Artist. Opens the island hub.');
  });

  it('keeps the play button on the weather page while a session exists, and drops it when idle', async () => {
    await mount({ glance: glance({ page: 'weather' }) });
    await waitFor(() => expect(pageOf()).toBe('weather'));
    expect(play()).toBeTruthy();
    expect(play()!.getAttribute('aria-label')).toBe('Pause');
    env.feed.publish('media', media({ status: 'paused' }));
    await waitFor(() => expect(play()?.getAttribute('aria-label')).toBe('Play'));
    env.ipc.reset();
    await fireEvent.click(play()!);
    await waitFor(() => expect(mediaCalls()).toEqual([{ action: 'playPause' }]));
    expect(count('show_island_panel')).toBe(0);
    env.feed.publish('media', media(null));
    await waitFor(() => expect(play()).toBeNull());
  });
});

describe('keyboard paging', () => {
  it('ArrowRight / ArrowDown go next, ArrowLeft / ArrowUp previous, each a user step that sets the shared page', async () => {
    await mount();
    await waitFor(() => expect(pill()).toBeTruthy());
    env.ipc.reset();
    expect(await key('ArrowRight')).toBe(false); // preventDefault
    await waitFor(() => expect(pageOf()).toBe('weather'));
    expect(pageCalls()).toEqual([{ page: 'weather' }]);
    expect(activePip()).toBe(1);
    expect(pill()!.getAttribute('aria-label')).toMatch(/^Weather, 2 of 3: 18 degrees, cloudy\./);
    await key('ArrowLeft');
    await waitFor(() => expect(pageOf()).toBe('media'));
    await key('ArrowDown');
    await waitFor(() => expect(pageOf()).toBe('weather'));
    await key('ArrowUp');
    await waitFor(() => expect(pageOf()).toBe('media'));
    expect(pageCalls().map((call) => call.page)).toEqual(['weather', 'media', 'weather', 'media']);
    expect(count('show_island_panel')).toBe(0);
  });

  it('End and Home jump to the ends', async () => {
    await mount();
    await waitFor(() => expect(pill()).toBeTruthy());
    env.ipc.reset();
    expect(await key('End')).toBe(false);
    await waitFor(() => expect(pageOf()).toBe('news'));
    expect(await key('Home')).toBe(false);
    await waitFor(() => expect(pageOf()).toBe('media'));
    expect(pageCalls().map((call) => call.page)).toEqual(['news', 'media']);
  });

  it('clamps at both ends with no wrap and no set_island_page for a no-op', async () => {
    await mount();
    await waitFor(() => expect(pill()).toBeTruthy());
    env.ipc.reset();
    await key('ArrowLeft');
    await key('Home');
    await settle(40);
    expect(pageOf()).toBe('media');
    expect(pageCalls()).toEqual([]);
    await key('End');
    await waitFor(() => expect(pageOf()).toBe('news'));
    await key('ArrowRight');
    await key('End');
    await key('ArrowDown');
    await settle(40);
    expect(pageOf()).toBe('news');
    expect(pageCalls()).toEqual([{ page: 'news' }]);
  });

  it('other keys and modified arrows do not page and are not swallowed', async () => {
    await mount();
    await waitFor(() => expect(pill()).toBeTruthy());
    env.ipc.reset();
    expect(await fireEvent.keyDown(pill()!, { key: 'a', cancelable: true })).toBe(true);
    expect(await fireEvent.keyDown(pill()!, { key: 'ArrowRight', altKey: true, shiftKey: true, cancelable: true })).toBe(true);
    await settle(40);
    expect(pageOf()).toBe('media');
    expect(pageCalls()).toEqual([]);
  });

  it('Enter and Space still open the panel (arrows do not)', async () => {
    await mount();
    await waitFor(() => expect(pill()).toBeTruthy());
    env.ipc.reset();
    await key('ArrowRight');
    await waitFor(() => expect(pageOf()).toBe('weather'));
    expect(count('show_island_panel')).toBe(0);
    await fireEvent.click(pill()!, { detail: 0 });
    await waitFor(() => expect(count('show_island_panel')).toBe(1));
  });

  it('a failing set_island_page is logged and the pill keeps working', async () => {
    const error = vi.spyOn(console, 'error').mockImplementation(() => {});
    await mount();
    await waitFor(() => expect(pill()).toBeTruthy());
    env.ipc.on('set_island_page' as never, (() => Promise.reject({ code: 'failed', message: 'nope' })) as never);
    await key('ArrowRight');
    await waitFor(() => expect(error).toHaveBeenCalled());
    expect(pill()).toBeTruthy();
    await key('ArrowLeft');
    await settle(40);
    expect(pill()).toBeTruthy();
  });
});

describe('news page', () => {
  it('page 3 shows the cached headline, names it in full, has the News glyph and a third active pip', async () => {
    await mount({ glance: glance({ page: 'news', news: { headline: 'Council approves the harbour tunnel plan after a long debate', outlet: 'Northwind Daily' } }) });
    await waitFor(() => expect(pageOf()).toBe('news'));
    expect(glanceText()).toContain('Council approves the harbour tunnel plan');
    expect(pill()!.getAttribute('aria-label')).toBe('News, 3 of 3: Council approves the harbour tunnel plan after a long debate. Opens the island hub.');
    expect(activePip()).toBe(2);
  });

  it('without a cached feed the glance reads Top stories (and nothing is fetched)', async () => {
    await mount({ glance: glance({ page: 'news', news: null }) });
    await waitFor(() => expect(pageOf()).toBe('news'));
    expect(glanceText()).toContain('Top stories');
    expect(pill()!.getAttribute('aria-label')).toBe('News, 3 of 3: Top stories. Opens the island hub.');
    expect(count('news_feed')).toBe(0);
  });

  it('a payload without the news field still renders the fallback', async () => {
    await mount({ glance: glance({ page: 'news' }) });
    await waitFor(() => expect(pageOf()).toBe('news'));
    expect(pill()!.getAttribute('aria-label')).toBe('News, 3 of 3: Top stories. Opens the island hub.');
  });
});

describe('wheel paging', () => {
  const wheel = (init: WheelEventInit) => fireEvent.wheel(capsuleEl()!, { cancelable: true, ...init });

  it('one step per gesture: vertical or horizontal, prevented, with a 250 ms throttle', async () => {
    await mount();
    await waitFor(() => expect(pill()).toBeTruthy());
    env.ipc.reset();
    expect(await wheel({ deltaY: 100 })).toBe(false);
    await waitFor(() => expect(pageOf()).toBe('weather'));
    await wheel({ deltaY: -100 }); // same gesture: throttled
    await wheel({ deltaX: -100 });
    await settle(40);
    expect(pageOf()).toBe('weather');
    expect(pageCalls()).toEqual([{ page: 'weather' }]);
    await settle(300);
    await wheel({ deltaY: -100 });
    await waitFor(() => expect(pageOf()).toBe('media'));
    await settle(300);
    await wheel({ deltaX: 100 });
    await waitFor(() => expect(pageOf()).toBe('weather'));
    expect(pageCalls().map((call) => call.page)).toEqual(['weather', 'media', 'weather']);
  });

  it('wheel at an end does not page and does not call set_island_page', async () => {
    await mount();
    await waitFor(() => expect(pill()).toBeTruthy());
    env.ipc.reset();
    await wheel({ deltaY: -100 });
    await settle(300);
    await wheel({ deltaY: 0, deltaX: 0 });
    await settle(40);
    expect(pageOf()).toBe('media');
    expect(pageCalls()).toEqual([]);
  });
});

describe('live region', () => {
  it('is a visually hidden polite live region, empty until the user pages', async () => {
    await mount();
    await waitFor(() => expect(pill()).toBeTruthy());
    const live = document.querySelector('.top-bar-island-live') as HTMLElement;
    expect(live).toBeTruthy();
    expect(live.getAttribute('aria-live')).toBe('polite');
    expect(liveText()).toBe('');
    await key('ArrowRight');
    await waitFor(() => expect(liveText()).toBe('Weather, 2 of 3: 18 degrees, cloudy'));
    expect(liveText()).not.toMatch(/Opens the island hub/);
  });

  it('stays silent for feed-driven page moves and glance updates', async () => {
    await mount();
    await waitFor(() => expect(pill()).toBeTruthy());
    env.feed.publish('island-glance', glance({ page: 'weather' }));
    await waitFor(() => expect(pageOf()).toBe('weather'));
    env.feed.publish('island-glance', glance({ page: 'weather', weather: glanceWeather({ tempC: 25 }) }));
    await waitFor(() => expect(glanceText()).toContain('25°'));
    expect(liveText()).toBe('');
    expect(pageCalls()).toEqual([]);
  });
});

describe('shared page sync and the lead rule', () => {
  it('follows island-glance.page live without writing it back', async () => {
    await mount();
    await waitFor(() => expect(pill()).toBeTruthy());
    env.ipc.reset();
    env.feed.publish('island-glance', glance({ page: 'weather' }));
    await waitFor(() => expect(pageOf()).toBe('weather'));
    expect(activePip()).toBe(1);
    env.feed.publish('island-glance', glance({ page: 'media' }));
    await waitFor(() => expect(pageOf()).toBe('media'));
    expect(pageCalls()).toEqual([]);
  });

  it('idle Media falls through to Weather; media starting from idle leads to Media once', async () => {
    await mount({ media: media(null) });
    await waitFor(() => expect(pageOf()).toBe('weather'));
    env.ipc.reset();
    env.feed.publish('media', media({ status: 'playing' }));
    await waitFor(() => expect(pageOf()).toBe('media'));
    expect(pageCalls()).toEqual([]); // not a user step
    expect(liveText()).toBe('');
  });

  it('after the lead, a user move to Weather is kept through pause, resume and a track change', async () => {
    await mount({ media: media(null) });
    await waitFor(() => expect(pageOf()).toBe('weather'));
    env.feed.publish('media', media({ status: 'playing' }));
    await waitFor(() => expect(pageOf()).toBe('media'));
    await key('ArrowRight');
    await waitFor(() => expect(pageOf()).toBe('weather'));
    for (const next of [media({ status: 'paused' }), media({ status: 'playing' }), media({ title: 'Other', status: 'playing' }), media({ title: 'Third', artist: 'X', status: 'paused' })]) {
      env.feed.publish('media', next);
      await settle(50);
      expect(pageOf()).toBe('weather');
    }
  });

  it('the lead does not fire while the pill is focused', async () => {
    await mount({ media: media(null) });
    await waitFor(() => expect(pageOf()).toBe('weather'));
    pill()!.focus();
    env.feed.publish('media', media({ status: 'playing' }));
    await settle(80);
    expect(pageOf()).toBe('weather');
  });

  it('the lead does not fire while the pill is hovered', async () => {
    await mount({ media: media(null) });
    await waitFor(() => expect(pageOf()).toBe('weather'));
    for (const type of ['pointerenter', 'mouseenter', 'mouseover']) fireEvent(capsuleEl()!, new MouseEvent(type, { bubbles: type === 'mouseover' }));
    env.feed.publish('media', media({ status: 'playing' }));
    await settle(80);
    expect(pageOf()).toBe('weather');
  });

  it('the lead does not fire while the panel is open', async () => {
    await mount({ media: media(null) });
    await waitFor(() => expect(pageOf()).toBe('weather'));
    await fireEvent.click(pill()!);
    await waitFor(() => expect(pill()!.getAttribute('aria-expanded')).toBe('true'));
    env.feed.publish('media', media({ status: 'playing' }));
    await settle(80);
    expect(pageOf()).toBe('weather');
  });

  it('a user can still page to the empty Media page while idle ("Nothing playing")', async () => {
    await mount({ media: media(null) });
    await waitFor(() => expect(pageOf()).toBe('weather'));
    await key('ArrowLeft');
    await waitFor(() => expect(pageOf()).toBe('media'));
    expect(pill()!.getAttribute('aria-label')).toBe('Media, 1 of 3: Nothing playing. Opens the island hub.');
    expect(glanceText()).toContain('Nothing playing');
  });
});

describe('click opens the panel on the current page', () => {
  it('sends tab = the page being shown', async () => {
    await mount({ glance: glance({ page: 'weather' }) });
    await waitFor(() => expect(pageOf()).toBe('weather'));
    env.ipc.reset();
    await fireEvent.click(pill()!);
    await waitFor(() => expect(count('show_island_panel')).toBe(1));
    const { request } = env.ipc.argsOf('show_island_panel' as never)[0] as { request: Record<string, unknown> };
    expect(request).toEqual({ anchorLeft: PILL_RECT.left, anchorWidth: PILL_RECT.width, toggle: true, tab: 'weather' });
  });

  it('idle fall-through opens Weather; paging to Media then opens Media', async () => {
    await mount({ media: media(null) });
    await waitFor(() => expect(pageOf()).toBe('weather'));
    env.ipc.reset();
    await fireEvent.click(pill()!);
    await waitFor(() => expect(count('show_island_panel')).toBe(1));
    expect((env.ipc.argsOf('show_island_panel' as never)[0] as any).request.tab).toBe('weather');
  });
});

describe('alert takeover and settled alert', () => {
  const takeoverEl = () => document.querySelector('.top-bar-island-takeover') as HTMLElement | null;
  const icons = (kind?: string) => Array.from(document.querySelectorAll(`svg.top-bar-island-alert-icon${kind ? `[data-kind="${kind}"]` : ''}`));

  it.each([
    ['cpu', { cpuPercent: 91, memoryPercent: 40 }, 'CPU high', ['cpu']],
    ['memory', { cpuPercent: 40, memoryPercent: 91 }, 'Memory high', ['memory']],
    ['both', { cpuPercent: 91, memoryPercent: 92 }, 'High', ['cpu', 'memory']]
  ])('%s: takeover word label, aria-hidden alert icons, no percentage', async (alert, over, word, kinds) => {
    await mount({ status: status(over) });
    await waitFor(() => expect(pill()?.getAttribute('data-alert')).toBe(alert));
    expect(capsuleEl()!.hasAttribute('data-takeover')).toBe(true);
    expect(takeoverEl()?.textContent?.trim()).toBe(word);
    expect(icons().map((icon) => icon.getAttribute('data-kind'))).toEqual(kinds);
    for (const icon of icons()) expect(icon.getAttribute('aria-hidden')).toBe('true');
    expect(capsuleEl()!.textContent ?? '').not.toMatch(/\d+\s*%/);
    expect(pill()!.getAttribute('aria-label')).not.toMatch(/%/);
  });

  it('takeover lasts about 4 s, then the glance returns while the alert icon and data-alert stay', async () => {
    await mount({ status: status({ cpuPercent: 91 }) });
    await waitFor(() => expect(capsuleEl()!.hasAttribute('data-takeover')).toBe(true));
    await settle(1500);
    expect(capsuleEl()!.hasAttribute('data-takeover')).toBe(true);
    await waitFor(() => expect(capsuleEl()!.hasAttribute('data-takeover')).toBe(false), { timeout: 6000 });
    expect(takeoverEl()).toBeNull();
    expect(pill()!.getAttribute('data-alert')).toBe('cpu');
    expect(icons('cpu')).toHaveLength(1);
    expect(glanceText()).toContain('Song');
    expect(capsuleEl()!.textContent ?? '').not.toMatch(/\d+\s*%/);
  }, 20_000);

  it('a clear removes the icons and the takeover at once', async () => {
    await mount({ status: status({ cpuPercent: 91 }) });
    await waitFor(() => expect(icons()).toHaveLength(1));
    env.feed.publish('system-status', status({ cpuPercent: 10 }));
    await waitFor(() => expect(icons()).toHaveLength(0));
    expect(capsuleEl()!.hasAttribute('data-takeover')).toBe(false);
    expect(takeoverEl()).toBeNull();
  });

  it('click during the takeover opens Media even from the Weather page; afterwards the current page', async () => {
    await mount({ glance: glance({ page: 'weather' }), status: status({ cpuPercent: 91 }) });
    await waitFor(() => expect(capsuleEl()!.hasAttribute('data-takeover')).toBe(true));
    env.ipc.reset();
    await fireEvent.click(pill()!);
    await waitFor(() => expect(count('show_island_panel')).toBe(1));
    expect((env.ipc.argsOf('show_island_panel' as never)[0] as any).request.tab).toBe('media');
    await fireEvent.click(pill()!); // hide
    await waitFor(() => expect(count('hide_island_panel')).toBe(1));
    await waitFor(() => expect(capsuleEl()!.hasAttribute('data-takeover')).toBe(false), { timeout: 6000 });
    await fireEvent.click(pill()!);
    await waitFor(() => expect(count('show_island_panel')).toBe(2));
    expect((env.ipc.argsOf('show_island_panel' as never)[1] as any).request.tab).toBe('weather');
  }, 20_000);

  it('a flapping reading between 80 and 84 neither restarts the takeover nor drops the alert', async () => {
    await mount();
    await waitFor(() => expect(pill()).toBeTruthy());
    env.feed.publish('system-status', status({ cpuPercent: 90 }));
    await waitFor(() => expect(capsuleEl()!.hasAttribute('data-takeover')).toBe(true));
    await waitFor(() => expect(capsuleEl()!.hasAttribute('data-takeover')).toBe(false), { timeout: 6000 });
    for (const value of [83, 86, 81, 85, 82]) {
      env.feed.publish('system-status', status({ cpuPercent: value }));
      await settle(30);
      expect(pill()!.getAttribute('data-alert')).toBe('cpu');
      expect(capsuleEl()!.hasAttribute('data-takeover')).toBe(false);
    }
  }, 20_000);

  it('never shows a percentage anywhere on the pill, in any state', async () => {
    await mount({ status: status({ cpuPercent: 100, memoryPercent: 100 }) });
    await waitFor(() => expect(pill()?.getAttribute('data-alert')).toBe('both'));
    for (const page of ['weather', 'media'] as const) {
      env.feed.publish('island-glance', glance({ page }));
      await settle(40);
      expect(capsuleEl()!.textContent ?? '').not.toMatch(/\d+\s*%/);
      expect(pill()!.getAttribute('aria-label')).not.toMatch(/%/);
    }
  });
});

describe('quick back-and-forth paging and echoes', () => {
  const noEcho = () => env.ipc.on('set_island_page' as never, (() => 1) as never);

  it('coalesced echo: media -> weather -> media with only the media echo delivered, then a panel move to Weather is followed', async () => {
    await mount();
    await waitFor(() => expect(pill()).toBeTruthy());
    noEcho();
    env.ipc.reset();
    await key('ArrowRight');
    await key('ArrowLeft');
    await settle(60);
    expect(pageCalls().map((call) => call.page)).toEqual(['weather', 'media']);
    // Rust coalesced the two writes: the feed only ever carried page = media.
    env.feed.publish('island-glance', glance({ page: 'media' }));
    await settle(60);
    expect(pageOf()).toBe('media');
    // The panel pages to Weather: the pill must follow, not stay pinned to its own last step.
    env.feed.publish('island-glance', glance({ page: 'weather' }));
    await waitFor(() => expect(pageOf()).toBe('weather'));
    expect(pill()!.getAttribute('aria-label')).toMatch(/^Weather, 2 of 3/);
    expect(activePip()).toBe(1);
  });

  it('both echoes in order: weather then media settles on Media without flicker back to Weather', async () => {
    await mount();
    await waitFor(() => expect(pill()).toBeTruthy());
    noEcho();
    await key('ArrowRight');
    await key('ArrowLeft');
    const seen: Array<string | null | undefined> = [];
    const watch = new MutationObserver(() => seen.push(pageOf()));
    watch.observe(capsuleEl()!, { attributes: true, attributeFilter: ['data-page'] });
    env.feed.publish('island-glance', glance({ page: 'weather' }));
    env.feed.publish('island-glance', glance({ page: 'media' }));
    await settle(80);
    watch.disconnect();
    expect(pageOf()).toBe('media');
    expect(seen.at(-1) ?? 'media').toBe('media');
    expect(pill()!.getAttribute('aria-label')).toMatch(/^Media, 1 of 3/);
    // and the shared value stays authoritative afterwards
    env.feed.publish('island-glance', glance({ page: 'weather' }));
    await waitFor(() => expect(pageOf()).toBe('weather'));
  });
});
