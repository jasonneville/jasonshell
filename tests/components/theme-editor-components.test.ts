import { fireEvent, render, waitFor, within } from '@testing-library/svelte';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import SettingsPanelSurface from '../../src/components/SettingsPanelSurface.svelte';
import { defaultShellSettings } from '../../src/lib/settings';
import { tauriMocks } from './setup';
import { createMockEvents } from '../support/mockIpc';
import { createUiStateIpc, type UiStateIpc } from '../support/uiStateIpc';
import { IDLE_UPDATER, MISSING_SPEECH_MODEL } from '../support/settingsFeed';

vi.mock('@tauri-apps/api/webviewWindow',()=>({getCurrentWebviewWindow:()=>({label:'settings-panel',listen:tauriMocks().listen})}));
vi.mock('@tauri-apps/api/window',()=>({getCurrentWindow:()=>({label:'settings-panel',listen:tauriMocks().listen})}));

// Component theme slots through the production Settings editor. Selectors are role/label based on purpose: the group
// names (Taskbar, Top bar, Notifications, Terminal) and field labels ("Active tile", ...) are the contract, not markup.
const key = 'jasonshell.themes.v1';
const TILE = '--js-taskbar-item-active-tint';
const customVar = (token: string) => document.documentElement.style.getPropertyValue(token.replace('--js-', '--js-custom-')).trim();
let ui: UiStateIpc;
beforeEach(() => {
  let registrations = 0;
  localStorage.clear();
  document.documentElement.removeAttribute('data-theme');
  document.documentElement.removeAttribute('style');
  vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue(null);
  const tauri = tauriMocks();
  const events = createMockEvents();
  ui = createUiStateIpc(events, 'settings-panel');
  ui.seed('preferences', { onboarding: { completedVersion: 1 } });
  ui.feed.publish('settings', defaultShellSettings());
  ui.feed.publish('speech-model', { ...MISSING_SPEECH_MODEL });
  ui.feed.publish('updater', { ...IDLE_UPDATER });
  tauri.listen.mockImplementation(events.listen);
  tauri.invoke.mockImplementation((command: string, args?: any) => {
    if (command in ui.handlers) { try { return Promise.resolve(ui.handlers[command](args)); } catch (error) { return Promise.reject(error); } }
    if (command === 'get_standard_hotkey_status') return Promise.resolve({ revision: 1, bindings: [] });
    if (command === 'list_search_plugins') return Promise.resolve({ plugins: [], loadErrors: [] });
    if (command === 'get_shell_shutdown_status') return Promise.resolve({attemptId:'',state:'blocked',phase:'running',canCancel:false,blockers:[],failedSteps:[],completedSteps:[]});
    if (command === 'register_shell_exit_participant') return Promise.resolve({registrationId:(++registrations).toString(16).padStart(32,'0')});
    if (command === 'update_shell_exit_participant' || command === 'unregister_shell_exit_participant') return Promise.resolve();
    if (command === 'hide_settings_panel') return Promise.resolve();
    throw new Error(`Unexpected theme-editor IPC: ${command}`);
  });
});
vi.setConfig({ testTimeout: 45_000 });

async function openCopy() {
  const view = render(SettingsPanelSurface);
  await fireEvent.click(view.getByRole('button', { name: 'Create copy' }));
  await view.findByRole('textbox', { name: 'Theme name' });
  // Disclosures may start collapsed; open them all so field queries do not depend on the designer's default.
  for (const details of view.container.querySelectorAll<HTMLDetailsElement>('.theme-editor details, .theme-advanced')) details.open = true;
  return view;
}
/** Nearest ancestor of the field's hex input that holds exactly this one field (its row). */
function fieldRow(view: ReturnType<typeof render>, label: string): HTMLElement {
  let node: HTMLElement | null = view.getByRole('textbox', { name: `${label} hex` });
  while (node && node.parentElement) {
    node = node.parentElement;
    if (node.querySelectorAll('input[type="text"], input:not([type])').length === 1 && node.querySelector('button')) return node;
  }
  throw new Error(`No row for ${label}`);
}

describe('theme editor component slots', () => {
  it('shows a Components area with Taskbar, Top bar, Notifications and Terminal groups', async () => {
    const view = await openCopy();
    expect(view.getByText('Components', { selector: 'h2, h3, h4, summary, legend, [role="heading"]' })).toBeTruthy();
    for (const group of ['Taskbar', 'Top bar', 'Notifications', 'Terminal']) {
      expect(view.getAllByText(group, { selector: 'h2, h3, h4, summary, legend, [role="heading"], [role="group"], button' }).length, group).toBeGreaterThan(0);
    }
    for (const label of ['Active tile', 'Attention band', 'Notification badge', 'Active tab', 'Cursor']) {
      expect(view.getByRole('textbox', { name: `${label} hex` }), label).toBeTruthy();
      expect(view.getByRole('button', { name: `Reset ${label}` }), label).toBeTruthy();
    }
  });

  it('a fresh copy marks the Active tile as following Accent', async () => {
    const view = await openCopy();
    expect(within(fieldRow(view, 'Active tile')).getByText(/follows accent/i)).toBeTruthy();
    expect(customVar(TILE)).toBe('var(--js-color-accent)');
  });

  it('editing Active tile changes only that slot in the draft preview; accent stays and the link indicator clears', async () => {
    const view = await openCopy();
    const accentBefore = customVar('--js-color-accent');
    const terminalTabBefore = customVar('--js-terminal-tab-active-tint');
    await fireEvent.input(view.getByRole('textbox', { name: 'Active tile hex' }), { target: { value: '#123456' } });
    await waitFor(() => expect(customVar(TILE).toLowerCase()).toMatch(/^#123456(?:ff)?$/));
    expect(customVar('--js-color-accent')).toBe(accentBefore);
    expect(customVar('--js-terminal-tab-active-tint')).toBe(terminalTabBefore);
    expect(within(fieldRow(view, 'Active tile')).queryByText(/follows accent/i)).toBeNull();
    expect((view.getByRole('textbox', { name: 'Accent hex' }) as HTMLInputElement).value.toLowerCase()).not.toBe('#123456');
  });

  it('changing Accent still moves a linked slot but not one that was overridden', async () => {
    const view = await openCopy();
    await fireEvent.input(view.getByRole('textbox', { name: 'Active tile hex' }), { target: { value: '#123456' } });
    await fireEvent.input(view.getByRole('textbox', { name: 'Accent hex' }), { target: { value: '#aa5500' } });
    await waitFor(() => expect(customVar('--js-color-accent').toLowerCase()).toMatch(/^#aa5500/));
    expect(customVar(TILE).toLowerCase()).toMatch(/^#123456/);
    expect(customVar('--js-terminal-tab-active-tint')).toBe('var(--js-color-accent)');
  });

  it('Reset on the slot relinks it to Accent without touching Accent', async () => {
    const view = await openCopy();
    await fireEvent.input(view.getByRole('textbox', { name: 'Accent hex' }), { target: { value: '#aa5500' } });
    await fireEvent.input(view.getByRole('textbox', { name: 'Active tile hex' }), { target: { value: '#123456' } });
    await fireEvent.click(view.getByRole('button', { name: 'Reset Active tile' }));
    await waitFor(() => expect(customVar(TILE)).toBe('var(--js-color-accent)'));
    expect(within(fieldRow(view, 'Active tile')).getByText(/follows accent/i)).toBeTruthy();
    expect(customVar('--js-color-accent').toLowerCase()).toMatch(/^#aa5500/);
  });

  it('Save & apply persists the slot override beside an unchanged accent, and the saved copy keeps every slot key', async () => {
    const view = await openCopy();
    const name = view.getByRole('textbox', { name: 'Theme name' });
    await fireEvent.input(name, { target: { value: 'Slot save' } });
    await fireEvent.input(view.getByRole('textbox', { name: 'Active tile hex' }), { target: { value: '#123456' } });
    await fireEvent.click(view.getByRole('button', { name: 'Save & apply' }));
    await waitFor(() => expect(localStorage.getItem(key)).not.toBeNull());
    const saved = JSON.parse(localStorage.getItem(key)!).customThemes[0];
    expect(saved.palette[TILE]).toMatch(/^#123456(?:ff)?$/i);
    expect(saved.startingPalette[TILE]).toBe('var(--js-color-accent)');
    expect(saved.palette['--js-color-accent']).toBe(saved.startingPalette['--js-color-accent']);
    expect(saved.palette['--js-terminal-cursor']).toBe('var(--js-color-accent)');
  });

  it('an invalid slot value is flagged accessibly and cannot be saved', async () => {
    const view = await openCopy();
    const field = view.getByRole('textbox', { name: 'Active tile hex' });
    await fireEvent.input(field, { target: { value: 'url(https://invalid.example/)' } });
    await waitFor(() => expect(field.getAttribute('aria-invalid')).toBe('true'));
    await fireEvent.click(view.getByRole('button', { name: 'Save & apply' }));
    await new Promise((resolve) => setTimeout(resolve, 25));
    expect(localStorage.getItem(key)).toBeNull();
  });
});
