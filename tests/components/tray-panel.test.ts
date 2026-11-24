import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { beforeEach, expect, it, vi } from 'vitest';
import { createMockEvents, createMockIpc } from '../support/mockIpc';
import { tauriMocks } from './setup';
import TrayPanelSurface from '../../src/components/TrayPanelSurface.svelte';

const icons = [
  { id: 'a', commandId: 1, index: 0, label: 'Volume', iconUrl: 'http://icon.localhost/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa' },
  { id: 'b', commandId: 2, index: 1, label: '', iconUrl: '' },
];
let ipc = createMockIpc();
let events = createMockEvents();

beforeEach(() => {
  ipc = createMockIpc({
    list_system_tray_icons: () => icons,
    invoke_system_tray_icon: () => undefined,
    hide_tray_panel: () => undefined,
  });
  events = createMockEvents();
  const tauri = tauriMocks();
  tauri.invoke.mockImplementation(ipc.invoke);
  tauri.listen.mockImplementation(events.listen);
});

async function open() {
  render(TrayPanelSurface);
  await waitFor(() => expect(events.listenerCount('tray-panel:open')).toBe(1));
  await events.emit('tray-panel:open');
}

it('lists icons only after the panel is opened, using a fallback label for unnamed icons', async () => {
  render(TrayPanelSurface);
  await waitFor(() => expect(events.listenerCount('tray-panel:open')).toBe(1));
  expect(ipc.callsOf('list_system_tray_icons')).toHaveLength(0);
  expect(screen.getByRole('dialog', { name: 'Notification area icons' })).toBeTruthy();
  await events.emit('tray-panel:open');
  expect(await screen.findByRole('button', { name: 'Volume' })).toBeTruthy();
  expect(screen.getByRole('button', { name: 'Notification area icon 2' })).toBeTruthy();
});

it('shows an empty state when the notification area has no icons', async () => {
  ipc.on('list_system_tray_icons', () => []);
  await open();
  expect(await screen.findByText('No notification icons are currently available.')).toBeTruthy();
});

it('reports an unavailable notification area without throwing', async () => {
  vi.spyOn(console, 'error').mockImplementation(() => {});
  ipc.on('list_system_tray_icons', () => { throw new Error('explorer gone'); });
  await open();
  expect((await screen.findByRole('alert')).textContent).toContain('Notification area is unavailable');
});

it('left click sends a left-button invoke for that icon and refreshes the list', async () => {
  await open();
  await fireEvent.click(await screen.findByRole('button', { name: 'Volume' }));
  await waitFor(() => expect(ipc.callsOf('list_system_tray_icons')).toHaveLength(2));
  expect(ipc.argsOf('invoke_system_tray_icon')).toEqual([{ request: { id: 'a', button: 'left' } }]);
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

it('Escape and the close button hide the panel', async () => {
  await open();
  await screen.findByRole('button', { name: 'Volume' });
  await fireEvent.keyDown(window, { key: 'Escape' });
  await waitFor(() => expect(ipc.callsOf('hide_tray_panel')).toHaveLength(1));
  await fireEvent.click(screen.getByRole('button', { name: 'Close notification area icons' }));
  await waitFor(() => expect(ipc.callsOf('hide_tray_panel')).toHaveLength(2));
});
