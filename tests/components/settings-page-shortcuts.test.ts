// Contract section 6.3 (Shortcuts / Keymap): scope chips, Keymap/List views, key filtering, draft bar.
import { fireEvent, waitFor, within } from '@testing-library/svelte';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { findToggle, installSettingsIpc, isOn, mountSettings, type PageHarness } from '../support/settingsPageHarness';
import { tauriMocks } from './setup';

vi.mock('@tauri-apps/api/webviewWindow', () => ({ getCurrentWebviewWindow: () => ({ label: 'settings-panel', listen: tauriMocks().listen }) }));
vi.mock('@tauri-apps/api/window', () => ({ getCurrentWindow: () => ({ label: 'settings-panel', listen: tauriMocks().listen }) }));

let h: PageHarness;
beforeEach(() => {
  localStorage.clear();
  h = installSettingsIpc((harness) => {
    // Alt+X replaces the Search default so "Modified only" has something to show; custom Alt+O duplicates Settings (conflict).
    harness.committed.hotkeys = { ...harness.committed.hotkeys, search: 'Alt+X' };
    harness.committed.customHotkeys = [{ id: 'c1', binding: 'Alt+O', action: 'toggleTerminal', target: null }] as any;
  });
});

async function open() {
  const mounted = await mountSettings(h);
  await mounted.go('Shortcuts');
  const page = mounted.page('shortcuts');
  await waitFor(() => expect((within(page).getByRole('button', { name: 'Capture Search shortcut' }) as HTMLButtonElement).disabled).toBe(false));
  return { ...mounted, page };
}
const viewGroup = (page: HTMLElement) => within(page).getByRole('group', { name: 'Shortcut view' });
const switchView = async (page: HTMLElement, name: 'Keymap' | 'List') => fireEvent.click(within(viewGroup(page)).getByRole('button', { name }));
const dataRows = (table: HTMLElement) => within(table).getAllByRole('row').filter((row) => within(row).queryAllByRole('columnheader').length === 0);
const cells = (row: HTMLElement) => within(row).getAllByRole('cell').map((cell) => cell.textContent!.trim());
const keyButton = (page: HTMLElement, label: string) => within(within(page).getByRole('group', { name: 'Keyboard map' })).getAllByRole('button').find((button) => new RegExp(`^${label}(?![\\w])`).test(button.getAttribute('aria-label') ?? button.textContent!.trim()))!;

describe('Shortcuts page (6.3)', () => {
  it('has Shortcut scope chips and a Shortcut view toggle with Keymap pressed by default', async () => {
    const { page } = await open();
    const scope = within(page).getByRole('radiogroup', { name: 'Shortcut scope' });
    expect(within(scope).getAllByRole('radio').map((radio) => radio.textContent!.trim().replace(/[\s\d()]+$/, ''))).toEqual(['All', 'Global', 'Custom', 'Terminal']);
    expect(within(scope).getByRole('radio', { name: /^All/ }).getAttribute('aria-checked')).toBe('true');
    const keymap = within(viewGroup(page)).getByRole('button', { name: 'Keymap' });
    const list = within(viewGroup(page)).getByRole('button', { name: 'List' });
    expect(keymap.getAttribute('aria-pressed')).toBe('true');
    expect(list.getAttribute('aria-pressed')).toBe('false');
    expect(within(page).getByRole('group', { name: 'Keyboard map' })).toBeTruthy();
  });

  it('marks bound, reserved and conflicting keys on the Keyboard map', async () => {
    const { page } = await open();
    // Search moved to Alt+X in this fixture, so nothing binds Space; Alt+Space keeps it reserved.
    expect(keyButton(page, 'Space').getAttribute('data-reserved')).toBe('true');
    expect(keyButton(page, '1').getAttribute('data-bound')).toBe('true');
    expect(keyButton(page, 'O').getAttribute('data-conflict')).toBe('true');
    expect(keyButton(page, 'Z').getAttribute('data-reserved')).toBe('true');
    expect(keyButton(page, 'Z').getAttribute('data-bound')).not.toBe('true');
    expect(keyButton(page, 'X').getAttribute('data-bound')).toBe('true');
  });

  it('clicking a key filters the list to its bindings (aria-pressed) and clicking again clears', async () => {
    const { page } = await open();
    const key = keyButton(page, '1');
    expect(key.getAttribute('aria-pressed')).toBe('false');
    await fireEvent.click(key);
    expect(key.getAttribute('aria-pressed')).toBe('true');
    await switchView(page, 'List');
    const table = within(page).getByRole('table', { name: 'Shortcut list' });
    const rows = dataRows(table);
    expect(rows).toHaveLength(1);
    expect(cells(rows[0]).join('|')).toContain('Alt+1');

    await switchView(page, 'Keymap');
    await fireEvent.click(keyButton(page, '1'));
    expect(keyButton(page, '1').getAttribute('aria-pressed')).toBe('false');
    await switchView(page, 'List');
    expect(dataRows(within(page).getByRole('table', { name: 'Shortcut list' })).length).toBeGreaterThan(1);
  });

  it('List view has the Shortcut list table with Action, Shortcut, Scope and Status columns', async () => {
    const { page } = await open();
    await switchView(page, 'List');
    const table = within(page).getByRole('table', { name: 'Shortcut list' });
    expect(within(table).getAllByRole('columnheader').map((header) => header.textContent!.trim())).toEqual(['Action', 'Shortcut', 'Scope', 'Status']);
    const rows = dataRows(table);
    // 8 global + 1 custom + 9 terminal
    expect(rows).toHaveLength(18);
    expect(rows.filter((row) => cells(row)[2] === 'Global')).toHaveLength(8);
    expect(rows.filter((row) => cells(row)[2] === 'Custom')).toHaveLength(1);
    expect(rows.filter((row) => cells(row)[2] === 'Terminal')).toHaveLength(9);
    expect(within(viewGroup(page)).getByRole('button', { name: 'List' }).getAttribute('aria-pressed')).toBe('true');
  });

  it('scope chips filter the list (Terminal shows only terminal rows)', async () => {
    const { page } = await open();
    await switchView(page, 'List');
    await fireEvent.click(within(within(page).getByRole('radiogroup', { name: 'Shortcut scope' })).getByRole('radio', { name: /^Terminal/ }));
    const rows = dataRows(within(page).getByRole('table', { name: 'Shortcut list' }));
    expect(rows).toHaveLength(9);
    expect(rows.every((row) => cells(row)[2] === 'Terminal')).toBe(true);
  });

  it('Modified only and Conflicts only filter the list', async () => {
    const { page } = await open();
    await switchView(page, 'List');
    const modified = findToggle(page, 'Modified only');
    await fireEvent.click(modified);
    expect(isOn(modified)).toBe(true);
    let rows = dataRows(within(page).getByRole('table', { name: 'Shortcut list' }));
    expect(rows.length).toBeGreaterThanOrEqual(1);
    expect(rows.some((row) => cells(row).join('|').includes('Alt+X'))).toBe(true);
    expect(rows.some((row) => cells(row).join('|').includes('Ctrl+Space'))).toBe(false);
    await fireEvent.click(modified);

    const conflicts = findToggle(page, 'Conflicts only');
    await fireEvent.click(conflicts);
    expect(isOn(conflicts)).toBe(true);
    rows = dataRows(within(page).getByRole('table', { name: 'Shortcut list' }));
    expect(rows).toHaveLength(2);
    expect(rows.every((row) => cells(row).join('|').includes('Alt+O'))).toBe(true);
  });

  it('keeps editing on the existing capture rows', async () => {
    const { page } = await open();
    expect(within(page).getByRole('button', { name: 'Capture Search shortcut' }).textContent).toContain('Alt+X');
    expect(within(page).getByRole('button', { name: 'Capture custom shortcut 1' })).toBeTruthy();
    expect(within(page).getByRole('button', { name: 'Reset shortcuts to defaults' })).toBeTruthy();
  });

  it('shows the Shortcut draft bar only while the hotkey draft is dirty', async () => {
    const { page, view } = await open();
    expect(view.queryByRole('region', { name: 'Shortcut draft' })).toBeNull();
    await fireEvent.click(within(page).getByRole('button', { name: 'Reset shortcuts to defaults' }));
    const bar = await view.findByRole('region', { name: 'Shortcut draft' });
    expect(within(bar).getByRole('button', { name: 'Save shortcuts' })).toBeTruthy();
    expect(within(bar).getByRole('button', { name: 'Cancel' })).toBeTruthy();
    expect(bar.textContent).toContain('Terminal keybindings save immediately.');
    await fireEvent.click(within(bar).getByRole('button', { name: 'Cancel' }));
    await waitFor(() => expect(view.queryByRole('region', { name: 'Shortcut draft' })).toBeNull());
    expect(h.calls('save_standard_hotkeys')).toHaveLength(0);
  });
});
