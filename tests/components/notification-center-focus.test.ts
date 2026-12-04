import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { createFakeStateFeed, type FakeStateFeed } from '../support/mockStateFeed';
import { createMockEvents, createMockIpc } from '../support/mockIpc';
import { resetStateFeedsForTests } from '../../src/lib/stateFeed.svelte';
import { tauriMocks } from './setup';
import NotificationCenterSurface from '../../src/components/NotificationCenterSurface.svelte';

// PRD-32 review follow-up: focus moves into the flyout when it opens, and after a focused Dismiss the next entry's
// Dismiss button (else the previous one, else the Do not disturb switch) takes focus once the entry leaves.
const entry = (id: string, title: string) => ({ id, source: 'windows', appName: 'Teams', title, body: '', arrivedAtMs: Date.now() - 60_000, iconUrl: '' });
const snapshot = (entries: ReturnType<typeof entry>[]) => ({ access: 'granted', entries, unreadCount: 0, doNotDisturb: false, focusAssist: 'off' });
const A = entry('a', 'Alpha');
const B = entry('b', 'Bravo');
const C = entry('c', 'Charlie');

let server: FakeStateFeed;
let events = createMockEvents();

beforeEach(() => {
  resetStateFeedsForTests();
  server = createFakeStateFeed({ 'notification-center': snapshot([A, B, C]) });
  const ipc = createMockIpc({ dismiss_notification: () => undefined, clear_notifications: () => undefined } as never, { strict: false });
  events = createMockEvents();
  tauriMocks().invoke.mockImplementation(server.wrap(ipc.invoke as never, 'notification-center'));
  tauriMocks().listen.mockImplementation(events.listen);
});
afterEach(() => resetStateFeedsForTests());

async function open() {
  render(NotificationCenterSurface);
  await waitFor(() => expect(events.listenerCount('notification-center:open')).toBe(1));
  await events.emit('notification-center:open');
  await screen.findByText('Alpha');
}
const dismissOf = (title: string) => screen.getByRole('button', { name: `Dismiss ${title}` });

describe('notification center focus', () => {
  it('focuses the dialog when the flyout opens', async () => {
    await open();
    expect(document.activeElement).toBe(screen.getByRole('dialog', { name: 'Notifications' }));
  });

  it('moves focus to the next entry after a focused dismiss, then the previous, then the switch', async () => {
    await open();
    dismissOf('Bravo').focus();
    await fireEvent.click(dismissOf('Bravo'));
    server.publish('notification-center', snapshot([A, C]));
    await waitFor(() => expect(document.activeElement).toBe(dismissOf('Charlie')));

    await fireEvent.click(dismissOf('Charlie'));
    server.publish('notification-center', snapshot([A]));
    await waitFor(() => expect(document.activeElement).toBe(dismissOf('Alpha')));

    await fireEvent.click(dismissOf('Alpha'));
    server.publish('notification-center', snapshot([]));
    await waitFor(() => expect(document.activeElement).toBe(screen.getByRole('switch', { name: 'Do not disturb' })));
  });

  it('leaves focus alone while the dismissed entry is still listed', async () => {
    await open();
    dismissOf('Alpha').focus();
    await fireEvent.click(dismissOf('Alpha'));
    server.publish('notification-center', snapshot([A, B, C]));
    await new Promise((resolve) => setTimeout(resolve, 30));
    expect(document.activeElement).toBe(dismissOf('Alpha'));
  });
});
