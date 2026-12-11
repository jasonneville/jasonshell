import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import TopBar from '../../src/components/TopBar.svelte';
import { installTopBarEnv, pointerEvent, type TopBarEnv } from '../support/topBarHarness';

// DISMISS-01 (fix #3, menu dismissal contract item 1). The top bar is activatable, so pressing the launcher of an
// OPEN flyout blurs that flyout; native hides it at once and emits `<panel>:closed`, which the bar applies before
// the `click` (mouseup) arrives. The click then saw "closed" and re-opened the panel (close-then-reopen).
// Contract: a primary pointerdown on the launcher of a panel that is open, or that the renderer saw close less than
// 300 ms before the press, closes it (if still open) and swallows the pointer-generated click (detail > 0). A
// keyboard/assistive click (detail 0) is never swallowed; a normal click on a long-closed launcher still opens.
// Role/label queries and the IPC ledger only: no private names.
vi.mock('@tauri-apps/api/event', async () => (await import('../support/topBarHarness')).eventMockFactory());
vi.mock('@tauri-apps/api/window', async () => (await import('../support/topBarHarness')).windowMockFactory());
vi.mock('@tauri-apps/api/webviewWindow', async () => (await import('../support/topBarHarness')).webviewMockFactory());

type Launcher = { id: string; name: string | RegExp; show: string; hide: string; closed: string };
const LAUNCHERS: Launcher[] = [
  { id: 'calendar (clock)', name: /^Open calendar/, show: 'show_calendar_panel', hide: 'hide_calendar_panel', closed: 'calendar-panel:closed' },
  { id: 'audio (sound)', name: 'Open sound controls', show: 'show_audio_panel', hide: 'hide_audio_panel', closed: 'audio-panel:closed' },
  { id: 'tray (pinned)', name: 'Open notification area icons', show: 'show_tray_panel', hide: 'hide_tray_panel', closed: 'tray-panel:closed' },
  { id: 'command', name: 'Open quick commands', show: 'show_command_panel', hide: 'hide_command_panel', closed: 'command-panel:closed' },
  { id: 'notification bell', name: /^Notifications/, show: 'show_notification_center', hide: 'hide_notification_center', closed: 'notification-center:closed' },
  { id: 'island pill', name: /^(Media|Weather|News), \d of \d: /, show: 'show_island_panel', hide: 'hide_island_panel', closed: 'island-panel:closed' }
];

let env: TopBarEnv;
beforeEach(() => { env = installTopBarEnv(); });
afterEach(() => { vi.useRealTimers(); vi.restoreAllMocks(); });

async function mount() {
  env.feed.publish('media', { session: { appName: 'Spotify', title: 'Song', artist: 'Artist', album: 'Album', status: 'playing', canPlayPause: true, canNext: true, canPrevious: true } } as never);
  env.feed.publish('system-status', { battery: null, network: { state: 'connected', kind: 'wifi' }, cpuPercent: 3, memoryPercent: 40, disk: null } as never);
  env.feed.publish('island-glance', { page: 'media', units: 'metric', hasCity: true, weather: { cityName: 'Seattle', tempC: 18, weatherCode: 3, isDay: true, fetchedAtMs: 1_700_000_000_000 } } as never);
  env.feed.publish('notification-center' as never, { access: 'granted', entries: [], unreadCount: 0, doNotDisturb: false, focusAssist: 'off' } as never);
  render(TopBar);
  await waitFor(() => expect(env.feed.subscribers('stack-pins').map((sub) => sub.label)).toEqual(['top-bar']));
  await waitFor(() => expect(env.feed.ackCalls.some((ack) => ack.topic === 'settings')).toBe(true));
  await settle(40);
  env.ipc.reset();
}

const settle = (ms = 30) => new Promise((resolve) => setTimeout(resolve, ms));
const count = (command: string) => env.ipc.callsOf(command as never).length;
/** Primary mouse press on the launcher (what a real left button does before the click). */
const pointerDown = (el: Element, init: { button?: number; isPrimary?: boolean } = {}) => { el.dispatchEvent(pointerEvent('pointerdown', init)); };
const pointerUp = (el: Element, init: { button?: number; isPrimary?: boolean } = {}) => { el.dispatchEvent(pointerEvent('pointerup', init)); };
/** A pointer-generated click (mouseup): `detail` is the click count, 1 for the first. */
const pointerClick = (el: Element) => fireEvent.click(el, { detail: 1 });
/** Keyboard (Enter/Space) and assistive-technology activation: a click with detail 0. */
const keyboardClick = (el: Element) => fireEvent.click(el, { detail: 0 });
const closedByNative = async (launcher: Launcher) => { await env.events.emit(launcher.closed); await settle(); };

/** Open the panel the way a user does: press then release. Leaves the control expanded. */
async function openByPress(launcher: Launcher, button: () => HTMLElement) {
  pointerDown(button());
  await pointerClick(button());
  await waitFor(() => expect(count(launcher.show)).toBe(1));
  await waitFor(() => expect(button().getAttribute('aria-expanded')).toBe('true'));
}

describe.each(LAUNCHERS)('launcher press race: $id', (launcher) => {
  const button = () => screen.getByRole('button', { name: launcher.name }) as HTMLElement;

  it('press while open, native closed event, then the click: the panel stays closed (the DISMISS-01 reproduction)', async () => {
    await mount();
    await openByPress(launcher, button);
    pointerDown(button());
    await closedByNative(launcher);
    await pointerClick(button());
    await settle(60);
    expect(count(launcher.show), `${launcher.show} must not be invoked a second time`).toBe(1);
    expect(button().getAttribute('aria-expanded')).toBe('false');
  });

  it('reverse order: the closed event lands before the pointerdown (<300 ms), the click is still swallowed', async () => {
    await mount();
    await openByPress(launcher, button);
    await closedByNative(launcher);
    pointerDown(button());
    await pointerClick(button());
    await settle(60);
    expect(count(launcher.show)).toBe(1);
    expect(button().getAttribute('aria-expanded')).toBe('false');
  });

  it('press while still open closes on pointerdown and the following click does not re-open it', async () => {
    await mount();
    await openByPress(launcher, button);
    pointerDown(button());
    await waitFor(() => expect(count(launcher.hide), `${launcher.hide} on pointerdown`).toBeGreaterThanOrEqual(1));
    await pointerClick(button());
    await settle(60);
    expect(count(launcher.show)).toBe(1);
    expect(button().getAttribute('aria-expanded')).toBe('false');
  });

  it('a keyboard/assistive click (detail 0) is never swallowed: it opens a closed launcher', async () => {
    await mount();
    await openByPress(launcher, button);
    await closedByNative(launcher);
    await keyboardClick(button());
    await waitFor(() => expect(count(launcher.show)).toBe(2));
    expect(button().getAttribute('aria-expanded')).toBe('true');
  });

  it('a keyboard click is not swallowed even right after a pointer press on the same launcher', async () => {
    await mount();
    await openByPress(launcher, button);
    pointerDown(button());
    await closedByNative(launcher);
    await keyboardClick(button());
    await waitFor(() => expect(count(launcher.show)).toBe(2));
  });

  it('a normal press+click on a closed launcher still opens it', async () => {
    await mount();
    pointerDown(button());
    await pointerClick(button());
    await waitFor(() => expect(count(launcher.show)).toBe(1));
    await waitFor(() => expect(button().getAttribute('aria-expanded')).toBe('true'));
  });

  it('a non-primary button press does not arm the click suppression', async () => {
    await mount();
    await openByPress(launcher, button);
    await closedByNative(launcher);
    pointerDown(button(), { button: 2 });
    await pointerClick(button());
    await waitFor(() => expect(count(launcher.show)).toBe(2));
  });

  it('suppression is one-shot: only the click that follows the press is swallowed', async () => {
    await mount();
    await openByPress(launcher, button);
    pointerDown(button());
    await closedByNative(launcher);
    await pointerClick(button());
    await settle(30);
    expect(count(launcher.show)).toBe(1);
    // A later keyboard activation (no new pointerdown) reaches the panel.
    await keyboardClick(button());
    await waitFor(() => expect(count(launcher.show)).toBe(2));
  });

  it('a closed event older than 300 ms does not swallow a fresh press+click', async () => {
    vi.useFakeTimers({ toFake: ['Date', 'performance'] });
    await mount();
    await openByPress(launcher, button);
    await closedByNative(launcher);
    vi.advanceTimersByTime(450);
    pointerDown(button());
    await pointerClick(button());
    await waitFor(() => expect(count(launcher.show)).toBe(2));
  });

  it('the suppression expires (about 1 s) so it can never stick after a press that produced no click', async () => {
    vi.useFakeTimers({ toFake: ['Date', 'performance'] });
    await mount();
    await openByPress(launcher, button);
    pointerDown(button());
    await closedByNative(launcher);
    // The press was released but no click ever came (the pointer left the launcher). Much later a pointer click
    // arrives: expiry is measured from the release, so this one is not swallowed.
    pointerUp(button());
    vi.advanceTimersByTime(2_500);
    await pointerClick(button());
    await waitFor(() => expect(count(launcher.show)).toBe(2));
  });
  it('a press held longer than the swallow window is still swallowed: expiry counts from the release', async () => {
    vi.useFakeTimers({ toFake: ['Date', 'performance'] });
    await mount();
    await openByPress(launcher, button);
    pointerDown(button());
    await closedByNative(launcher);
    vi.advanceTimersByTime(1_500);
    pointerUp(button());
    await pointerClick(button());
    await settle(60);
    expect(count(launcher.show)).toBe(1);
    expect(button().getAttribute('aria-expanded')).toBe('false');
  });
});

describe('launcher press race: panels that need more than the shared rule', () => {
  it('a press on another launcher while a panel is open does not swallow that launcher\'s own click', async () => {
    await mount();
    const clock = () => screen.getByRole('button', { name: /^Open calendar/ });
    const audio = () => screen.getByRole('button', { name: 'Open sound controls' });
    pointerDown(audio());
    await pointerClick(audio());
    await waitFor(() => expect(count('show_audio_panel')).toBe(1));
    // Audio blurs and closes while the user presses the clock, then the clock click must open the calendar.
    pointerDown(clock());
    await env.events.emit('audio-panel:closed');
    await settle();
    await pointerClick(clock());
    await waitFor(() => expect(count('show_calendar_panel')).toBe(1));
  });

  it('tray hover preview: pressing the previewed tray control pins it (activating show, no hide, not treated as close)', async () => {
    await mount();
    const tray = () => screen.getByRole('button', { name: 'Open notification area icons' });
    (tray().closest('.tray-control') as HTMLElement).dispatchEvent(new MouseEvent('pointerenter'));
    await waitFor(() => expect(count('show_tray_panel')).toBe(1), { timeout: 1500 });
    expect((env.ipc.argsOf('show_tray_panel' as never)[0] as { request: { activate?: boolean } }).request.activate).toBe(false);
    pointerDown(tray());
    await pointerClick(tray());
    await waitFor(() => expect(count('show_tray_panel')).toBe(2));
    expect((env.ipc.argsOf('show_tray_panel' as never)[1] as { request: { activate?: boolean } }).request.activate).not.toBe(false);
    expect(count('hide_tray_panel')).toBe(0);
    expect(tray().getAttribute('aria-expanded')).toBe('true');
  });

  it('tray hover preview: a pointerdown keeps the preview and only a pinned tray closes on the next press', async () => {
    await mount();
    const tray = () => screen.getByRole('button', { name: 'Open notification area icons' });
    (tray().closest('.tray-control') as HTMLElement).dispatchEvent(new MouseEvent('pointerenter'));
    await waitFor(() => expect(count('show_tray_panel')).toBe(1), { timeout: 1500 });
    pointerDown(tray());
    await settle(40);
    expect(count('hide_tray_panel'), 'press on a previewed tray must not close it').toBe(0);
  });

  it('tray hover preview that auto-closed (leave, hide delay, closed event): a press+click within 300 ms opens and pins it', async () => {
    await mount();
    const tray = () => screen.getByRole('button', { name: 'Open notification area icons' });
    const control = tray().closest('.tray-control') as HTMLElement;
    control.dispatchEvent(new MouseEvent('pointerenter'));
    await waitFor(() => expect(count('show_tray_panel')).toBe(1), { timeout: 1500 });
    control.dispatchEvent(new MouseEvent('pointerleave'));
    await waitFor(() => expect(count('hide_tray_panel')).toBe(1), { timeout: 1500 });
    await env.events.emit('tray-panel:closed');
    await settle(20);
    pointerDown(tray());
    await pointerClick(tray());
    await waitFor(() => expect(count('show_tray_panel')).toBe(2));
    expect(tray().getAttribute('aria-expanded')).toBe('true');
  });
});
