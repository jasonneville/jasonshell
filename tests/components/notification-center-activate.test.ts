import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { createFakeStateFeed, type FakeStateFeed } from '../support/mockStateFeed';
import { createMockEvents, createMockIpc } from '../support/mockIpc';
import { resetStateFeedsForTests } from '../../src/lib/stateFeed.svelte';
import { resetIconFailures } from '../../src/lib/iconFailures.svelte';
import { tauriMocks } from './setup';
import NotificationCenterSurface from '../../src/components/NotificationCenterSurface.svelte';

// Notification center follow-ups (RED until implemented).
// Feature A, click to open the source:
//  * each row's main area is `button.notification-entry-open` (icon, title, snippet, time). Click / Enter / Space sends
//    `activate_notification { id }`. No optimistic removal and no renderer-side hide (Rust hides with Reason::Activation).
//    A failing call is console.error-logged and the entry stays.
//  * expansion is a separate sibling `button.notification-entry-expand` (aria-expanded, aria-label `Details for <title>`),
//    NOT nested in the open button. `.notification-entry-toggle` no longer exists.
//  * ArrowRight on a row's open button expands it, ArrowLeft collapses it; ArrowUp / ArrowDown move focus between the
//    `.notification-entry-open` buttons (no wrap).
// Feature B, hide when the user empties the list: after the user's Dismiss (last entry) or Clear all, the next frame with zero
// entries makes the flyout send `hide_notification_center` exactly once. Never for: a dismiss that leaves entries, an entry
// that arrived meanwhile, an emptying the user did not cause (poller reconcile, activation), a failed call, or a flyout that
// opened with no entries.
const entry = (over: Record<string, unknown> = {}) => ({
  id: 'win:Teams:1', source: 'windows', appName: 'Teams', title: 'Standup moved', body: 'Now at 10:30', arrivedAtMs: Date.now() - 5 * 60_000, iconUrl: '', ...over
});
const A = entry({ id: 'a', title: 'Alpha', body: 'alpha body' });
const B = entry({ id: 'b', title: 'Bravo', body: 'bravo body' });
const C = entry({ id: 'js:3', source: 'jasonshell', appName: 'JasonShell', title: 'Charlie', body: '' });
const snapshot = (entries: unknown[], over: Record<string, unknown> = {}) => ({
  access: 'granted', entries, unreadCount: 0, doNotDisturb: false, focusAssist: 'off', ...over
});

let ipc = createMockIpc();
let events = createMockEvents();
let server: FakeStateFeed;

function install(handlers: Record<string, unknown> = {}, initial: unknown[] = [A, B, C]) {
  resetStateFeedsForTests();
  server = createFakeStateFeed({ 'notification-center': snapshot(initial) });
  const base = {
    dismiss_notification: () => undefined,
    clear_notifications: () => undefined,
    mark_notifications_read: () => undefined,
    hide_notification_center: () => undefined,
    ...handlers
  };
  // `activate_notification` is registered only once it exists in IPC_COMMANDS (mockIpc rejects unknown commands), so the
  // Feature B tests fail for their own reason before the command lands instead of all failing on registration.
  try {
    ipc = createMockIpc({ activate_notification: () => undefined, ...base } as never, { strict: false });
  } catch {
    ipc = createMockIpc(base as never, { strict: false });
  }
  events = createMockEvents();
  tauriMocks().invoke.mockImplementation(server.wrap(ipc.invoke as never, 'notification-center'));
  tauriMocks().listen.mockImplementation(events.listen);
}
beforeEach(() => install());
afterEach(() => {
  vi.restoreAllMocks();
  resetIconFailures();
  resetStateFeedsForTests();
});

const calls = (command: string) => ipc.callsOf(command as never);
const args = (command: string) => ipc.argsOf(command as never);
const dialog = () => screen.getByRole('dialog', { name: 'Notifications' });
const publish = (entries: unknown[]) => server.publish('notification-center', snapshot(entries));
const openButtons = () => Array.from(dialog().querySelectorAll<HTMLButtonElement>('button.notification-entry-open'));
const openOf = (title: string) => {
  const found = openButtons().find((button) => (button.textContent ?? '').includes(title));
  if (!found) throw new Error(`no open button for ${title}`);
  return found;
};
const expandOf = (title: string) => screen.getByRole('button', { name: `Details for ${title}` });
const dismissOf = (title: string) => screen.getByRole('button', { name: `Dismiss ${title}` });

async function mount() {
  render(NotificationCenterSurface);
  await waitFor(() => expect(events.listenerCount('notification-center:open')).toBe(1));
  await events.emit('notification-center:open');
}
async function open() {
  await mount();
  await screen.findByText('Alpha');
}

describe('row structure: open button and separate expand button', () => {
  it('every row has one native open button with title and time, and no legacy toggle class', async () => {
    await open();
    expect(openButtons()).toHaveLength(3);
    for (const button of openButtons()) {
      expect(button.tagName).toBe('BUTTON');
      expect(button.getAttribute('type')).toBe('button');
      expect(button.hasAttribute('aria-expanded')).toBe(false);
    }
    expect(openOf('Alpha').textContent).toMatch(/5m/);
    expect(dialog().querySelector('.notification-entry-toggle')).toBeNull();
  });

  it('the expand button is a sibling, not nested in the open button, and carries aria-expanded plus the Details label', async () => {
    await open();
    for (const title of ['Alpha', 'Bravo', 'Charlie']) {
      const expand = expandOf(title);
      expect(expand.classList.contains('notification-entry-expand')).toBe(true);
      expect(expand.getAttribute('aria-expanded')).toBe('false');
      expect(openOf(title).contains(expand)).toBe(false);
      expect(expand.closest('li')).toBe(openOf(title).closest('li'));
    }
    expect(dialog().querySelectorAll('button[aria-expanded]')).toHaveLength(3);
  });

  it('the expand button toggles only its own row body and never activates or dismisses', async () => {
    await open();
    await fireEvent.click(expandOf('Alpha'));
    expect(expandOf('Alpha').getAttribute('aria-expanded')).toBe('true');
    expect(expandOf('Bravo').getAttribute('aria-expanded')).toBe('false');
    expect(within(dialog()).getAllByText('alpha body').length).toBeGreaterThanOrEqual(1);
    await fireEvent.click(expandOf('Alpha'));
    expect(expandOf('Alpha').getAttribute('aria-expanded')).toBe('false');
    expect(calls('activate_notification')).toHaveLength(0);
    expect(calls('dismiss_notification')).toHaveLength(0);
  });

  it('the expand button works with Enter and Space', async () => {
    const user = userEvent.setup();
    await open();
    expandOf('Bravo').focus();
    await user.keyboard('{Enter}');
    expect(expandOf('Bravo').getAttribute('aria-expanded')).toBe('true');
    await user.keyboard(' ');
    expect(expandOf('Bravo').getAttribute('aria-expanded')).toBe('false');
    expect(calls('activate_notification')).toHaveLength(0);
  });
});

describe('expand button aria-controls', () => {
  it('points at the body element only while the row is expanded', async () => {
    await open();
    const expand = expandOf('Alpha');
    expect(expand.hasAttribute('aria-controls')).toBe(false);
    await fireEvent.click(expand);
    const id = expandOf('Alpha').getAttribute('aria-controls');
    expect(id).toBeTruthy();
    const body = document.getElementById(id as string);
    expect(body).not.toBeNull();
    expect(dialog().contains(body)).toBe(true);
    expect(body?.textContent).toContain('alpha body');
    expect(expandOf('Bravo').hasAttribute('aria-controls')).toBe(false);
    await fireEvent.click(expandOf('Alpha'));
    expect(expandOf('Alpha').hasAttribute('aria-controls')).toBe(false);
    expect(id ? document.getElementById(id) : null).toBeNull();
  });

  it('gives different rows different body ids', async () => {
    await open();
    await fireEvent.click(expandOf('Alpha'));
    await fireEvent.click(expandOf('Bravo'));
    const a = expandOf('Alpha').getAttribute('aria-controls');
    const b = expandOf('Bravo').getAttribute('aria-controls');
    expect(a && b && a !== b).toBe(true);
    expect(document.getElementById(b as string)?.textContent).toContain('bravo body');
  });
});

describe('activate_notification', () => {
  it('clicking the open button sends exactly the entry id once', async () => {
    await open();
    await fireEvent.click(openOf('Bravo'));
    await waitFor(() => expect(calls('activate_notification')).toHaveLength(1));
    expect(args('activate_notification')).toEqual([{ id: 'b' }]);
  });

  it('a JasonShell row sends its js: id', async () => {
    await open();
    await fireEvent.click(openOf('Charlie'));
    await waitFor(() => expect(args('activate_notification')).toEqual([{ id: 'js:3' }]));
  });

  it('Enter and Space on the focused open button activate it', async () => {
    const user = userEvent.setup();
    await open();
    openOf('Alpha').focus();
    await user.keyboard('{Enter}');
    await waitFor(() => expect(calls('activate_notification')).toHaveLength(1));
    await user.keyboard(' ');
    await waitFor(() => expect(calls('activate_notification')).toHaveLength(2));
    expect(args('activate_notification')).toEqual([{ id: 'a' }, { id: 'a' }]);
  });

  it('does not remove the row optimistically and does not hide the flyout itself', async () => {
    await open();
    await fireEvent.click(openOf('Alpha'));
    await waitFor(() => expect(calls('activate_notification')).toHaveLength(1));
    expect(screen.getByText('Alpha')).toBeTruthy();
    expect(calls('hide_notification_center')).toHaveLength(0);
  });

  it('the Dismiss button does not activate', async () => {
    await open();
    await fireEvent.click(dismissOf('Alpha'));
    await waitFor(() => expect(calls('dismiss_notification')).toHaveLength(1));
    expect(calls('activate_notification')).toHaveLength(0);
  });

  it('a failing activation is logged, keeps the entry, and leaves the flyout usable', async () => {
    const error = vi.spyOn(console, 'error').mockImplementation(() => {});
    install({ activate_notification: () => { throw { code: 'notFound', message: 'gone' }; } });
    await open();
    await fireEvent.click(openOf('Alpha'));
    await waitFor(() => expect(error).toHaveBeenCalled());
    expect(screen.getByText('Alpha')).toBeTruthy();
    expect(calls('hide_notification_center')).toHaveLength(0);
    await fireEvent.click(openOf('Bravo'));
    await waitFor(() => expect(calls('activate_notification')).toHaveLength(2));
  });

  it('an activation that empties the list is not a user dismiss, so the renderer sends no hide', async () => {
    install({}, [A]);
    await mount();
    await screen.findByText('Alpha');
    await fireEvent.click(openOf('Alpha'));
    await waitFor(() => expect(calls('activate_notification')).toHaveLength(1));
    publish([]);
    await screen.findByText('No notifications');
    expect(calls('hide_notification_center')).toHaveLength(0);
  });
});

describe('keyboard navigation between rows', () => {
  it('ArrowDown / ArrowUp move focus between open buttons and stop at the ends', async () => {
    await open();
    const [first, second, third] = openButtons();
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
    expect(calls('activate_notification')).toHaveLength(0);
    expect(calls('hide_notification_center')).toHaveLength(0);
  });

  it('ArrowRight on an open button expands its row and ArrowLeft collapses it, without activating', async () => {
    await open();
    const alpha = openOf('Alpha');
    alpha.focus();
    await fireEvent.keyDown(alpha, { key: 'ArrowRight' });
    expect(expandOf('Alpha').getAttribute('aria-expanded')).toBe('true');
    expect(expandOf('Bravo').getAttribute('aria-expanded')).toBe('false');
    await fireEvent.keyDown(alpha, { key: 'ArrowRight' });
    expect(expandOf('Alpha').getAttribute('aria-expanded')).toBe('true');
    await fireEvent.keyDown(alpha, { key: 'ArrowLeft' });
    expect(expandOf('Alpha').getAttribute('aria-expanded')).toBe('false');
    await fireEvent.keyDown(alpha, { key: 'ArrowLeft' });
    expect(expandOf('Alpha').getAttribute('aria-expanded')).toBe('false');
    expect(calls('activate_notification')).toHaveLength(0);
  });

  it('arrow up/down never expand or collapse a row', async () => {
    await open();
    const [first] = openButtons();
    first.focus();
    await fireEvent.keyDown(first, { key: 'ArrowDown' });
    for (const expand of dialog().querySelectorAll('button[aria-expanded]')) expect(expand.getAttribute('aria-expanded')).toBe('false');
  });
});

describe('hide when the user empties the list', () => {
  const hides = () => calls('hide_notification_center');
  const settle = () => new Promise((resolve) => setTimeout(resolve, 40));

  it('dismissing the last entry hides once after the empty frame arrives, not before', async () => {
    install({}, [A]);
    await mount();
    await screen.findByText('Alpha');
    await fireEvent.click(dismissOf('Alpha'));
    await waitFor(() => expect(calls('dismiss_notification')).toHaveLength(1));
    await settle();
    expect(hides()).toHaveLength(0);
    publish([]);
    await waitFor(() => expect(hides()).toHaveLength(1));
    publish([]);
    await settle();
    expect(hides()).toHaveLength(1);
    expect(args('hide_notification_center')[0] ?? {}).toEqual({});
  });

  it('works when the empty frame lands before the dismiss call settles', async () => {
    let finish: () => void = () => {};
    install({ dismiss_notification: () => new Promise<void>((resolve) => { finish = resolve; }) }, [A]);
    await mount();
    await screen.findByText('Alpha');
    await fireEvent.click(dismissOf('Alpha'));
    await waitFor(() => expect(calls('dismiss_notification')).toHaveLength(1));
    publish([]);
    await screen.findByText('No notifications');
    finish();
    await waitFor(() => expect(hides()).toHaveLength(1));
  });

  it('dismissing the last of several entries one by one hides only after the final one', async () => {
    await open();
    await fireEvent.click(dismissOf('Alpha'));
    publish([B, C]);
    await waitFor(() => expect(screen.queryByText('Alpha')).toBeNull());
    await fireEvent.click(dismissOf('Bravo'));
    publish([C]);
    await waitFor(() => expect(screen.queryByText('Bravo')).toBeNull());
    await settle();
    expect(hides()).toHaveLength(0);
    await fireEvent.click(dismissOf('Charlie'));
    publish([]);
    await waitFor(() => expect(hides()).toHaveLength(1));
  });

  it('Clear all hides after the empty frame', async () => {
    await open();
    await fireEvent.click(screen.getByRole('button', { name: 'Clear all' }));
    await waitFor(() => expect(calls('clear_notifications')).toHaveLength(1));
    await settle();
    expect(hides()).toHaveLength(0);
    publish([]);
    await waitFor(() => expect(hides()).toHaveLength(1));
  });

  it('does not hide when the dismiss leaves other entries', async () => {
    await open();
    await fireEvent.click(dismissOf('Alpha'));
    publish([B, C]);
    await waitFor(() => expect(screen.queryByText('Alpha')).toBeNull());
    await settle();
    expect(hides()).toHaveLength(0);
  });

  it('does not hide when an entry arrived meanwhile (the frame is still non-empty)', async () => {
    install({}, [A]);
    await mount();
    await screen.findByText('Alpha');
    await fireEvent.click(dismissOf('Alpha'));
    publish([B]);
    await screen.findByText('Bravo');
    await settle();
    expect(hides()).toHaveLength(0);
  });

  it('a later emptying that the user did not cause (reconcile) does not hide, even after an earlier dismiss', async () => {
    install({}, [A, B]);
    await mount();
    await screen.findByText('Alpha');
    await fireEvent.click(dismissOf('Alpha'));
    publish([B]);
    await waitFor(() => expect(screen.queryByText('Alpha')).toBeNull());
    publish([]);
    await screen.findByText('No notifications');
    await settle();
    expect(hides()).toHaveLength(0);
  });

  it('does not hide when the list empties with no user action', async () => {
    await open();
    publish([]);
    await screen.findByText('No notifications');
    await settle();
    expect(hides()).toHaveLength(0);
  });

  it('does not hide when the dismiss call failed, even if the list empties afterwards', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    install({ dismiss_notification: () => { throw { code: 'notFound', message: 'gone' }; } }, [A]);
    await mount();
    await screen.findByText('Alpha');
    await fireEvent.click(dismissOf('Alpha'));
    await waitFor(() => expect(calls('dismiss_notification')).toHaveLength(1));
    await settle();
    publish([]);
    await screen.findByText('No notifications');
    await settle();
    expect(hides()).toHaveLength(0);
  });

  it('does not hide when Clear all failed', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    install({ clear_notifications: () => { throw { code: 'failed', message: 'nope' }; } });
    await mount();
    await screen.findByText('Alpha');
    await fireEvent.click(screen.getByRole('button', { name: 'Clear all' }));
    await waitFor(() => expect(calls('clear_notifications')).toHaveLength(1));
    await settle();
    publish([]);
    await screen.findByText('No notifications');
    await settle();
    expect(hides()).toHaveLength(0);
  });

  it('a flyout that opens with no entries stays open on its empty state', async () => {
    install({}, []);
    await mount();
    expect(await screen.findByText('No notifications')).toBeTruthy();
    await settle();
    expect(hides()).toHaveLength(0);
  });

  it('a user action in a previous opening does not hide a later opening that empties on its own', async () => {
    install({}, [A, B]);
    await mount();
    await screen.findByText('Alpha');
    await fireEvent.click(dismissOf('Alpha'));
    await events.emit('notification-center:closed');
    await events.emit('notification-center:open');
    publish([]);
    await screen.findByText('No notifications');
    await settle();
    expect(hides()).toHaveLength(0);
  });
});
