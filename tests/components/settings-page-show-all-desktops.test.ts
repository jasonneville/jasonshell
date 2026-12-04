import { fireEvent, waitFor, within } from '@testing-library/svelte';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { installSettingsIpc, mountSettings, type PageHarness } from '../support/settingsPageHarness';
import { tauriMocks } from './setup';

// PRD-24: Settings > Bars & clock > "Show windows from all desktops" is bound to the Rust-owned shell setting
// `taskbar.showAllDesktops` (default false) and persists through `save_shell_settings`.
vi.mock('@tauri-apps/api/webviewWindow', () => ({ getCurrentWebviewWindow: () => ({ label: 'settings-panel', listen: tauriMocks().listen }) }));
vi.mock('@tauri-apps/api/window', () => ({ getCurrentWindow: () => ({ label: 'settings-panel', listen: tauriMocks().listen }) }));

let h: PageHarness;
beforeEach(() => { localStorage.clear(); h = installSettingsIpc(undefined, { uiState: true }); });

const NAME = 'Show windows from all desktops';

async function open() {
  const mounted = await mountSettings(h);
  await mounted.go('Bars & clock');
  const page = mounted.page('bars-clock');
  const find = () => within(page).queryByRole('switch', { name: NAME });
  if (!find()) {
    for (const expander of within(page).getAllByRole('button').filter((button) => button.getAttribute('aria-expanded') === 'false')) await fireEvent.click(expander);
  }
  return { ...mounted, page, toggle: () => within(page).getByRole('switch', { name: NAME }) };
}

describe('Bars & clock: show windows from all desktops', () => {
  it('renders as an off switch by default', async () => {
    const { toggle } = await open();
    expect(toggle().getAttribute('aria-checked')).toBe('false');
    expect((h.committed as unknown as { taskbar: { showAllDesktops: boolean } }).taskbar.showAllDesktops).toBe(false);
  });

  it('turning it on saves taskbar.showAllDesktops=true and leaves other settings intact', async () => {
    const before = structuredClone(h.committed) as Record<string, any>;
    const { toggle } = await open();
    await fireEvent.click(toggle());
    await waitFor(() => expect(h.saves).toHaveLength(1));
    const saved = h.saves[0] as unknown as Record<string, any>;
    expect(saved.taskbar.showAllDesktops).toBe(true);
    expect(saved.ui).toEqual(before.ui);
    expect(saved.search).toEqual(before.search);
    await waitFor(() => expect(toggle().getAttribute('aria-checked')).toBe('true'));
  });

  it('turning it back off saves false', async () => {
    const { toggle } = await open();
    await fireEvent.click(toggle());
    await waitFor(() => expect(toggle().getAttribute('aria-checked')).toBe('true'));
    await fireEvent.click(toggle());
    await waitFor(() => expect(h.saves).toHaveLength(2));
    expect((h.saves[1] as unknown as { taskbar: { showAllDesktops: boolean } }).taskbar.showAllDesktops).toBe(false);
  });

  it('reflects a value pushed by Rust on the settings feed', async () => {
    const { toggle } = await open();
    h.committed = { ...h.committed, taskbar: { showAllDesktops: true } } as never;
    h.feed.publish('settings', null);
    await waitFor(() => expect(toggle().getAttribute('aria-checked')).toBe('true'));
  });

  it('a settings file saved before the field existed (no taskbar key) renders off', async () => {
    const { taskbar: _omit, ...rest } = h.committed as unknown as Record<string, unknown>;
    h.committed = rest as never;
    h.feed.publish('settings', null);
    const { toggle } = await open();
    expect(toggle().getAttribute('aria-checked')).toBe('false');
  });

  it('is findable in settings search by "virtual desktop" and "task view"', async () => {
    const { view } = await mountSettings(h);
    const search = view.getByRole('searchbox', { name: 'Search settings' }) as HTMLInputElement;
    for (const term of ['virtual desktop', 'task view']) {
      await fireEvent.input(search, { target: { value: term } });
      const list = await view.findByRole('listbox', { name: 'Settings results' });
      const hit = within(list).getAllByRole('option').find((option) => option.textContent?.includes(NAME));
      expect(hit, term).toBeTruthy();
    }
  });
});
