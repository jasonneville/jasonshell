// Behaviour replacements for source-text guards over SettingsPanelSurface: power confirmation, and
// controls that must not persist anything before the authoritative settings load.
import { render, screen, waitFor } from '@testing-library/svelte';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import SettingsPanelSurface from '../../src/components/SettingsPanelSurface.svelte';
import { defaultShellSettings } from '../../src/lib/settings';
import { tauriMocks } from './setup';

vi.mock('@tauri-apps/api/webviewWindow', () => ({ getCurrentWebviewWindow: () => ({ label: 'settings-panel', listen: (name: string, handler: unknown) => tauriMocks().listen(name, handler, { target: { kind: 'WebviewWindow', label: 'settings-panel' } }) }) }));
vi.mock('@tauri-apps/api/window', () => ({ getCurrentWindow: () => ({ label: 'settings-panel', listen: tauriMocks().listen }) }));

let pendingLoad = false;
let releaseLoad: () => void = () => {};
let powerResult: () => Promise<unknown>;

beforeEach(() => {
  localStorage.clear();
  pendingLoad = false;
  powerResult = async () => null;
  tauriMocks().listen.mockResolvedValue(vi.fn());
  tauriMocks().invoke.mockImplementation(async (command: string) => {
    if (command === 'load_shell_settings') {
      if (pendingLoad) await new Promise<void>((resolve) => { releaseLoad = resolve; });
      return structuredClone(defaultShellSettings());
    }
    if (command === 'trigger_system_power_action') return powerResult();
    if (command === 'get_speech_model_status') return { state: 'missing', source: null, error: null };
    if (command === 'get_standard_hotkey_status') return { revision: 1, bindings: [] };
    return null;
  });
});

const powerCalls = () => tauriMocks().invoke.mock.calls.filter(([command]) => command === 'trigger_system_power_action');

describe('Settings power actions', () => {
  it.each([
    ['Sleep', 'sleep'],
    ['Restart', 'restart'],
    ['Turn Off', 'shutdown']
  ])('%s asks first and runs exactly once on confirm', async (label, action) => {
    const user = userEvent.setup();
    render(SettingsPanelSurface);
    await user.click(await screen.findByRole('button', { name: label }));
    expect(screen.getByRole('alertdialog', { name: `Confirm ${label}` })).toBeTruthy();
    expect(powerCalls()).toHaveLength(0);
    await user.click(screen.getByRole('button', { name: `Confirm ${label}` }));
    await waitFor(() => expect(powerCalls()).toHaveLength(1));
    expect(JSON.stringify(powerCalls()[0][1])).toContain(`"${action}"`);
    await waitFor(() => expect(screen.queryByRole('alertdialog', { name: `Confirm ${label}` })).toBeNull());
  });

  it('Cancel runs nothing and closes the confirmation', async () => {
    const user = userEvent.setup();
    render(SettingsPanelSurface);
    await user.click(await screen.findByRole('button', { name: 'Restart' }));
    const dialog = screen.getByRole('alertdialog', { name: 'Confirm Restart' });
    await user.click([...dialog.querySelectorAll('button')].find((button) => button.textContent?.trim() === 'Cancel')!);
    expect(screen.queryByRole('alertdialog', { name: 'Confirm Restart' })).toBeNull();
    expect(powerCalls()).toHaveLength(0);
  });

  it('a rejected action stays open with its error and is not repeated', async () => {
    powerResult = async () => { throw new Error('not permitted'); };
    const user = userEvent.setup();
    render(SettingsPanelSurface);
    await user.click(await screen.findByRole('button', { name: 'Sleep' }));
    await user.click(screen.getByRole('button', { name: 'Confirm Sleep' }));
    expect((await screen.findByText('not permitted')).getAttribute('role')).toBe('alert');
    expect(powerCalls()).toHaveLength(1);
  });
});

describe('Settings before the authoritative load', () => {
  it('hotkey and Stack Browser terminal controls stay disabled and nothing is saved', async () => {
    pendingLoad = true;
    const view = render(SettingsPanelSurface);
    const reset = await screen.findByRole<HTMLButtonElement>('button', { name: 'Reset shortcuts to defaults' });
    const save = screen.getByRole<HTMLButtonElement>('button', { name: 'Save shortcuts' });
    const terminal = view.container.querySelector<HTMLButtonElement>('button[aria-label="Stack Browser terminal"]')!;
    expect(reset.disabled).toBe(true);
    expect(save.disabled).toBe(true);
    expect(terminal.matches(':disabled')).toBe(true);
    expect(tauriMocks().invoke.mock.calls.some(([command]) => command === 'save_shell_settings' || command === 'save_standard_hotkeys')).toBe(false);
    await waitFor(() => expect(releaseLoad).toBeTypeOf('function'));
    releaseLoad();
    await waitFor(() => expect(terminal.matches(':disabled')).toBe(false));
    await waitFor(() => expect(reset.disabled).toBe(false));
  });
});
