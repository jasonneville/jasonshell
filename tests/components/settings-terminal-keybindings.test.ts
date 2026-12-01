// Settings "Terminal keybindings" section: lists every terminal pane action with its chord, records a new chord from the
// next keydown, refuses invalid/conflicting chords without saving, resets, and persists overrides only.
// Selectors are role/name based on purpose: region "Terminal keybindings", one record button per action whose accessible
// name contains the action label, a "Reset all" button, per-row reset buttons whose name contains "Reset" and the label.
import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import SettingsPanelSurface from '../../src/components/SettingsPanelSurface.svelte';
import { renderSettingsOn } from '../support/settingsPageHarness';
import { defaultShellSettings } from '../../src/lib/settings';
import { IDLE_UPDATER, MISSING_SPEECH_MODEL } from '../support/settingsFeed';
import { createUiStateIpc, type UiStateIpc } from '../support/uiStateIpc';
import { tauriMocks } from './setup';

vi.mock('@tauri-apps/api/webviewWindow', () => ({ getCurrentWebviewWindow: () => ({ label: 'settings-panel', listen: (name: string, handler: unknown) => tauriMocks().listen(name, handler, { target: { kind: 'WebviewWindow', label: 'settings-panel' } }) }) }));
vi.mock('@tauri-apps/api/window', () => ({ getCurrentWindow: () => ({ label: 'settings-panel', listen: tauriMocks().listen }) }));

const LABELS: Array<[string, string]> = [
  ['Split pane right', 'Alt+Shift+='],
  ['Split pane down', 'Alt+Shift+-'],
  ['Close pane', 'Ctrl+Shift+W'],
  ['Focus pane left', 'Alt+←'],
  ['Focus pane right', 'Alt+→'],
  ['Focus pane up', 'Alt+↑'],
  ['Focus pane down', 'Alt+↓'],
  ['Previous command', 'Ctrl+↑'],
  ['Next command', 'Ctrl+↓']
];

let rust: UiStateIpc;

beforeEach(() => {
  localStorage.clear();
  tauriMocks().listen.mockResolvedValue(vi.fn());
  tauriMocks().invoke.mockReset();
  rust = createUiStateIpc(undefined, 'settings-panel');
  rust.feed.publish('settings', structuredClone(defaultShellSettings()));
  rust.feed.publish('speech-model', { ...MISSING_SPEECH_MODEL });
  rust.feed.publish('updater', { ...IDLE_UPDATER });
  tauriMocks().invoke.mockImplementation(async (command: string, args?: Record<string, unknown>) => {
    if (rust.handlers[command]) return rust.handlers[command](args ?? {});
    if (command === 'get_standard_hotkey_status') return { revision: 1, bindings: [] };
    if (command === 'get_backdrop_status') return { active: 'acrylic', reason: null };
    return null;
  });
});

const saved = () => (rust.value<{ terminalKeybindings?: Record<string, string> }>('preferences')?.terminalKeybindings ?? {});
const section = async () => within(await screen.findByRole('region', { name: 'Terminal keybindings' }));
/** The record button for an action: the one button whose name mentions the label but is not a reset button. */
function recorder(region: ReturnType<typeof within>, label: string): HTMLElement {
  const matches = region.getAllByRole('button', { name: new RegExp(label, 'i') }).filter((b: HTMLElement) => !/reset/i.test(b.getAttribute('aria-label') ?? b.textContent ?? ''));
  expect(matches, `one record button for ${label}`).toHaveLength(1);
  return matches[0];
}
const press = async (target: Element, init: KeyboardEventInit) => { await fireEvent.keyDown(target, init); };

describe('Settings terminal keybindings', () => {
  it('lists the nine actions with their default formatted chords', async () => {
    await renderSettingsOn('Shortcuts');
    const region = await section();
    for (const [label, chord] of LABELS) {
      const button = recorder(region, label);
      const row = button.closest('li, tr, [role="listitem"], [role="row"], [role="group"], div') as HTMLElement;
      expect(within(row).queryByText(label) ?? row.textContent, label).toBeTruthy();
      expect(row.textContent, `${label} chord`).toContain(chord);
    }
  });

  it('records a new chord from the next keydown and persists overrides only', async () => {
    await renderSettingsOn('Shortcuts');
    const region = await section();
    await fireEvent.click(recorder(region, 'Focus pane up'));
    await press(document.activeElement ?? document.body, { code: 'KeyK', key: 'k', ctrlKey: true, shiftKey: true });
    await waitFor(() => expect(saved()).toEqual({ focusPaneUp: 'Ctrl+Shift+K' }));
    expect(recorder(await section(), 'Focus pane up').textContent).toContain('Ctrl+Shift+K');
  });

  it('Escape cancels recording and saves nothing', async () => {
    await renderSettingsOn('Shortcuts');
    const region = await section();
    await fireEvent.click(recorder(region, 'Close pane'));
    await press(document.activeElement ?? document.body, { code: 'Escape', key: 'Escape' });
    await new Promise((resolve) => setTimeout(resolve, 40));
    expect(saved()).toEqual({});
    expect(region.queryByRole('alert')).toBeNull();
  });

  it('a chord already used by another action shows an inline error and is not saved', async () => {
    await renderSettingsOn('Shortcuts');
    const region = await section();
    await fireEvent.click(recorder(region, 'Focus pane up'));
    await press(document.activeElement ?? document.body, { code: 'ArrowRight', key: 'ArrowRight', altKey: true });
    const alert = await region.findByRole('alert');
    expect(alert.textContent).toMatch(/already|conflict|in use/i);
    expect(alert.textContent).toMatch(/Focus pane right/);
    await new Promise((resolve) => setTimeout(resolve, 40));
    expect(saved()).toEqual({});
  });

  it('a reserved or invalid chord (Ctrl+C, bare key) shows an error and is not saved', async () => {
    await renderSettingsOn('Shortcuts');
    const region = await section();
    await fireEvent.click(recorder(region, 'Close pane'));
    await press(document.activeElement ?? document.body, { code: 'KeyC', key: 'c', ctrlKey: true });
    expect((await region.findByRole('alert')).textContent).toBeTruthy();
    await fireEvent.click(recorder(region, 'Close pane'));
    await press(document.activeElement ?? document.body, { code: 'KeyQ', key: 'q' });
    expect((await region.findByRole('alert')).textContent).toBeTruthy();
    await new Promise((resolve) => setTimeout(resolve, 40));
    expect(saved()).toEqual({});
  });

  it('a bare modifier press keeps recording and does not save', async () => {
    await renderSettingsOn('Shortcuts');
    const region = await section();
    await fireEvent.click(recorder(region, 'Next command'));
    await press(document.activeElement ?? document.body, { code: 'ControlLeft', key: 'Control', ctrlKey: true });
    await new Promise((resolve) => setTimeout(resolve, 40));
    expect(saved()).toEqual({});
    await press(document.activeElement ?? document.body, { code: 'KeyJ', key: 'j', ctrlKey: true, shiftKey: true });
    await waitFor(() => expect(saved()).toEqual({ nextCommand: 'Ctrl+Shift+J' }));
  });

  it('per-row reset removes that override; Reset all restores every default', async () => {
    rust.seed('preferences', { terminalKeybindings: { closePane: 'Ctrl+Shift+Q', splitRight: 'Ctrl+Shift+R' } });
    await renderSettingsOn('Shortcuts');
    const region = await section();
    expect(recorder(region, 'Close pane').textContent).toContain('Ctrl+Shift+Q');
    await fireEvent.click(region.getByRole('button', { name: /reset.*close pane|close pane.*reset/i }));
    await waitFor(() => expect(saved()).toEqual({ splitRight: 'Ctrl+Shift+R' }));
    expect(recorder(await section(), 'Close pane').textContent).toContain('Ctrl+Shift+W');
    await fireEvent.click((await section()).getByRole('button', { name: /reset all/i }));
    await waitFor(() => expect(saved()).toEqual({}));
    expect(recorder(await section(), 'Split pane right').textContent).toContain('Alt+Shift+=');
  });

  it.each(['Backspace', 'Delete'])('%s while recording unbinds the action; per-row reset restores the default', async (key) => {
    await renderSettingsOn('Shortcuts');
    const region = await section();
    await fireEvent.click(recorder(region, 'Close pane'));
    await press(document.activeElement ?? document.body, { code: key, key });
    await waitFor(() => expect(saved()).toEqual({ closePane: '' }));
    expect(recorder(await section(), 'Close pane').textContent).toMatch(/unbound/i);
    await fireEvent.click((await section()).getByRole('button', { name: /reset.*close pane|close pane.*reset/i }));
    await waitFor(() => expect(saved()).toEqual({}));
    expect(recorder(await section(), 'Close pane').textContent).toContain('Ctrl+Shift+W');
  });
});
