import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import TopBar from '../../src/components/TopBar.svelte';
import { installTopBarEnv, type TopBarEnv } from '../support/topBarHarness';

// PRD-32: notification bell in the top bar. Rust owns the `notification-center` feed (top-bar + notification-center
// windows). The bar shows a FIXED (non-reorderable) button immediately before the clock button (after "System status" and
// the virtual desktop indicator when present):
//  * accessible name from bellAriaLabel (src/features/notifications/notificationCenter.ts): "Notifications",
//    "Notifications, 3 unread", "Notifications, do not disturb on", "Notifications, 3 unread, do not disturb on";
//  * visible badge text from badgeText (hidden at 0, "99+" above 99), aria-hidden so the name stays the single source;
//    the badge is a DOT at rest that opens into the number on hover / focus-visible (concept A1): the number text stays in
//    the DOM, `data-badge-state="dot"` marks the resting state, and the bell chip never changes width (see the browser
//    spec tests/browser/specs/notification-bell.spec.mjs for the geometry);
//  * aria-haspopup="dialog", aria-expanded follows the flyout, aria-controls="notification-center";
//  * click -> `show_notification_center { request: { anchorLeft: number, anchorWidth: number, toggle: boolean } }`,
//    second click hides (`hide_notification_center`, or a toggle show), `notification-center:closed` collapses it.
vi.mock('@tauri-apps/api/event', async () => (await import('../support/topBarHarness')).eventMockFactory());
vi.mock('@tauri-apps/api/window', async () => (await import('../support/topBarHarness')).windowMockFactory());
vi.mock('@tauri-apps/api/webviewWindow', async () => (await import('../support/topBarHarness')).webviewMockFactory());

const entry = (id: string) => ({ id, source: 'windows', appName: 'Teams', title: `t${id}`, body: '', arrivedAtMs: 1_000, iconUrl: '' });
const snap = (over: Record<string, unknown> = {}) => ({
  access: 'granted', entries: [entry('a')], unreadCount: 3, doNotDisturb: false, focusAssist: 'off', ...over
});

let env: TopBarEnv;
beforeEach(() => { env = installTopBarEnv(); });
afterEach(() => { vi.restoreAllMocks(); });

const NO_FRAME = Symbol('no-frame');
async function mount(payload: unknown = snap()) {
  if (payload !== NO_FRAME) env.feed.publish('notification-center' as never, payload as never);
  render(TopBar);
  await waitFor(() => expect(env.feed.subscribers('stack-pins').map((sub) => sub.label)).toEqual(['top-bar']));
  await waitFor(() => expect(env.feed.ackCalls.some((ack) => ack.topic === 'settings')).toBe(true));
  await new Promise((resolve) => setTimeout(resolve, 40));
}
const bell = () => screen.getByRole('button', { name: /^Notifications/ });
const badge = () => bell().querySelector('[data-notification-badge]') as HTMLElement | null;
const settle = (ms = 30) => new Promise((resolve) => setTimeout(resolve, ms));
const count = (command: string) => env.ipc.callsOf(command as never).length;

describe('label, badge and subscription', () => {
  it('subscribes to the notification-center topic as the top bar', async () => {
    await mount();
    expect(env.feed.subscribers('notification-center' as never).map((sub) => sub.label)).toEqual(['top-bar']);
  });

  it('is the plain "Notifications" button with no badge before any frame arrives', async () => {
    await mount(NO_FRAME);
    expect(bell().getAttribute('aria-label')).toBe('Notifications');
    expect(badge()).toBeNull();
    expect(bell().getAttribute('aria-haspopup')).toBe('dialog');
    expect(bell().getAttribute('aria-expanded')).toBe('false');
  });

  it('names the unread count and shows it in a badge', async () => {
    await mount();
    await waitFor(() => expect(bell().getAttribute('aria-label')).toBe('Notifications, 3 unread'));
    expect(badge()?.textContent?.trim()).toBe('3');
    expect(badge()?.getAttribute('aria-hidden')).toBe('true');
  });

  it('rests as a dot (A1): the badge is flagged dot while the number text stays in the DOM for the hover/focus reveal', async () => {
    await mount();
    await waitFor(() => expect(badge()).not.toBeNull());
    expect(badge()?.getAttribute('data-badge-state')).toBe('dot');
    expect(badge()?.textContent?.trim()).toBe('3');
    env.feed.publish('notification-center' as never, snap({ unreadCount: 150 }) as never);
    await waitFor(() => expect(badge()?.textContent?.trim()).toBe('99+'));
    expect(badge()?.getAttribute('data-badge-state')).toBe('dot');
  });

  it('Do Not Disturb still swaps in the slashed bell and keeps the accessible name', async () => {
    await mount(snap({ unreadCount: 2, doNotDisturb: true }));
    await waitFor(() => expect(bell().getAttribute('aria-label')).toBe('Notifications, 2 unread, do not disturb on'));
    expect(bell().className).toContain('is-dnd');
    expect(badge()?.textContent?.trim()).toBe('2');
  });

  it('caps the visible badge at 99+ while the name keeps the real count', async () => {
    await mount(snap({ unreadCount: 150 }));
    await waitFor(() => expect(bell().getAttribute('aria-label')).toBe('Notifications, 150 unread'));
    expect(badge()?.textContent?.trim()).toBe('99+');
    env.feed.publish('notification-center' as never, snap({ unreadCount: 99 }) as never);
    await waitFor(() => expect(badge()?.textContent?.trim()).toBe('99'));
  });

  it('has no badge when nothing is unread', async () => {
    await mount(snap({ unreadCount: 0 }));
    await settle();
    expect(bell().getAttribute('aria-label')).toBe('Notifications');
    expect(badge()).toBeNull();
  });

  it('reflects Do Not Disturb in the name, alone and with a count', async () => {
    await mount(snap({ unreadCount: 0, doNotDisturb: true }));
    await waitFor(() => expect(bell().getAttribute('aria-label')).toBe('Notifications, do not disturb on'));
    env.feed.publish('notification-center' as never, snap({ unreadCount: 2, doNotDisturb: true }) as never);
    await waitFor(() => expect(bell().getAttribute('aria-label')).toBe('Notifications, 2 unread, do not disturb on'));
  });

  it('follows new frames live and drops back to the plain name', async () => {
    await mount();
    await waitFor(() => expect(bell().getAttribute('aria-label')).toBe('Notifications, 3 unread'));
    env.feed.publish('notification-center' as never, snap({ unreadCount: 0, entries: [] }) as never);
    await waitFor(() => expect(bell().getAttribute('aria-label')).toBe('Notifications'));
    expect(badge()).toBeNull();
  });

  it('a malformed frame never produces a badge or a count', async () => {
    await mount({ access: 'granted', entries: 'nope', unreadCount: 9, doNotDisturb: false, focusAssist: 'off' });
    await settle();
    expect(bell().getAttribute('aria-label')).toBe('Notifications');
    expect(badge()).toBeNull();
  });
});

describe('placement', () => {
  it('is a fixed, non-reorderable button immediately before the clock', async () => {
    await mount();
    const target = bell();
    expect(target.closest('[data-top-bar-control]')).toBeNull();
    const clock = screen.getByRole('button', { name: /^Open calendar/ });
    const buttons: HTMLElement[] = Array.from(document.querySelectorAll('button'));
    expect(buttons.indexOf(clock)).toBe(buttons.indexOf(target) + 1);
    for (const control of Array.from(document.querySelectorAll('[data-top-bar-control]'))) {
      expect(control.compareDocumentPosition(target) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    }
  });

  it('sits after the virtual desktop indicator when one is shown', async () => {
    env.feed.publish('virtual-desktops' as never, {
      count: 2, currentIndex: 1, currentName: 'Desktop 1',
      desktops: [{ id: '{A}', index: 1, name: 'Desktop 1' }, { id: '{B}', index: 2, name: 'Desktop 2' }]
    } as never);
    await mount();
    const indicator = await screen.findByRole('button', { name: /^Virtual desktop 1 of 2/ });
    expect(indicator.compareDocumentPosition(bell()) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });

  it('sits after the System status group', async () => {
    env.feed.publish('system-status' as never, { battery: null, network: { state: 'connected', kind: 'wifi' }, cpuPercent: 3, memoryPercent: 40, disk: null } as never);
    await mount();
    const status = await screen.findByRole('group', { name: 'System status' });
    expect(status.compareDocumentPosition(bell()) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });
});

describe('opening the flyout', () => {
  it('opens anchored under the bell with numeric anchors and marks the control expanded', async () => {
    await mount();
    await fireEvent.click(bell());
    await waitFor(() => expect(count('show_notification_center')).toBe(1));
    const request = env.ipc.argsOf('show_notification_center' as never)[0].request as { anchorLeft: number; anchorWidth: number; toggle: boolean };
    expect(typeof request.anchorLeft).toBe('number');
    expect(Number.isFinite(request.anchorLeft)).toBe(true);
    expect(typeof request.anchorWidth).toBe('number');
    expect(typeof request.toggle).toBe('boolean');
    await waitFor(() => expect(bell().getAttribute('aria-expanded')).toBe('true'));
  });

  it('a second click closes it again', async () => {
    await mount();
    await fireEvent.click(bell());
    await waitFor(() => expect(bell().getAttribute('aria-expanded')).toBe('true'));
    await fireEvent.click(bell());
    await waitFor(() => expect(bell().getAttribute('aria-expanded')).toBe('false'));
    const hides = count('hide_notification_center');
    const toggledShows = env.ipc.argsOf('show_notification_center' as never)
      .filter((args) => (args.request as { toggle?: boolean }).toggle === true).length;
    expect(hides + (count('show_notification_center') > 1 ? toggledShows : 0)).toBeGreaterThanOrEqual(1);
  });

  it('the native closed event collapses the control without another hide', async () => {
    await mount();
    await fireEvent.click(bell());
    await waitFor(() => expect(bell().getAttribute('aria-expanded')).toBe('true'));
    const hides = count('hide_notification_center');
    await env.events.emit('notification-center:closed');
    await waitFor(() => expect(bell().getAttribute('aria-expanded')).toBe('false'));
    expect(count('hide_notification_center')).toBe(hides);
  });

  it('opening the bell does not clear the badge itself (the flyout marks read)', async () => {
    await mount();
    await fireEvent.click(bell());
    await waitFor(() => expect(count('show_notification_center')).toBe(1));
    expect(count('mark_notifications_read')).toBe(0);
    expect(bell().getAttribute('aria-label')).toBe('Notifications, 3 unread');
  });

  it('opens the flyout from the keyboard like any other button', async () => {
    await mount();
    bell().focus();
    expect(document.activeElement).toBe(bell());
    expect(bell().tagName).toBe('BUTTON');
    await fireEvent.click(bell());
    await waitFor(() => expect(count('show_notification_center')).toBe(1));
  });
});
