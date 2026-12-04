// Contract section 6.1 (Appearance / Studio) through the production Settings surface.
import { fireEvent, render, waitFor, within } from '@testing-library/svelte';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import SettingsPanelSurface from '../../src/components/SettingsPanelSurface.svelte';
import { defaultShellSettings } from '../../src/lib/settings';
import { SHELL_THEMES } from '../../src/lib/themes';
import { createMockEvents } from '../support/mockIpc';
import { createUiStateIpc, type UiStateIpc } from '../support/uiStateIpc';
import { IDLE_UPDATER, MISSING_SPEECH_MODEL } from '../support/settingsFeed';
import { tauriMocks } from './setup';

vi.mock('@tauri-apps/api/webviewWindow', () => ({ getCurrentWebviewWindow: () => ({ label: 'settings-panel', listen: tauriMocks().listen }) }));
vi.mock('@tauri-apps/api/window', () => ({ getCurrentWindow: () => ({ label: 'settings-panel', listen: tauriMocks().listen }) }));

const key = 'jasonshell.themes.v1';
let ui: UiStateIpc;

beforeEach(() => {
  let registrations = 0;
  localStorage.clear();
  document.documentElement.removeAttribute('data-theme');
  document.documentElement.removeAttribute('style');
  vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue(null);
  const events = createMockEvents();
  ui = createUiStateIpc(events, 'settings-panel');
  // A completed first-run tour: an empty ui-state document would open Settings on Get started (PRD-55).
  ui.seed('preferences', { onboarding: { completedVersion: 1 } });
  ui.feed.publish('settings', defaultShellSettings());
  ui.feed.publish('speech-model', { ...MISSING_SPEECH_MODEL });
  ui.feed.publish('updater', { ...IDLE_UPDATER });
  tauriMocks().listen.mockImplementation(events.listen);
  tauriMocks().invoke.mockImplementation((command: string, args?: any) => {
    if (command in ui.handlers) { try { return Promise.resolve(ui.handlers[command](args)); } catch (error) { return Promise.reject(error); } }
    if (command === 'get_standard_hotkey_status') return Promise.resolve({ revision: 1, bindings: [] });
    if (command === 'list_search_plugins') return Promise.resolve({ plugins: [], loadErrors: [] });
    if (command === 'get_backdrop_status') return Promise.resolve({ active: 'opaque', reason: 'osUnsupported' });
    if (command === 'get_shell_shutdown_status') return Promise.resolve({ attemptId: '', state: 'blocked', phase: 'running', canCancel: false, blockers: [], failedSteps: [], completedSteps: [] });
    if (command === 'register_shell_exit_participant') return Promise.resolve({ registrationId: (++registrations).toString(16).padStart(32, '0') });
    if (command === 'update_shell_exit_participant' || command === 'unregister_shell_exit_participant') return Promise.resolve();
    if (command === 'hide_settings_panel') return Promise.resolve();
    throw new Error(`Unexpected Appearance IPC: ${command}`);
  });
});

const appearance = (view: { container: HTMLElement }) => view.container.querySelector('section[data-settings-page="appearance"]') as HTMLElement;
const lightLabels = SHELL_THEMES.filter((theme) => theme.mode === 'light').map((theme) => theme.label);
const darkLabels = SHELL_THEMES.filter((theme) => theme.mode === 'dark').map((theme) => theme.label);
const radioNames = (group: HTMLElement) => within(group).getAllByRole('radio').map((radio) => radio.getAttribute('aria-label') ?? radio.textContent!.trim());

describe('Appearance page (6.1)', () => {
  it('has a Live preview region next to the controls', () => {
    const view = render(SettingsPanelSurface);
    expect(within(appearance(view)).getByRole('region', { name: 'Live preview' })).toBeTruthy();
    expect(within(appearance(view)).getByRole('region', { name: 'Custom theme editor' })).toBeTruthy();
  });

  it('exposes a Theme family radiogroup and a Themes radiogroup with the selected theme checked', () => {
    const view = render(SettingsPanelSurface);
    const families = within(appearance(view)).getByRole('radiogroup', { name: 'Theme family' });
    expect(within(families).getAllByRole('radio').map((radio) => radio.textContent!.trim().replace(/\s*\d+$/, ''))).toEqual(['All', 'Dark', 'Light', 'Custom']);
    expect(within(families).getByRole('radio', { name: /^All/ }).getAttribute('aria-checked')).toBe('true');
    const themes = within(appearance(view)).getByRole('radiogroup', { name: 'Themes' });
    expect(within(themes).getAllByRole('radio')).toHaveLength(SHELL_THEMES.length);
    expect(within(themes).getByRole('radio', { name: /^Base Dark/ }).getAttribute('aria-checked')).toBe('true');
    expect(within(themes).getByRole('radio', { name: /^Base Light/ }).getAttribute('aria-checked')).toBe('false');
  });

  it('family filter narrows the theme cards (Light, Dark, Custom with none saved)', async () => {
    const view = render(SettingsPanelSurface);
    const families = within(appearance(view)).getByRole('radiogroup', { name: 'Theme family' });
    const themes = () => within(appearance(view)).getByRole('radiogroup', { name: 'Themes' });

    await fireEvent.click(within(families).getByRole('radio', { name: /^Light/ }));
    expect(within(themes()).getAllByRole('radio')).toHaveLength(lightLabels.length);
    expect(within(themes()).queryByRole('radio', { name: /^Base Dark/ })).toBeNull();
    expect(within(themes()).getByRole('radio', { name: /^Base Light/ })).toBeTruthy();

    await fireEvent.click(within(families).getByRole('radio', { name: /^Dark/ }));
    expect(within(themes()).getAllByRole('radio')).toHaveLength(darkLabels.length);
    expect(within(themes()).queryByRole('radio', { name: /^Base Light/ })).toBeNull();

    await fireEvent.click(within(families).getByRole('radio', { name: /^Custom/ }));
    expect(within(themes()).queryAllByRole('radio')).toHaveLength(0);

    await fireEvent.click(within(families).getByRole('radio', { name: /^All/ }));
    expect(within(themes()).getAllByRole('radio')).toHaveLength(SHELL_THEMES.length);
  });

  it('selecting a theme card goes through the same Rust-owned selection as the Theme select', async () => {
    const view = render(SettingsPanelSurface);
    const themes = within(appearance(view)).getByRole('radiogroup', { name: 'Themes' });
    await fireEvent.click(within(themes).getByRole('radio', { name: /^Base Light/ }));
    await waitFor(() => expect(JSON.parse(localStorage.getItem(key) ?? 'null')?.selectedId).toBe('base-light'));
    await waitFor(() => expect(within(themes).getByRole('radio', { name: /^Base Light/ }).getAttribute('aria-checked')).toBe('true'));
    expect(within(themes).getByRole('radio', { name: /^Base Dark/ }).getAttribute('aria-checked')).toBe('false');
  });

  it('a theme card click while a draft is open asks before discarding it', async () => {
    const view = render(SettingsPanelSurface);
    await fireEvent.click(view.getByRole('button', { name: 'Create copy' }));
    const name = await view.findByRole('textbox', { name: 'Theme name' });
    await fireEvent.input(name, { target: { value: 'Unsaved' } });
    await fireEvent.click(within(within(appearance(view)).getByRole('radiogroup', { name: 'Themes' })).getByRole('radio', { name: /^Base Light/ }));
    expect(await view.findByRole('alertdialog')).toBeTruthy();
    expect(localStorage.getItem(key)).toBeNull();
  });

  it('shows the Theme draft bar only while the draft is dirty, holding the existing buttons', async () => {
    const view = render(SettingsPanelSurface);
    expect(view.queryByRole('region', { name: 'Theme draft' })).toBeNull();
    await fireEvent.click(view.getByRole('button', { name: 'Create copy' }));
    const name = await view.findByRole('textbox', { name: 'Theme name' });
    await fireEvent.input(name, { target: { value: 'Studio draft' } });
    const bar = await view.findByRole('region', { name: 'Theme draft' });
    for (const label of ['Save & apply', 'Cancel', 'Reset colors']) expect(within(bar).getByRole('button', { name: label })).toBeTruthy();
    await fireEvent.click(within(bar).getByRole('button', { name: 'Cancel' }));
    await waitFor(() => expect(view.queryByRole('region', { name: 'Theme draft' })).toBeNull());
  });

  it('draft colour fields for text roles show an estimated N.N:1 contrast ratio', async () => {
    const view = render(SettingsPanelSurface);
    await fireEvent.click(view.getByRole('button', { name: 'Create copy' }));
    await view.findByRole('textbox', { name: 'Theme name' });
    const editor = view.getByRole('region', { name: 'Custom theme editor' });
    await waitFor(() => expect(editor.textContent).toMatch(/\d+\.\d:1/));
    expect(within(editor).getByText(/Contrast guidance/)).toBeTruthy();
    const hints = editor.textContent!.match(/\d+\.\d:1/g) ?? [];
    expect(hints.length).toBeGreaterThanOrEqual(2);
  });

  it('keeps the existing Theme select as an accessible fallback', () => {
    const view = render(SettingsPanelSurface);
    expect(view.container.querySelector('button.melt-select-trigger[aria-label="Theme"], [role="combobox"][aria-label="Theme"]')).toBeTruthy();
  });
});
