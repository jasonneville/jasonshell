import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { beforeEach, expect, it, vi } from 'vitest';
import { createMockEvents, createMockIpc } from '../support/mockIpc';
import { tauriMocks } from './setup';
import QuickLaunchPanelSurface from '../../src/components/QuickLaunchPanelSurface.svelte';

const rows = [
  { id: 'z', name: 'Zed', shortcutPath: 'C:\\pins\\Zed.lnk', targetPath: 'C:\\apps\\zed.exe', iconUrl: 'http://icon.localhost/11111111111111111111111111111111' },
  { id: 'a', name: 'Alpha', shortcutPath: 'C:\\pins\\Alpha.lnk', targetPath: null, iconUrl: 'http://icon.localhost/22222222222222222222222222222222' },
  { id: 'm', name: 'Mid', shortcutPath: 'C:\\pins\\Mid.lnk', targetPath: 'C:\\apps\\mid.exe', iconUrl: 'http://icon.localhost/33333333333333333333333333333333' },
];
let ipc = createMockIpc();
let events = createMockEvents();

beforeEach(() => {
  ipc = createMockIpc({
    select_quick_launch_panel: () => undefined,
    hide_quick_launch_panel: () => undefined,
    hide_quick_launch_panel_on_focus_loss: () => undefined,
    run_quick_launch_panel_as_admin: () => undefined,
  });
  events = createMockEvents();
  const tauri = tauriMocks();
  tauri.invoke.mockImplementation(ipc.invoke);
  tauri.listen.mockImplementation(events.listen);
});

async function open(nonce = 'n1') {
  render(QuickLaunchPanelSurface);
  await waitFor(() => expect(events.listenerCount('quick-launch-panel:open')).toBe(1));
  await events.emit('quick-launch-panel:open', { nonce, rows });
  await screen.findAllByRole('option');
}

it('shows an empty state until the shell opens the panel with rows', async () => {
  render(QuickLaunchPanelSurface);
  expect(screen.getByRole('dialog', { name: 'Quick Launch' })).toBeTruthy();
  expect(screen.getByText('No pinned Explorer launchers.')).toBeTruthy();
});

it('lists launchers sorted by name with the first one selected and focused', async () => {
  await open();
  const options = screen.getAllByRole('option');
  expect(options.map((option) => within(option).getByText(/^(Alpha|Mid|Zed)$/).textContent)).toEqual(['Alpha', 'Mid', 'Zed']);
  expect(options[0].getAttribute('aria-selected')).toBe('true');
  await waitFor(() => expect(document.activeElement).toBe(options[0]));
});

it('arrow keys, Home and End move the selection with wrap-around', async () => {
  await open();
  const selected = () => screen.getAllByRole('option').findIndex((option) => option.getAttribute('aria-selected') === 'true');
  await fireEvent.keyDown(window, { key: 'ArrowDown' });
  await waitFor(() => expect(selected()).toBe(1));
  await fireEvent.keyDown(window, { key: 'End' });
  await waitFor(() => expect(selected()).toBe(2));
  await fireEvent.keyDown(window, { key: 'ArrowDown' });
  await waitFor(() => expect(selected()).toBe(0));
  await fireEvent.keyDown(window, { key: 'ArrowUp' });
  await waitFor(() => expect(selected()).toBe(2));
  await fireEvent.keyDown(window, { key: 'Home' });
  await waitFor(() => expect(selected()).toBe(0));
});

it('Enter and click launch through the nonce-bound select command', async () => {
  await open('nonce-7');
  await fireEvent.keyDown(window, { key: 'Enter' });
  await waitFor(() => expect(ipc.callsOf('select_quick_launch_panel')).toHaveLength(1));
  await fireEvent.click(screen.getAllByRole('option')[2]);
  await waitFor(() => expect(ipc.callsOf('select_quick_launch_panel')).toHaveLength(2));
  expect(ipc.argsOf('select_quick_launch_panel')).toEqual([
    { args: { nonce: 'nonce-7', shortcutPath: 'C:\\pins\\Alpha.lnk' } },
    { args: { nonce: 'nonce-7', shortcutPath: 'C:\\pins\\Zed.lnk' } },
  ]);
});

it('does not launch anything without an open nonce (stale panel)', async () => {
  render(QuickLaunchPanelSurface);
  await fireEvent.keyDown(window, { key: 'Enter' });
  expect(ipc.callsOf('select_quick_launch_panel')).toHaveLength(0);
});

it('the closed event for the active nonce clears rows; a different nonce is ignored', async () => {
  await open('keep');
  await events.emit('quick-launch-panel:closed', { nonce: 'other' });
  expect(screen.getAllByRole('option')).toHaveLength(3);
  await events.emit('quick-launch-panel:closed', { nonce: 'keep' });
  await waitFor(() => expect(screen.queryAllByRole('option')).toHaveLength(0));
  expect(screen.getByText('No pinned Explorer launchers.')).toBeTruthy();
});

it('context menu offers run as administrator bound to that launcher and nonce', async () => {
  await open('adm');
  await fireEvent.contextMenu(screen.getAllByRole('option')[1]);
  const menu = await screen.findByRole('menu', { name: 'Mid actions' });
  expect(within(menu).getAllByRole('menuitem')).toHaveLength(1); // admin is the only context action
  await fireEvent.click(within(menu).getByRole('menuitem', { name: 'Run as administrator' }));
  await waitFor(() => expect(ipc.callsOf('run_quick_launch_panel_as_admin')).toHaveLength(1));
  expect(ipc.argsOf('run_quick_launch_panel_as_admin')).toEqual([{ args: { nonce: 'adm', shortcutPath: 'C:\\pins\\Mid.lnk' } }]);
  expect(screen.queryByRole('menu')).toBeNull();
});

it('Escape closes an open context menu first, then hides the panel', async () => {
  await open();
  await fireEvent.contextMenu(screen.getAllByRole('option')[0]);
  await screen.findByRole('menu');
  await fireEvent.keyDown(window, { key: 'Escape' });
  await waitFor(() => expect(screen.queryByRole('menu')).toBeNull());
  expect(ipc.callsOf('hide_quick_launch_panel')).toHaveLength(0);
  await fireEvent.keyDown(window, { key: 'Escape' });
  await waitFor(() => expect(ipc.callsOf('hide_quick_launch_panel')).toHaveLength(1));
});

it('keyboard context-menu key opens the menu for the focused row', async () => {
  await open();
  await fireEvent.keyDown(window, { key: 'F10', shiftKey: true });
  expect(await screen.findByRole('menu', { name: 'Alpha actions' })).toBeTruthy();
  expect(ipc.callsOf('select_quick_launch_panel')).toHaveLength(0); // menu keys never launch
});

it('window blur asks the shell to hide the panel, except while a selection is in flight', async () => {
  vi.spyOn(console, 'error').mockImplementation(() => {});
  await open();
  await fireEvent.blur(window);
  expect(ipc.callsOf('hide_quick_launch_panel_on_focus_loss')).toHaveLength(1);
  ipc.on('select_quick_launch_panel', () => new Promise(() => {}));
  await fireEvent.click(screen.getAllByRole('option')[0]);
  await waitFor(() => expect(ipc.callsOf('select_quick_launch_panel')).toHaveLength(1));
  await fireEvent.blur(window);
  expect(ipc.callsOf('hide_quick_launch_panel_on_focus_loss')).toHaveLength(1);
});
