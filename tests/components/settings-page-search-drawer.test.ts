// Contract section 6.4 (Search page + plugin details drawer).
import { fireEvent, waitFor, within } from '@testing-library/svelte';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { installSettingsIpc, mountSettings, type PageHarness, type PluginList } from '../support/settingsPageHarness';
import { tauriMocks } from './setup';

vi.mock('@tauri-apps/api/webviewWindow', () => ({ getCurrentWebviewWindow: () => ({ label: 'settings-panel', listen: tauriMocks().listen }) }));
vi.mock('@tauri-apps/api/window', () => ({ getCurrentWindow: () => ({ label: 'settings-panel', listen: tauriMocks().listen }) }));

let h: PageHarness;
beforeEach(() => {
  localStorage.clear();
  h = installSettingsIpc((harness) => {
    harness.plugins = {
      plugins: [
        { id: 'my-links', name: 'My links', description: 'Links I use', entryCount: 4, enabled: false, errors: [] },
        { id: 'work-tools', name: 'Work tools', description: null, entryCount: 12, enabled: false, errors: ['Entry gh: template needs a {query} placeholder'] }
      ],
      loadErrors: [{ file: 'broken.json', message: 'Unsupported schema version 2' }]
    };
  });
});

async function open() {
  const mounted = await mountSettings(h);
  await mounted.go('Search');
  const page = mounted.page('search');
  await waitFor(() => expect(within(page).getByRole('button', { name: 'Details for My links' })).toBeTruthy());
  return { ...mounted, page };
}

describe('Search page and plugin drawer (6.4)', () => {
  it('keeps the Clipboard history switch and Web search engine select on this page', async () => {
    const { page } = await open();
    expect(within(page).getByRole('switch', { name: 'Clipboard history' })).toBeTruthy();
    expect(page.querySelector('button.melt-select-trigger[aria-label="Web search engine"]')).toBeTruthy();
  });

  it('each plugin row has a "Details for <name>" button', async () => {
    const { page } = await open();
    expect(within(page).getByRole('button', { name: 'Details for My links' })).toBeTruthy();
    expect(within(page).getByRole('button', { name: 'Details for Work tools' })).toBeTruthy();
  });

  it('opens a modal dialog labelled by the plugin with details, enable switch, errors and load failures', async () => {
    const { page, view } = await open();
    await fireEvent.click(within(page).getByRole('button', { name: 'Details for Work tools' }));
    const dialog = await view.findByRole('dialog', { name: 'Work tools' });
    expect(dialog.getAttribute('aria-modal')).toBe('true');
    expect(within(dialog).getByRole('switch', { name: /Enable Work tools/ })).toBeTruthy();
    expect(dialog.textContent).toContain('12');
    expect(dialog.textContent).toContain('Entry gh: template needs a {query} placeholder');
    expect(dialog.textContent).toContain('broken.json');
    expect(dialog.textContent).toContain('Unsupported schema version 2');
    expect(within(dialog).getByRole('button', { name: 'Close plugin details' })).toBeTruthy();
  });

  it('enabling a plugin from the drawer saves enabledPlugins', async () => {
    const { page, view } = await open();
    await fireEvent.click(within(page).getByRole('button', { name: 'Details for My links' }));
    const dialog = await view.findByRole('dialog', { name: 'My links' });
    await fireEvent.click(within(dialog).getByRole('switch', { name: /Enable My links/ }));
    await waitFor(() => expect(h.saves).toHaveLength(1));
    expect(h.saves[0].search.enabledPlugins).toEqual(['my-links']);
  });

  it('Close plugin details closes the drawer and returns focus to the row button', async () => {
    const { page, view } = await open();
    const trigger = within(page).getByRole('button', { name: 'Details for My links' });
    trigger.focus();
    await fireEvent.click(trigger);
    const dialog = await view.findByRole('dialog', { name: 'My links' });
    await fireEvent.click(within(dialog).getByRole('button', { name: 'Close plugin details' }));
    await waitFor(() => expect(view.queryByRole('dialog')).toBeNull());
    await waitFor(() => expect(document.activeElement).toBe(trigger));
  });

  it('Escape closes only the drawer, returns focus, and leaves the panel open', async () => {
    const { page, view, hides } = await open();
    const trigger = within(page).getByRole('button', { name: 'Details for My links' });
    trigger.focus();
    await fireEvent.click(trigger);
    const dialog = await view.findByRole('dialog', { name: 'My links' });
    await fireEvent.keyDown(dialog, { key: 'Escape' });
    await waitFor(() => expect(view.queryByRole('dialog')).toBeNull());
    await waitFor(() => expect(document.activeElement).toBe(trigger));
    expect(hides()).toHaveLength(0);
    // With the drawer gone, the next Escape closes the panel as before.
    await fireEvent.keyDown(trigger, { key: 'Escape' });
    await waitFor(() => expect(hides()).toHaveLength(1));
  });

  it('marks the plugin list busy while list_search_plugins is in flight', async () => {
    const { page } = await open();
    let release!: (value: PluginList) => void;
    h.pluginReply = () => new Promise<PluginList>((resolve) => { release = resolve; });
    await fireEvent.click(within(page).getByRole('button', { name: 'Reload plugins' }));
    const group = within(page).getByRole('group', { name: 'Search plugins' });
    await waitFor(() => expect(group.getAttribute('aria-busy')).toBe('true'));
    release(h.plugins);
    await waitFor(() => expect(group.getAttribute('aria-busy')).toBe('false'));
  });
});
