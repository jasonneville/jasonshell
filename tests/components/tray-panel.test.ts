import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { createFakeStateFeed, type FakeStateFeed } from '../support/mockStateFeed';
import { createMockEvents, createMockIpc } from '../support/mockIpc';
import { resetStateFeedsForTests } from '../../src/lib/stateFeed.svelte';
import { tauriMocks } from './setup';
import TrayPanelSurface from '../../src/components/TrayPanelSurface.svelte';

// The icon list is the Rust `tray-icons` feed: subscribed while the panel is open, refreshed by Rust after
// every icon invoke, never read while hidden.
const icons = [
  { id: 'a', commandId: 1, index: 0, label: 'Volume', iconUrl: 'http://icon.localhost/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa' },
  { id: 'b', commandId: 2, index: 1, label: '', iconUrl: '' },
];
let ipc = createMockIpc();
let events = createMockEvents();
let server: FakeStateFeed;

beforeEach(() => {
  resetStateFeedsForTests();
  server = createFakeStateFeed({ 'tray-icons': icons });
  ipc = createMockIpc({
    invoke_system_tray_icon: () => undefined,
    hide_tray_panel: () => undefined,
  }, { strict: false });
  events = createMockEvents();
  const tauri = tauriMocks();
  tauri.invoke.mockImplementation(server.wrap(ipc.invoke as never, 'tray-panel'));
  tauri.listen.mockImplementation(events.listen);
});

async function open() {
  render(TrayPanelSurface);
  await waitFor(() => expect(events.listenerCount('tray-panel:open')).toBe(1));
  await events.emit('tray-panel:open');
}

it('subscribes only after the panel is opened, using a fallback label for unnamed icons', async () => {
  render(TrayPanelSurface);
  await waitFor(() => expect(events.listenerCount('tray-panel:open')).toBe(1));
  expect(server.subscribeCalls).toHaveLength(0);
  expect(screen.getByRole('dialog', { name: 'Notification area icons' })).toBeTruthy();
  await events.emit('tray-panel:open');
  expect(await screen.findByRole('button', { name: 'Volume' })).toBeTruthy();
  expect(screen.getByRole('button', { name: 'Notification area icon 2' })).toBeTruthy();
});

it('shows an empty state when the notification area has no icons', async () => {
  server.publish('tray-icons', []);
  await open();
  expect(await screen.findByText('No notification icons are currently available.')).toBeTruthy();
});

it('reports an unavailable notification area without throwing', async () => {
  vi.spyOn(console, 'error').mockImplementation(() => {});
  server.fail('tray-icons', 'failed');
  await open();
  expect((await screen.findByRole('alert')).textContent).toContain('Notification area is unavailable');
});

it('left click sends a left-button invoke for that icon; the refreshed list arrives from the feed', async () => {
  await open();
  await fireEvent.click(await screen.findByRole('button', { name: 'Volume' }));
  await waitFor(() => expect(ipc.callsOf('invoke_system_tray_icon')).toHaveLength(1));
  expect(ipc.argsOf('invoke_system_tray_icon')).toEqual([{ request: { id: 'a', button: 'left' } }]);
  server.publish('tray-icons', [icons[1]]);
  await waitFor(() => expect(screen.queryByRole('button', { name: 'Volume' })).toBeNull());
  expect(ipc.calls.filter((call) => call.command.startsWith('list_'))).toHaveLength(0);
});

it('right click and the keyboard context-menu key send a right-button invoke', async () => {
  await open();
  const button = await screen.findByRole('button', { name: 'Volume' });
  await fireEvent.contextMenu(button);
  await waitFor(() => expect(ipc.callsOf('invoke_system_tray_icon')).toHaveLength(1));
  await fireEvent.keyDown(await screen.findByRole('button', { name: 'Volume' }), { key: 'F10', shiftKey: true });
  await waitFor(() => expect(ipc.callsOf('invoke_system_tray_icon')).toHaveLength(2));
  expect(ipc.argsOf('invoke_system_tray_icon').map((args) => (args.request as { button: string }).button)).toEqual(['right', 'right']);
});

it('a failed invoke shows an error but keeps the panel usable', async () => {
  vi.spyOn(console, 'error').mockImplementation(() => {});
  ipc.on('invoke_system_tray_icon', () => { throw new Error('denied'); });
  await open();
  await fireEvent.click(await screen.findByRole('button', { name: 'Volume' }));
  expect((await screen.findByText(/Tray icon action failed/)).closest('[role="alert"]')).not.toBeNull();
  expect((screen.getByRole('button', { name: 'Volume' }) as HTMLButtonElement).disabled).toBe(false);
});

it('Escape and the close button hide the panel and release the feed', async () => {
  await open();
  await screen.findByRole('button', { name: 'Volume' });
  await fireEvent.keyDown(window, { key: 'Escape' });
  await waitFor(() => expect(ipc.callsOf('hide_tray_panel')).toHaveLength(1));
  await waitFor(() => expect(server.subscribers('tray-icons')).toEqual([]));
  await fireEvent.click(screen.getByRole('button', { name: 'Close notification area icons' }));
  await waitFor(() => expect(ipc.callsOf('hide_tray_panel')).toHaveLength(2));
});

it('reopening keeps the last icons on screen: no loading flash, and an error frame older than what is shown never replaces it', async () => {
  await open();
  await screen.findByRole('button', { name: 'Volume' });
  const owner = server.owner('tray-icons', 'tray-panel')!;
  const key = server.position('tray-icons');
  await events.emit('tray-panel:closed');
  await events.emit('tray-panel:open');
  expect(screen.queryByText('Loading notification icons…')).toBeNull();
  expect(screen.getByRole('button', { name: 'Volume' })).toBeTruthy();
  await waitFor(() => expect(server.subscribers('tray-icons')).toHaveLength(1));
  // An error produced before the snapshot the panel already shows (delivered late) is dropped by the feed.
  const current = server.owner('tray-icons', 'tray-panel')!;
  expect(current).toBeGreaterThan(owner);
  server.pushRaw('tray-icons', { kind: 'error', code: 'failed', epoch: key.epoch, version: key.version - 1 } as never, 'tray-panel');
  await new Promise((resolve) => setTimeout(resolve, 20));
  expect(screen.queryByRole('alert')).toBeNull();
  expect(screen.getByRole('button', { name: 'Volume' })).toBeTruthy();
});

it('closing and unmounting release the feed, and a late frame after unmount changes nothing', async () => {
  const view = render(TrayPanelSurface);
  await waitFor(() => expect(events.listenerCount('tray-panel:open')).toBe(1));
  await events.emit('tray-panel:open');
  await screen.findByRole('button', { name: 'Volume' });
  view.unmount();
  await waitFor(() => expect(server.subscribers('tray-icons')).toEqual([]));
  expect(() => server.publish('tray-icons', [])).not.toThrow();
});

it('the native close path (tray-panel:closed) releases the feed, and a reopen is fresh: new owner, newest list', async () => {
  await open();
  await screen.findByRole('button', { name: 'Volume' });
  const firstOwner = server.owner('tray-icons', 'tray-panel')!;
  // Native closes the panel (outside click, focus loss): the renderer never called hide itself.
  await events.emit('tray-panel:closed');
  await waitFor(() => expect(server.subscribers('tray-icons')).toEqual([]));
  expect(server.unsubscribeCalls.at(-1)).toMatchObject({ topic: 'tray-icons', owner: firstOwner, removed: true });
  expect(ipc.callsOf('hide_tray_panel')).toHaveLength(0);
  // The list changes while nobody listens: it costs Rust nothing, and the next open reads it fresh.
  server.publish('tray-icons', [icons[1], { id: 'c', commandId: 3, index: 2, label: 'Network', iconUrl: '' }]);
  await events.emit('tray-panel:open');
  expect(await screen.findByRole('button', { name: 'Network' })).toBeTruthy();
  expect(screen.queryByRole('button', { name: 'Volume' })).toBeNull();
  expect(server.subscribeCalls).toHaveLength(2);
  expect(server.owner('tray-icons', 'tray-panel')).toBeGreaterThan(firstOwner);
});

it('an open that follows a missed closed event still subscribes afresh instead of trusting the old subscription', async () => {
  await open();
  await screen.findByRole('button', { name: 'Volume' });
  const firstOwner = server.owner('tray-icons', 'tray-panel')!;
  await events.emit('tray-panel:open');
  await waitFor(() => expect(server.subscribeCalls).toHaveLength(2));
  expect(server.owner('tray-icons', 'tray-panel')).toBeGreaterThan(firstOwner);
  expect(server.subscribers('tray-icons')).toHaveLength(1);
});

describe('hover relay to the top bar', () => {
  const dispatch = (el: Element | Window, type: string) => el.dispatchEvent(new MouseEvent(type));
  const relayed = () => tauriMocks().emitTo.mock.calls.filter(([target, event]) => target === 'top-bar' && event === 'tray-panel:hover').map(([, , payload]) => (payload as { state: string }).state);

  it('pointerenter reports enter; leave reports leave only while the window is unfocused', async () => {
    await open();
    const panel = await screen.findByRole('dialog', { name: 'Notification area icons' });
    const focus = vi.spyOn(document, 'hasFocus').mockReturnValue(false);
    dispatch(panel, 'pointerenter');
    dispatch(panel, 'pointerleave');
    await waitFor(() => expect(relayed()).toEqual(['enter', 'leave']));
    focus.mockReturnValue(true);
    dispatch(panel, 'pointerleave');
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(relayed()).toEqual(['enter', 'leave']);
    focus.mockRestore();
  });

  it('pointerdown inside the panel and window focus report pin', async () => {
    await open();
    const panel = await screen.findByRole('dialog', { name: 'Notification area icons' });
    dispatch(panel, 'pointerdown');
    await waitFor(() => expect(relayed()).toEqual(['pin']));
    const focus = vi.spyOn(document, 'hasFocus').mockReturnValue(true);
    dispatch(window, 'focus');
    await waitFor(() => expect(relayed()).toEqual(['pin', 'pin']));
    focus.mockRestore();
  });
});
