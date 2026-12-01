import type { RenderResult } from '@testing-library/svelte';
import { render, waitFor } from '@testing-library/svelte';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import SettingsPanelSurface from '../../src/components/SettingsPanelSurface.svelte';
import { renderSettingsOn } from '../support/settingsPageHarness';
import { defaultShellSettings } from '../../src/lib/settings';
import { createSettingsFeed } from '../support/settingsFeed';
import type { FakeStateFeed } from '../support/mockStateFeed';
import { tauriMocks } from './setup';

vi.mock('@tauri-apps/api/webviewWindow', () => ({ getCurrentWebviewWindow: () => ({ label: 'settings-panel', listen: (name: string, handler: unknown) => tauriMocks().listen(name, handler, { target: { kind: 'WebviewWindow', label: 'settings-panel' } }) }) }));
vi.mock('@tauri-apps/api/window', () => ({ getCurrentWindow: () => ({ label: 'settings-panel', listen: tauriMocks().listen }) }));

let stored: any;
let feed: FakeStateFeed;
let saves: any[];
let previews: any[];
let previewHook: ((args: any) => Promise<any>) | null;

beforeEach(() => {
  localStorage.clear();
  saves = []; previews = []; previewHook = null;
  stored = defaultShellSettings();
  feed = createSettingsFeed();
  feed.project('settings', () => structuredClone(stored));
  tauriMocks().listen.mockResolvedValue(vi.fn());
  tauriMocks().invoke.mockImplementation(feed.wrap(async (command: string, args?: any) => {
    if (command === 'save_shell_settings') {
      const settings = structuredClone(args.settings);
      saves.push(settings);
      stored = settings;
      feed.publish('settings', null);
      return structuredClone(settings);
    }
    if (command === 'preview_completion_sound') {
      previews.push(args);
      return previewHook ? previewHook(args) : null;
    }
    if (command === 'get_standard_hotkey_status') return { revision: 1, bindings: [] };
    if (command === 'get_shell_shutdown_status') return { attemptId: '', state: 'blocked', phase: 'running', canCancel: false, blockers: [], failedSteps: [], completedSteps: [] };
    if (command === 'hide_settings_panel') return null;
    return null;
  }, 'settings-panel'));
});

const trigger = (view: RenderResult<any>) => view.container.querySelector<HTMLButtonElement>('button.melt-select-trigger[aria-label="Completion sound"]')!;
const ready = (view: RenderResult<any>) => waitFor(() => { expect(trigger(view)).toBeTruthy(); expect(trigger(view).matches(':disabled')).toBe(false); });
async function choose(view: RenderResult<any>, option: string) {
  const user = userEvent.setup();
  await user.click(trigger(view));
  await user.click(await view.findByRole('option', { name: option, hidden: true }));
}
const previewButton = (view: RenderResult<any>) => view.getByRole('button', { name: /^preview/i });

describe('Settings "Completion sound"', () => {
  it('shows Droplet by default and lists the seven sounds in order', async () => {
    const view = await renderSettingsOn('Advanced');
    await ready(view);
    expect(trigger(view).textContent).toContain('Droplet');
    await userEvent.setup().click(trigger(view));
    // Scope to this select's own listbox: other Settings selects have options too.
    const listboxId = trigger(view).getAttribute('aria-controls');
    let listbox: Element | null = listboxId ? document.getElementById(listboxId) : null;
    if (!listbox) listbox = (await view.findAllByRole('listbox', { hidden: true })).find((box) => box.querySelector('[data-label="Droplet"]')) ?? null;
    expect(listbox, 'Completion sound listbox').toBeTruthy();
    const names = [...listbox!.querySelectorAll('[role="option"]')].map((o) => o.textContent?.replace('✓', '').trim());
    expect(names).toEqual(['Droplet', 'Confirmation Trill', 'Quiet Tick', 'Kalimba Pluck', 'Marimba Fifth', 'Warm FM Bell', 'Settle']);
  });

  it('shows the stored sound, and Droplet when the stored value is unknown', async () => {
    stored.quickCommands = { ...stored.quickCommands, completionSound: 'settle' };
    const view = await renderSettingsOn('Advanced');
    await waitFor(() => expect(trigger(view)?.textContent).toContain('Settle'));
    view.unmount();
    stored.quickCommands = { ...stored.quickCommands, completionSound: 'bogus' };
    const other = await renderSettingsOn('Advanced');
    await waitFor(() => expect(trigger(other)?.textContent).toContain('Droplet'));
  });

  it('choosing Quiet Tick saves once with quickCommands.completionSound quiet-tick and every other field unchanged', async () => {
    const view = await renderSettingsOn('Advanced');
    await ready(view);
    const before = structuredClone(stored);
    await choose(view, 'Quiet Tick');
    await waitFor(() => expect(saves).toHaveLength(1));
    const expected = structuredClone(before);
    expected.quickCommands = { ...expected.quickCommands, completionSound: 'quiet-tick' };
    expect(saves[0]).toEqual(expected);
    await waitFor(() => expect(trigger(view).textContent).toContain('Quiet Tick'));
  });

  it('Preview plays the currently selected sound without saving', async () => {
    const view = await renderSettingsOn('Advanced');
    await ready(view);
    await userEvent.setup().click(previewButton(view));
    await waitFor(() => expect(previews).toEqual([{ sound: 'droplet' }]));
    await choose(view, 'Kalimba Pluck');
    await waitFor(() => expect(saves).toHaveLength(1));
    await userEvent.setup().click(previewButton(view));
    await waitFor(() => expect(previews.at(-1)).toEqual({ sound: 'kalimba-pluck' }));
    expect(saves).toHaveLength(1);
  });

  it('a failed preview shows non-blocking feedback, keeps the setting, and Preview stays usable', async () => {
    const view = await renderSettingsOn('Advanced');
    await ready(view);
    await choose(view, 'Marimba Fifth');
    await waitFor(() => expect(saves).toHaveLength(1));
    previewHook = async () => { throw new Error('audio device unavailable'); };
    await userEvent.setup().click(previewButton(view));
    await waitFor(() => expect(view.container.textContent).toContain('audio device unavailable'));
    expect(saves).toHaveLength(1);
    expect(stored.quickCommands.completionSound).toBe('marimba-fifth');
    expect(trigger(view).textContent).toContain('Marimba Fifth');
    expect(trigger(view).matches(':disabled')).toBe(false);
    expect(previewButton(view).matches(':disabled')).toBe(false);
    previewHook = null;
    await userEvent.setup().click(previewButton(view));
    await waitFor(() => expect(previews).toHaveLength(2));
    await waitFor(() => expect(view.container.textContent).not.toContain('audio device unavailable'));
  });
});
