import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { createFakeStateFeed, type FakeStateFeed } from '../support/mockStateFeed';
import { createMockEvents, createMockIpc } from '../support/mockIpc';
import { resetStateFeedsForTests } from '../../src/lib/stateFeed.svelte';
import { resetIconFailures } from '../../src/lib/iconFailures.svelte';
import { tauriMocks } from './setup';
import NotificationCenterSurface from '../../src/components/NotificationCenterSurface.svelte';

// PRD-32 flyout. Contract (Rust owns the state; the surface only follows the `notification-center` feed):
//  * src/components/NotificationCenterSurface.svelte, window label `notification-center`, role=dialog name "Notifications".
//  * Follows the feed while open (`notification-center:open` event starts it); no pull command, no timer.
//  * Header: role=switch "Do not disturb" (aria-checked from the frame; click -> `set_do_not_disturb { enabled }`, never
//    optimistic), a Focus Assist status line (focusAssistLabel), button "Clear all" (`clear_notifications`).
//  * Body grouped by app (groupByApp). B5 dense rows: every entry is ONE collapsed row (app icon, title, relative time) with a
//    native `button.notification-entry-open` (activates the entry) and a separate expand button carrying aria-expanded
//    (click / Enter / Space expands the row in place to show the body); ArrowUp / ArrowDown move focus between open buttons. Unread rows (the newest `unreadCount` entries of the frame
//    present when the panel opened, captured BEFORE mark-read) sit inside an element carrying `data-unread`.
//  * Each row also holds a native sibling (not nested) button "Dismiss <title>" (`dismiss_notification { id }`, `data-dismiss-id`)
//    that CSS reveals on row hover / focus-within at the row's right edge. Entries leave only when the next frame drops them.
//  * Header: IconButton "Close notifications" -> `hide_notification_center` (like the other panels).
//  * Icons: entry.iconUrl (required string) renders <img src=iconSrc(url) alt=""> inside the row; '' / invalid / a failed load
//    renders a fallback tile `[data-notification-icon-fallback]` holding the app's uppercase initial instead.
//  * Empty: "No notifications". Access denied: the explanation text below, and JasonShell entries still listed.
//  * Opening (and a new frame while open with unreadCount > 0) calls `mark_notifications_read` (no args).
//  * Escape -> `hide_notification_center` (no args). All text is rendered as text, never markup.
const TEAMS_ICON = 'http://icon.localhost/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa';
const SHELL_ICON = 'http://icon.localhost/bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb';
const entry = (over: Record<string, unknown> = {}) => ({
  id: 'win:Teams:1', source: 'windows', appName: 'Teams', title: 'Standup moved', body: 'Now at 10:30', arrivedAtMs: Date.now() - 5 * 60_000,
  iconUrl: TEAMS_ICON, ...over
});
const snapshot = (over: Record<string, unknown> = {}) => ({
  access: 'granted',
  entries: [
    entry(),
    entry({ id: 'win:Teams:2', title: 'Lunch?', body: 'Anyone', arrivedAtMs: Date.now() - 6 * 60_000 }),
    entry({ id: 'js:1', source: 'jasonshell', appName: 'JasonShell', title: 'build finished', body: '', arrivedAtMs: Date.now() - 2 * 3_600_000, iconUrl: SHELL_ICON })
  ],
  unreadCount: 3,
  doNotDisturb: false,
  focusAssist: 'off',
  ...over
});

let ipc = createMockIpc();
let events = createMockEvents();
let server: FakeStateFeed;

beforeEach(() => {
  resetStateFeedsForTests();
  server = createFakeStateFeed({ 'notification-center': snapshot() });
  ipc = createMockIpc({
    dismiss_notification: () => undefined,
    clear_notifications: () => undefined,
    mark_notifications_read: () => undefined,
    set_do_not_disturb: () => undefined,
    hide_notification_center: () => undefined
  } as never, { strict: false });
  events = createMockEvents();
  const tauri = tauriMocks();
  tauri.invoke.mockImplementation(server.wrap(ipc.invoke as never, 'notification-center'));
  tauri.listen.mockImplementation(events.listen);
});
afterEach(() => {
  vi.useRealTimers();
  resetIconFailures();
  resetStateFeedsForTests();
});

const args = (command: string) => ipc.argsOf(command as never);
const calls = (command: string) => ipc.callsOf(command as never);
const dialog = () => screen.getByRole('dialog', { name: 'Notifications' });

async function open(payload: Record<string, unknown> | undefined = undefined) {
  if (payload) server.publish('notification-center', payload);
  render(NotificationCenterSurface);
  await waitFor(() => expect(events.listenerCount('notification-center:open')).toBe(1));
  await events.emit('notification-center:open');
}

describe('list', () => {
  it('shows entries grouped by app with a title and a labelled dismiss button each', async () => {
    await open();
    await screen.findByText('Standup moved');
    const d = within(dialog());
    expect(d.getAllByText('Teams').length).toBeGreaterThanOrEqual(1);
    expect(d.getAllByText('JasonShell').length).toBeGreaterThanOrEqual(1);
    expect(d.getAllByText('Lunch?').length).toBeGreaterThanOrEqual(1);
    expect(d.getByRole('button', { name: 'Dismiss Standup moved' })).toBeTruthy();
    expect(d.getByRole('button', { name: 'Dismiss Lunch?' })).toBeTruthy();
    expect(d.getByRole('button', { name: 'Dismiss build finished' })).toBeTruthy();
    expect(d.getAllByRole('button', { name: /^Dismiss / })).toHaveLength(3);
  });

  it('shows how long ago each entry arrived', async () => {
    await open();
    await screen.findByText('Standup moved');
    expect(within(dialog()).getAllByText(/^(5m|6m|2h)( ago)?$|^just now$/).length).toBeGreaterThanOrEqual(3);
  });

  it('subscribes as the notification-center window and nothing else polls', async () => {
    await open();
    await screen.findByText('Standup moved');
    expect(server.subscribers('notification-center').map((s) => s.label)).toEqual(['notification-center']);
  });

  it('follows the next frame: new entries appear, dismissed ones leave', async () => {
    await open();
    await screen.findByText('Standup moved');
    server.publish('notification-center', snapshot({ entries: [entry({ id: 'win:Mail:9', appName: 'Mail', title: 'Invoice', body: 'Due' })], unreadCount: 1 }));
    await screen.findByText('Invoice');
    expect(screen.queryByText('Standup moved')).toBeNull();
    expect(screen.queryByRole('button', { name: 'Dismiss Standup moved' })).toBeNull();
  });

  it('renders hostile text as text, never as markup', async () => {
    await open(snapshot({ entries: [entry({ title: '<b id="pwn">bold</b>', body: '<img src=x onerror="window.__pwn=1">', iconUrl: '' })], unreadCount: 1 }));
    await screen.findByText('<b id="pwn">bold</b>');
    expect(document.getElementById('pwn')).toBeNull();
    expect(dialog().querySelector('img')).toBeNull();
    expect((window as unknown as { __pwn?: number }).__pwn).toBeUndefined();
  });

  it('keeps a very long title usable: the button name carries it and the layout node exists once', async () => {
    const title = 'T'.repeat(200);
    await open(snapshot({ entries: [entry({ title })], unreadCount: 1 }));
    expect(await screen.findByRole('button', { name: `Dismiss ${title}` })).toBeTruthy();
  });
});

describe('empty and access states', () => {
  it('shows an empty state and no Clear all action when nothing is listed', async () => {
    await open(snapshot({ entries: [], unreadCount: 0 }));
    expect(await screen.findByText('No notifications')).toBeTruthy();
    const clear = screen.queryByRole('button', { name: 'Clear all' }) as HTMLButtonElement | null;
    expect(clear === null || clear.disabled).toBe(true);
    expect(screen.queryByRole('button', { name: /^Dismiss / })).toBeNull();
  });

  it('explains missing notification access while still listing JasonShell notifications', async () => {
    await open(snapshot({
      access: 'denied',
      entries: [entry({ id: 'js:2', source: 'jasonshell', appName: 'JasonShell', title: 'deploy failed', body: '' })],
      unreadCount: 1
    }));
    expect(await screen.findByText('deploy failed')).toBeTruthy();
    expect(screen.getByText('Windows notifications need notification access; JasonShell notifications still appear here')).toBeTruthy();
  });

  it('does not show the access explanation when access is granted', async () => {
    await open();
    await screen.findByText('Standup moved');
    expect(screen.queryByText(/need notification access/)).toBeNull();
  });

  it('explains access that is unavailable (no package identity) the same way', async () => {
    await open(snapshot({ access: 'unavailable', entries: [], unreadCount: 0 }));
    expect(await screen.findByText(/need notification access/)).toBeTruthy();
    expect(screen.getByText('No notifications')).toBeTruthy();
  });

  it('shows a status message instead of a list when the feed reports a failure', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    server.fail('notification-center', 'failed');
    await open();
    expect(await screen.findByText('Notifications unavailable')).toBeTruthy();
    expect(screen.queryByRole('button', { name: /^Dismiss / })).toBeNull();
  });
});

describe('actions', () => {
  it('Dismiss sends the entry id and leaves removal to the next frame', async () => {
    await open();
    await fireEvent.click(await screen.findByRole('button', { name: 'Dismiss Lunch?' }));
    await waitFor(() => expect(calls('dismiss_notification')).toHaveLength(1));
    expect(args('dismiss_notification')).toEqual([{ id: 'win:Teams:2' }]);
    expect(screen.getByText('Lunch?')).toBeTruthy();
    server.publish('notification-center', snapshot({ entries: [entry()], unreadCount: 1 }));
    await waitFor(() => expect(screen.queryByText('Lunch?')).toBeNull());
  });

  it('Clear all sends exactly one clear command', async () => {
    await open();
    await fireEvent.click(await screen.findByRole('button', { name: 'Clear all' }));
    await waitFor(() => expect(calls('clear_notifications')).toHaveLength(1));
    expect(args('clear_notifications')[0] ?? {}).toEqual({});
  });

  it('a failing dismiss keeps the entry and does not throw an unhandled rejection', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    ipc = createMockIpc({
      dismiss_notification: () => { throw { code: 'notFound', message: 'gone' }; }
    } as never, { strict: false });
    tauriMocks().invoke.mockImplementation(server.wrap(ipc.invoke as never, 'notification-center'));
    await open();
    await fireEvent.click(await screen.findByRole('button', { name: 'Dismiss Standup moved' }));
    await waitFor(() => expect(calls('dismiss_notification')).toHaveLength(1));
    expect(screen.getByText('Standup moved')).toBeTruthy();
  });
});

describe('Do Not Disturb', () => {
  const toggle = () => screen.getByRole('switch', { name: 'Do not disturb' });

  it('reflects the frame and shows the Focus Assist state', async () => {
    await open(snapshot({ doNotDisturb: true, focusAssist: 'quietHours' }));
    await screen.findByText('Standup moved');
    expect(toggle().getAttribute('aria-checked')).toBe('true');
    expect(screen.getByText('Focus Assist: quiet hours')).toBeTruthy();
  });

  it('is off by default and says Focus Assist is off', async () => {
    await open();
    await screen.findByText('Standup moved');
    expect(toggle().getAttribute('aria-checked')).toBe('false');
    expect(screen.getByText('Focus Assist is off')).toBeTruthy();
  });

  it('sends the requested state and only changes after the next frame', async () => {
    await open();
    await screen.findByText('Standup moved');
    await fireEvent.click(toggle());
    await waitFor(() => expect(args('set_do_not_disturb')).toEqual([{ enabled: true }]));
    expect(toggle().getAttribute('aria-checked')).toBe('false');
    server.publish('notification-center', snapshot({ doNotDisturb: true }));
    await waitFor(() => expect(toggle().getAttribute('aria-checked')).toBe('true'));
    await fireEvent.click(toggle());
    await waitFor(() => expect(args('set_do_not_disturb')).toEqual([{ enabled: true }, { enabled: false }]));
  });
});

describe('read state', () => {
  it('opening marks everything read', async () => {
    await open();
    await screen.findByText('Standup moved');
    await waitFor(() => expect(calls('mark_notifications_read').length).toBeGreaterThanOrEqual(1));
  });

  it('does not mark read while there is nothing unread (no command loop)', async () => {
    await open(snapshot({ entries: [], unreadCount: 0 }));
    await screen.findByText('No notifications');
    await new Promise((resolve) => setTimeout(resolve, 50));
    expect(calls('mark_notifications_read').length).toBeLessThanOrEqual(1);
  });

  it('marks again when an entry arrives while the flyout is open', async () => {
    await open();
    await screen.findByText('Standup moved');
    await waitFor(() => expect(calls('mark_notifications_read').length).toBeGreaterThanOrEqual(1));
    const before = calls('mark_notifications_read').length;
    server.publish('notification-center', snapshot({ entries: [entry({ id: 'win:Mail:3', appName: 'Mail', title: 'Fresh', body: '' }), entry()], unreadCount: 1 }));
    await screen.findByText('Fresh');
    await waitFor(() => expect(calls('mark_notifications_read').length).toBeGreaterThan(before));
  });
});

describe('keyboard and semantics', () => {
  it('Escape asks the shell to hide the flyout; other keys do not', async () => {
    await open();
    await screen.findByText('Standup moved');
    await fireEvent.keyDown(dialog(), { key: 'a' });
    expect(calls('hide_notification_center')).toHaveLength(0);
    await fireEvent.keyDown(dialog(), { key: 'Escape' });
    await waitFor(() => expect(calls('hide_notification_center')).toHaveLength(1));
  });

  it('every action is a native, enabled, keyboard-focusable control with an accessible name', async () => {
    await open();
    await screen.findByText('Standup moved');
    const controls = within(dialog()).getAllByRole('button');
    expect(controls.length).toBeGreaterThanOrEqual(4);
    for (const control of controls) {
      expect((control as HTMLButtonElement).disabled).toBe(false);
      expect(control.tabIndex).toBeGreaterThanOrEqual(0);
      expect((control.getAttribute('aria-label') ?? control.textContent ?? '').trim().length).toBeGreaterThan(0);
    }
    const dismiss = screen.getByRole('button', { name: 'Dismiss Standup moved' });
    dismiss.focus();
    expect(document.activeElement).toBe(dismiss);
    expect(dismiss.tagName).toBe('BUTTON');
    const toggle = screen.getByRole('switch', { name: 'Do not disturb' });
    expect(toggle.tabIndex).toBeGreaterThanOrEqual(0);
  });

  it('puts the Do not disturb switch before the entries in tab order', async () => {
    await open();
    await screen.findByText('Standup moved');
    const order = Array.from(dialog().querySelectorAll<HTMLElement>('button, [role="switch"], input, [tabindex]'));
    const toggle = order.findIndex((el) => el.getAttribute('role') === 'switch' || el.getAttribute('aria-label') === 'Do not disturb');
    const firstDismiss = order.findIndex((el) => /^Dismiss /.test(el.getAttribute('aria-label') ?? el.textContent ?? ''));
    expect(toggle).toBeGreaterThanOrEqual(0);
    expect(firstDismiss).toBeGreaterThan(toggle);
  });
});

// ---------------------------------------------------------------------------------------------------------------------
// B5 dense rows, hover/focus dismiss, close button, icons, unread emphasis (concepts B5 in
// docs/mockups/notification-bell-and-center-mockups.html). jsdom has no :hover, so the hover reveal itself is asserted in
// tests/browser/specs/notification-center.spec.mjs; here the DOM contract that makes it possible is pinned.
const rowExpands = () => Array.from(dialog().querySelectorAll<HTMLButtonElement>('button[aria-expanded]'));
// The expand control is its own button labelled `Details for <title>`; the row's main area is `.notification-entry-open`.
const rowExpand = (title: string) => {
  const found = rowExpands().find((button) => button.getAttribute('aria-label') === `Details for ${title}`);
  if (!found) throw new Error(`no row toggle for ${title}`);
  return found;
};
const rowOpen = (title: string) => {
  const found = Array.from(dialog().querySelectorAll<HTMLButtonElement>('button.notification-entry-open')).find((button) => (button.textContent ?? '').includes(title));
  if (!found) throw new Error(`no open button for ${title}`);
  return found;
};
const rowOpens = () => Array.from(dialog().querySelectorAll<HTMLButtonElement>('button.notification-entry-open'));

describe('dense rows (B5)', () => {
  it('lists every entry as one collapsed row with a native aria-expanded toggle', async () => {
    await open();
    await screen.findByText('Standup moved');
    const toggles = rowExpands();
    expect(toggles).toHaveLength(3);
    for (const toggle of toggles) {
      expect(toggle.tagName).toBe('BUTTON');
      expect(toggle.getAttribute('aria-expanded')).toBe('false');
      expect((toggle.getAttribute('aria-label') ?? '').startsWith('Details for ')).toBe(true);
    }
    expect(rowOpen('Lunch?').textContent).toMatch(/6m/);
  });

  it('clicking a row expands only that row in place and shows the body; clicking again collapses it', async () => {
    await open();
    await screen.findByText('Standup moved');
    const lunch = rowExpand('Lunch?');
    await fireEvent.click(lunch);
    expect(lunch.getAttribute('aria-expanded')).toBe('true');
    expect(rowExpand('Standup moved').getAttribute('aria-expanded')).toBe('false');
    expect(rowExpand('build finished').getAttribute('aria-expanded')).toBe('false');
    expect(within(dialog()).getAllByText('Anyone').length).toBeGreaterThanOrEqual(1);
    expect(calls('dismiss_notification')).toHaveLength(0);
    await fireEvent.click(lunch);
    expect(lunch.getAttribute('aria-expanded')).toBe('false');
  });

  it('Enter and Space on a focused expand button toggle it', async () => {
    const user = userEvent.setup();
    await open();
    await screen.findByText('Standup moved');
    const standup = rowExpand('Standup moved');
    standup.focus();
    await user.keyboard('{Enter}');
    expect(standup.getAttribute('aria-expanded')).toBe('true');
    await user.keyboard(' ');
    expect(standup.getAttribute('aria-expanded')).toBe('false');
  });

  it('ArrowDown / ArrowUp move focus between row open buttons and stop at the ends', async () => {
    await open();
    await screen.findByText('Standup moved');
    const [first, second, third] = rowOpens();
    first.focus();
    await fireEvent.keyDown(first, { key: 'ArrowDown' });
    expect(document.activeElement).toBe(second);
    await fireEvent.keyDown(second, { key: 'ArrowDown' });
    expect(document.activeElement).toBe(third);
    await fireEvent.keyDown(third, { key: 'ArrowDown' });
    expect(document.activeElement).toBe(third);
    await fireEvent.keyDown(third, { key: 'ArrowUp' });
    expect(document.activeElement).toBe(second);
    first.focus();
    await fireEvent.keyDown(first, { key: 'ArrowUp' });
    expect(document.activeElement).toBe(first);
    expect(calls('hide_notification_center')).toHaveLength(0);
  });

  it('arrow keys never expand or collapse a row', async () => {
    await open();
    await screen.findByText('Standup moved');
    const [first] = rowOpens();
    first.focus();
    await fireEvent.keyDown(first, { key: 'ArrowDown' });
    for (const toggle of rowExpands()) expect(toggle.getAttribute('aria-expanded')).toBe('false');
  });

  it('keeps a row expanded across an unrelated frame and drops it with its entry', async () => {
    await open();
    await screen.findByText('Standup moved');
    await fireEvent.click(rowExpand('Standup moved'));
    server.publish('notification-center', snapshot({ doNotDisturb: true }));
    await waitFor(() => expect(screen.getByRole('switch', { name: 'Do not disturb' }).getAttribute('aria-checked')).toBe('true'));
    expect(rowExpand('Standup moved').getAttribute('aria-expanded')).toBe('true');
    server.publish('notification-center', snapshot({ entries: [entry({ id: 'win:Teams:2', title: 'Lunch?', body: 'Anyone' })], unreadCount: 0 }));
    await waitFor(() => expect(rowExpands()).toHaveLength(1));
    expect(rowExpand('Lunch?').getAttribute('aria-expanded')).toBe('false');
  });
});

describe('unread emphasis', () => {
  const unreadFlag = (title: string) => rowExpand(title).closest('[data-unread]') !== null;

  it('flags exactly the newest unreadCount entries', async () => {
    await open(snapshot({ unreadCount: 2 }));
    await screen.findByText('Standup moved');
    expect(unreadFlag('Standup moved')).toBe(true);
    expect(unreadFlag('Lunch?')).toBe(true);
    expect(unreadFlag('build finished')).toBe(false);
  });

  it('flags nothing when nothing is unread', async () => {
    await open(snapshot({ unreadCount: 0 }));
    await screen.findByText('Standup moved');
    expect(dialog().querySelector('[data-unread]')).toBeNull();
  });

  it('keeps the as-opened emphasis after mark-read zeroes the count', async () => {
    await open(snapshot({ unreadCount: 2 }));
    await screen.findByText('Standup moved');
    await waitFor(() => expect(calls('mark_notifications_read').length).toBeGreaterThanOrEqual(1));
    server.publish('notification-center', snapshot({ unreadCount: 0 }));
    await waitFor(() => expect(dialog().querySelector('[data-unread]')).not.toBeNull());
    await new Promise((resolve) => setTimeout(resolve, 30));
    expect(unreadFlag('Standup moved')).toBe(true);
    expect(unreadFlag('Lunch?')).toBe(true);
    expect(unreadFlag('build finished')).toBe(false);
  });
});

describe('hover and focus dismiss', () => {
  it('each row owns its Dismiss button as a sibling of the toggle, never nested inside it', async () => {
    await open();
    await screen.findByText('Standup moved');
    for (const title of ['Standup moved', 'Lunch?', 'build finished']) {
      const toggle = rowExpand(title);
      const dismiss = screen.getByRole('button', { name: `Dismiss ${title}` });
      expect(toggle.contains(dismiss)).toBe(false);
      const row = toggle.closest('li');
      expect(row, title).not.toBeNull();
      expect(row!.contains(dismiss)).toBe(true);
      expect(row!.querySelectorAll('[data-dismiss-id]')).toHaveLength(1);
    }
  });

  it('Dismiss still sends the exact id from a collapsed and from an expanded row', async () => {
    await open();
    await screen.findByText('Standup moved');
    await fireEvent.click(screen.getByRole('button', { name: 'Dismiss Lunch?' }));
    await waitFor(() => expect(calls('dismiss_notification')).toHaveLength(1));
    await fireEvent.click(rowExpand('Standup moved'));
    const dismiss = within(rowExpand('Standup moved').closest('li')!).getAllByRole('button', { name: 'Dismiss Standup moved' });
    await fireEvent.click(dismiss[0]);
    await waitFor(() => expect(calls('dismiss_notification')).toHaveLength(2));
    expect(args('dismiss_notification')).toEqual([{ id: 'win:Teams:2' }, { id: 'win:Teams:1' }]);
  });

  it('clicking Dismiss does not toggle the row', async () => {
    await open();
    await screen.findByText('Standup moved');
    await fireEvent.click(screen.getByRole('button', { name: 'Dismiss Lunch?' }));
    expect(rowExpand('Lunch?').getAttribute('aria-expanded')).toBe('false');
  });
});

describe('close button', () => {
  it('has a Close notifications button that asks the shell to hide the flyout', async () => {
    await open();
    await screen.findByText('Standup moved');
    const close = within(dialog()).getByRole('button', { name: 'Close notifications' });
    expect(close.tagName).toBe('BUTTON');
    expect((close as HTMLButtonElement).disabled).toBe(false);
    expect(close.closest('header')).not.toBeNull();
    await fireEvent.click(close);
    await waitFor(() => expect(calls('hide_notification_center')).toHaveLength(1));
    expect(args('hide_notification_center')[0] ?? {}).toEqual({});
  });

  it('is present even in the empty and unavailable states', async () => {
    await open(snapshot({ entries: [], unreadCount: 0 }));
    await screen.findByText('No notifications');
    expect(within(dialog()).getByRole('button', { name: 'Close notifications' })).toBeTruthy();
  });

  it('leaves the Do not disturb switch working', async () => {
    await open();
    await screen.findByText('Standup moved');
    await fireEvent.click(screen.getByRole('switch', { name: 'Do not disturb' }));
    await waitFor(() => expect(args('set_do_not_disturb')).toEqual([{ enabled: true }]));
    expect(calls('hide_notification_center')).toHaveLength(0);
  });
});

describe('app icons', () => {
  const rowOf = (title: string) => rowExpand(title).closest('li')!;

  it('renders the entry icon url as an image inside its row, decorative, one per row', async () => {
    await open();
    await screen.findByText('Standup moved');
    const img = rowOf('Standup moved').querySelector('img');
    expect(img).not.toBeNull();
    expect(img!.getAttribute('src')).toBe(TEAMS_ICON);
    expect(img!.getAttribute('alt')).toBe('');
    expect(rowOf('build finished').querySelector('img')!.getAttribute('src')).toBe(SHELL_ICON);
    expect(dialog().querySelectorAll('img')).toHaveLength(3);
    expect(rowOf('Standup moved').querySelector('[data-notification-icon-fallback]')).toBeNull();
  });

  it('shows an initial tile instead of an image when iconUrl is empty', async () => {
    await open(snapshot({ entries: [entry({ iconUrl: '', appName: 'teams' })], unreadCount: 0 }));
    await screen.findByText('Standup moved');
    const row = rowOf('Standup moved');
    expect(row.querySelector('img')).toBeNull();
    const tile = row.querySelector('[data-notification-icon-fallback]');
    expect(tile).not.toBeNull();
    expect(tile!.textContent?.trim()).toBe('T');
  });

  it('falls back to the initial tile when the url is not a valid icon url (never loads a foreign url)', async () => {
    await open(snapshot({ entries: [entry({ iconUrl: 'https://evil.example/x.png', appName: 'Mail' })], unreadCount: 0 }));
    await screen.findByText('Standup moved');
    const row = rowOf('Standup moved');
    expect(row.querySelector('img')).toBeNull();
    expect(row.querySelector('[data-notification-icon-fallback]')?.textContent?.trim()).toBe('M');
  });

  it('swaps to the tile when the image fails to load', async () => {
    await open();
    await screen.findByText('Standup moved');
    const img = rowOf('Standup moved').querySelector('img')!;
    await fireEvent.error(img);
    await waitFor(() => expect(rowOf('Standup moved').querySelector('img')).toBeNull());
    expect(rowOf('Standup moved').querySelector('[data-notification-icon-fallback]')?.textContent?.trim()).toBe('T');
  });

  it('a frame whose entry has no iconUrl is rejected whole (strict contract)', async () => {
    const { iconUrl: _dropped, ...bare } = entry();
    await open(snapshot({ entries: [bare] }));
    await new Promise((resolve) => setTimeout(resolve, 30));
    expect(screen.queryByText('Standup moved')).toBeNull();
  });
});
