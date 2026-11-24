import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import userEvent from '@testing-library/user-event';
import { tick } from 'svelte';
import { beforeEach, expect, it } from 'vitest';
import QuickLaunchPanelSurface from '../../src/components/QuickLaunchPanelSurface.svelte';
import { tauriMocks } from './setup';

const rows = ['Alpha', 'Beta'].map((name) => ({ name, shortcutPath: `C:/fixture/${name}.lnk`, targetPath: null, iconUrl: '' }));
let handlers: Map<string, (event: { payload: unknown }) => unknown>;
const calls = () => tauriMocks().invoke.mock.calls.map(([command]) => command);
// Listeners register one microtask after mount (subscribeAll), so wait for the handler before emitting.
const emit = async (event: string, payload: unknown) => {
  await waitFor(() => expect(handlers.has(event)).toBe(true));
  await handlers.get(event)!({ payload });
  await tick();
};
const option = (name: string) => screen.getByRole('option', { name: new RegExp(name) });
const item = () => screen.getByRole('menuitem', { name: 'Run as administrator' });

async function openMenu() {
  await userEvent.keyboard('{ContextMenu}');
  await waitFor(() => expect(document.activeElement).toBe(item()));
}

beforeEach(async () => {
  handlers = new Map();
  tauriMocks().listen.mockImplementation(async (event, handler) => { handlers.set(event, handler); return () => undefined; });
  tauriMocks().invoke.mockResolvedValue(undefined);
  render(QuickLaunchPanelSurface);
  await emit('quick-launch-panel:open', { nonce: 'n1', rows });
  await userEvent.keyboard('{ArrowDown}');
  await waitFor(() => expect(document.activeElement).toBe(option('Beta')));
});

it('opens from the keyboard for the focused row and moves focus into the menu', async () => {
  await openMenu();
  expect(screen.getByRole('menu', { name: 'Beta actions' })).toBeTruthy();
});

it('layers Escape: menu first with focus back on its row, repeat ignored, then the panel', async () => {
  await openMenu();
  await userEvent.keyboard('{Escape}');
  expect(screen.queryByRole('menu')).toBeNull();
  expect(document.activeElement).toBe(option('Beta'));
  expect(calls()).not.toContain('hide_quick_launch_panel');
  await fireEvent.keyDown(document.activeElement!, { key: 'Escape', repeat: true });
  expect(calls()).not.toContain('hide_quick_launch_panel');
  await userEvent.keyboard('{Escape}');
  expect(calls()).toContain('hide_quick_launch_panel');
});

it('Escape still closes only the menu when focus is outside it', async () => {
  await openMenu();
  option('Beta').focus();
  await userEvent.keyboard('{Escape}');
  expect(screen.queryByRole('menu')).toBeNull();
  expect(calls()).not.toContain('hide_quick_launch_panel');
});

it('Enter runs the menu action once and never launches the row behind it', async () => {
  await openMenu();
  await userEvent.keyboard('{Enter}');
  await waitFor(() => expect(calls().filter((command) => command === 'run_quick_launch_panel_as_admin')).toHaveLength(1));
  expect(calls()).not.toContain('select_quick_launch_panel');
  expect(screen.queryByRole('menu')).toBeNull();
});

it('menu keys do not move the rows or reopen the menu', async () => {
  await openMenu();
  await userEvent.keyboard('{ArrowUp}{Home}{ContextMenu}');
  expect(document.activeElement).toBe(item());
  expect(option('Beta').getAttribute('aria-selected')).toBe('true');
});

it('an outside pointer dismisses the menu without hiding the panel', async () => {
  await openMenu();
  await fireEvent.pointerDown(screen.getByText('Quick Launch'));
  await waitFor(() => expect(screen.queryByRole('menu')).toBeNull());
  expect(calls()).not.toContain('hide_quick_launch_panel');
});

it('a stale close keeps the menu; an accepted close or a reopen clears it', async () => {
  await openMenu();
  await emit('quick-launch-panel:closed', { nonce: 'stale' });
  expect(screen.getByRole('menu')).toBeTruthy();
  await emit('quick-launch-panel:open', { nonce: 'n2', rows });
  await waitFor(() => expect(screen.queryByRole('menu')).toBeNull());
  await waitFor(() => expect(document.activeElement).toBe(option('Alpha')));
  await openMenu();
  await emit('quick-launch-panel:closed', { nonce: 'n2' });
  await waitFor(() => expect(screen.queryByRole('menu')).toBeNull());
  expect(screen.getByText('No pinned Explorer launchers.')).toBeTruthy();
});

it('a removed origin row does not trap focus', async () => {
  await openMenu();
  option('Beta').remove();
  await userEvent.keyboard('{Escape}');
  expect(screen.queryByRole('menu')).toBeNull();
  expect(document.activeElement?.isConnected).toBe(true);
  expect(calls()).not.toContain('hide_quick_launch_panel');
});
