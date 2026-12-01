// Tier 3 item 3 (U2) RED component tests (mocked IPC): Settings > Search gets "Clipboard history" and "Search plugins".
// Contract: item-3-contract U2. Toggles save immediately through the existing merge-into-fresh-settings path
// (`save_shell_settings`); plugin status comes from the settings-only `list_search_plugins` command.
import type { RenderResult } from '@testing-library/svelte';
import { fireEvent, render, waitFor, within } from '@testing-library/svelte';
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

type PluginStatus = { id: string; name: string; description: string | null; entryCount: number; enabled: boolean; errors: string[] };
type PluginList = { plugins: PluginStatus[]; loadErrors: Array<{ file: string; message: string }> };

let stored: any;
let saves: any[];
let pluginList: PluginList;
let pluginCalls: any[];
let pluginFailure: string | null;
let feed: FakeStateFeed;

beforeEach(() => {
  localStorage.clear();
  saves = [];
  pluginCalls = [];
  pluginFailure = null;
  stored = defaultShellSettings();
  // Rust owns the settings: frames are projected from the stored copy and every committed save announces itself.
  feed = createSettingsFeed();
  feed.project('settings', () => structuredClone(stored));
  pluginList = {
    plugins: [
      { id: 'my-links', name: 'My links', description: 'Links I use', entryCount: 4, enabled: false, errors: [] },
      { id: 'work-tools', name: 'Work tools', description: null, entryCount: 12, enabled: false, errors: ['Entry gh: template needs a {query} placeholder'] }
    ],
    loadErrors: [{ file: 'broken.json', message: 'Unsupported schema version 2' }]
  };
  tauriMocks().listen.mockResolvedValue(vi.fn());
  tauriMocks().invoke.mockImplementation(feed.wrap(async (command: string, args?: any) => {
    if (command === 'save_shell_settings') {
      const settings = structuredClone(args.settings);
      saves.push(settings);
      stored = settings;
      feed.publish('settings', null);
      return structuredClone(settings);
    }
    if (command === 'list_search_plugins') {
      pluginCalls.push(args);
      if (pluginFailure) throw new Error(pluginFailure);
      const enabled = new Set<string>(stored.search?.enabledPlugins ?? []);
      return { ...structuredClone(pluginList), plugins: pluginList.plugins.map((plugin) => ({ ...plugin, enabled: enabled.has(plugin.id) })) };
    }
    if (command === 'get_standard_hotkey_status') return { revision: 1, bindings: [] };
    if (command === 'get_shell_shutdown_status') return { attemptId: '', state: 'blocked', phase: 'running', canCancel: false, blockers: [], failedSteps: [], completedSteps: [] };
    return null;
  }, 'settings-panel'));
});

const section = (view: RenderResult<any>) => view.getByRole('region', { name: 'Search' });
async function ready(view: RenderResult<any>) {
  await waitFor(() => expect(within(section(view)).getByRole('switch', { name: 'Clipboard history' }).hasAttribute('disabled')).toBe(false));
  return section(view);
}

describe('Settings > Search > Clipboard history', () => {
  it('is a labelled switch that is off by default and describes what is stored', async () => {
    const view = await renderSettingsOn('Search');
    const search = await ready(view);
    const toggle = within(search).getByRole('switch', { name: 'Clipboard history' });
    expect(toggle.getAttribute('aria-checked')).toBe('false');
    const describedBy = toggle.getAttribute('aria-describedby');
    expect(describedBy).toBeTruthy();
    const description = document.getElementById(describedBy!)!.textContent!.toLowerCase();
    for (const fact of ['text only', 'memory', '25', 'lock']) expect(description, fact).toContain(fact);
  });

  it('reflects a stored true value', async () => {
    stored.search = { ...stored.search, clipboardHistory: true };
    const view = await renderSettingsOn('Search');
    const search = await ready(view);
    expect(within(search).getByRole('switch', { name: 'Clipboard history' }).getAttribute('aria-checked')).toBe('true');
  });

  it('turning it on saves once with only search.clipboardHistory changed', async () => {
    const view = await renderSettingsOn('Search');
    const search = await ready(view);
    const before = structuredClone(stored);
    await userEvent.setup().click(within(search).getByRole('switch', { name: 'Clipboard history' }));
    await waitFor(() => expect(saves).toHaveLength(1));
    const expected = structuredClone(before);
    expected.search = { ...expected.search, clipboardHistory: true };
    expect(saves[0]).toEqual(expected);
    await waitFor(() => expect(within(search).getByRole('switch', { name: 'Clipboard history' }).getAttribute('aria-checked')).toBe('true'));
  });

  it('turning it off saves false immediately without a confirmation dialog', async () => {
    stored.search = { ...stored.search, clipboardHistory: true };
    const view = await renderSettingsOn('Search');
    const search = await ready(view);
    await userEvent.setup().click(within(search).getByRole('switch', { name: 'Clipboard history' }));
    await waitFor(() => expect(saves).toHaveLength(1));
    expect(saves[0].search.clipboardHistory).toBe(false);
    expect(view.queryByRole('alertdialog')).toBeNull();
    expect(view.queryByRole('dialog')).toBeNull();
  });

  it('keyboard Space toggles it', async () => {
    const view = await renderSettingsOn('Search');
    const search = await ready(view);
    const toggle = within(search).getByRole('switch', { name: 'Clipboard history' });
    toggle.focus();
    await userEvent.setup().keyboard(' ');
    await waitFor(() => expect(saves).toHaveLength(1));
    expect(saves[0].search.clipboardHistory).toBe(true);
  });

  it('is disabled until settings load', async () => {
    // Rust has not produced the first `settings` snapshot yet.
    feed.hold('settings');
    const view = await renderSettingsOn('Search');
    await waitFor(() => expect(within(section(view)).getByRole('switch', { name: 'Clipboard history' }).hasAttribute('disabled')).toBe(true));
    feed.release('settings');
    await waitFor(() => expect(within(section(view)).getByRole('switch', { name: 'Clipboard history' }).hasAttribute('disabled')).toBe(false));
  });
});

describe('Settings > Search > Search plugins', () => {
  it('lists every plugin with name, description, entry count and an off switch by default', async () => {
    const view = await renderSettingsOn('Search');
    const search = await ready(view);
    const group = await within(search).findByRole('group', { name: 'Search plugins' });
    for (const plugin of pluginList.plugins) {
      const toggle = await within(group).findByRole('switch', { name: `Enable ${plugin.name}` });
      expect(toggle.getAttribute('aria-checked')).toBe('false');
      expect(group.textContent).toContain(String(plugin.entryCount));
    }
    expect(group.textContent).toContain('Links I use');
  });

  it('shows per-plugin errors and load errors by file name without leaking paths', async () => {
    const view = await renderSettingsOn('Search');
    const search = await ready(view);
    const group = await within(search).findByRole('group', { name: 'Search plugins' });
    await within(group).findByRole('switch', { name: 'Enable Work tools' });
    expect(group.textContent).toContain('template needs a {query} placeholder');
    expect(group.textContent).toContain('broken.json');
    expect(group.textContent).toContain('Unsupported schema version 2');
    expect(group.textContent).not.toMatch(/[A-Za-z]:\\/);
  });

  it('enabling a plugin saves search.enabledPlugins with that id appended and nothing else changed', async () => {
    const view = await renderSettingsOn('Search');
    const search = await ready(view);
    const before = structuredClone(stored);
    await userEvent.setup().click(await within(search).findByRole('switch', { name: 'Enable My links' }));
    await waitFor(() => expect(saves).toHaveLength(1));
    const expected = structuredClone(before);
    expected.search = { ...expected.search, enabledPlugins: ['my-links'] };
    expect(saves[0]).toEqual(expected);
    await userEvent.setup().click(await within(search).findByRole('switch', { name: 'Enable Work tools' }));
    await waitFor(() => expect(saves).toHaveLength(2));
    expect(saves[1].search.enabledPlugins).toEqual(['my-links', 'work-tools']);
  });

  it('disabling removes only that id', async () => {
    stored.search = { ...stored.search, enabledPlugins: ['my-links', 'work-tools'] };
    const view = await renderSettingsOn('Search');
    const search = await ready(view);
    const toggle = await within(search).findByRole('switch', { name: 'Enable My links' });
    await waitFor(() => expect(toggle.getAttribute('aria-checked')).toBe('true'));
    await userEvent.setup().click(toggle);
    await waitFor(() => expect(saves).toHaveLength(1));
    expect(saves[0].search.enabledPlugins).toEqual(['work-tools']);
  });

  it('keeps an enabled id whose plugin file disappeared visible so it can be switched off', async () => {
    stored.search = { ...stored.search, enabledPlugins: ['my-links', 'gone-plugin'] };
    const view = await renderSettingsOn('Search');
    const search = await ready(view);
    const group = await within(search).findByRole('group', { name: 'Search plugins' });
    const orphan = await within(group).findByRole('switch', { name: /Enable gone-plugin/ });
    expect(orphan.getAttribute('aria-checked')).toBe('true');
    expect(group.textContent).toMatch(/not found|missing/i);
  });

  it('Reload plugins asks Rust to rescan and refreshes the list', async () => {
    const view = await renderSettingsOn('Search');
    const search = await ready(view);
    await within(search).findByRole('switch', { name: 'Enable My links' });
    const callsBefore = pluginCalls.length;
    pluginList = { plugins: [{ id: 'fresh', name: 'Fresh plugin', description: null, entryCount: 1, enabled: false, errors: [] }], loadErrors: [] };
    await fireEvent.click(within(search).getByRole('button', { name: 'Reload plugins' }));
    await within(search).findByRole('switch', { name: 'Enable Fresh plugin' });
    expect(pluginCalls.length).toBe(callsBefore + 1);
    expect(pluginCalls.at(-1)).toEqual({ request: { reload: true } });
    expect(within(search).queryByRole('switch', { name: 'Enable My links' })).toBeNull();
  });

  it('shows an honest empty state with the folder name when no plugin exists', async () => {
    pluginList = { plugins: [], loadErrors: [] };
    const view = await renderSettingsOn('Search');
    const search = await ready(view);
    const group = await within(search).findByRole('group', { name: 'Search plugins' });
    await waitFor(() => expect(group.textContent).toContain('search-plugins'));
    expect(within(group).queryAllByRole('switch')).toHaveLength(0);
  });

  it('a failed list shows an alert and leaves the clipboard switch usable', async () => {
    pluginFailure = 'plugin scan failed';
    const view = await renderSettingsOn('Search');
    const search = await ready(view);
    await waitFor(() => expect(within(search).getByRole('alert').textContent).toContain('plugin scan failed'));
    expect(within(search).getByRole('switch', { name: 'Clipboard history' }).hasAttribute('disabled')).toBe(false);
  });

  it('plugin switches never write when the list was not loaded', async () => {
    pluginFailure = 'plugin scan failed';
    const view = await renderSettingsOn('Search');
    await ready(view);
    await new Promise((resolve) => setTimeout(resolve, 30));
    expect(saves).toHaveLength(0);
  });
});
