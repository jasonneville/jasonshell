import { fireEvent, waitFor, within } from '@testing-library/svelte';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { installSettingsIpc, mountSettings, type PageHarness } from '../support/settingsPageHarness';
import { defaultShellSettings } from '../../src/lib/settings';
import { tauriMocks } from './setup';

// PRD-25 / WIN-23: Settings > Bars & clock > "Show bars on other monitors" is bound to the Rust-owned shell setting
// `ui.secondaryMonitorBars` (default false; old files without the key load as off) and persists through
// `save_shell_settings`. The row carries a hint about Windows' own "Show taskbar on all displays".
vi.mock('@tauri-apps/api/webviewWindow', () => ({ getCurrentWebviewWindow: () => ({ label: 'settings-panel', listen: tauriMocks().listen }) }));
vi.mock('@tauri-apps/api/window', () => ({ getCurrentWindow: () => ({ label: 'settings-panel', listen: tauriMocks().listen }) }));

let h: PageHarness;
beforeEach(() => { localStorage.clear(); h = installSettingsIpc(undefined, { uiState: true }); });

const NAME = 'Show bars on other monitors';
type Ui = { secondaryMonitorBars?: boolean };
const uiOf = (settings: unknown) => (settings as { ui: Ui }).ui;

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

describe('contract defaults', () => {
  it('the TypeScript default leaves secondary bars off', () => {
    expect((defaultShellSettings().ui as Ui).secondaryMonitorBars).toBe(false);
  });
});

describe('Bars & clock: show bars on other monitors', () => {
  it('renders as an off switch by default', async () => {
    const { toggle } = await open();
    expect(toggle().getAttribute('aria-checked')).toBe('false');
  });

  it('explains the Windows "Show taskbar on all displays" interaction next to the switch', async () => {
    const { page } = await open();
    expect(page.textContent).toMatch(/Show taskbar on all displays/);
  });

  it('turning it on saves ui.secondaryMonitorBars=true and leaves the other settings intact', async () => {
    const before = structuredClone(h.committed) as Record<string, any>;
    const { toggle } = await open();
    await fireEvent.click(toggle());
    await waitFor(() => expect(h.saves).toHaveLength(1));
    const saved = h.saves[0] as unknown as Record<string, any>;
    expect(uiOf(saved).secondaryMonitorBars).toBe(true);
    expect({ ...saved.ui, secondaryMonitorBars: undefined }).toEqual({ ...before.ui, secondaryMonitorBars: undefined });
    expect(saved.taskbar).toEqual(before.taskbar);
    expect(saved.search).toEqual(before.search);
    await waitFor(() => expect(toggle().getAttribute('aria-checked')).toBe('true'));
  });

  it('turning it back off saves false', async () => {
    const { toggle } = await open();
    await fireEvent.click(toggle());
    await waitFor(() => expect(toggle().getAttribute('aria-checked')).toBe('true'));
    await fireEvent.click(toggle());
    await waitFor(() => expect(h.saves).toHaveLength(2));
    expect(uiOf(h.saves[1]).secondaryMonitorBars).toBe(false);
  });

  it('reflects a value pushed by Rust on the settings feed', async () => {
    const { toggle } = await open();
    h.committed = { ...h.committed, ui: { ...uiOf(h.committed), secondaryMonitorBars: true } } as never;
    h.feed.publish('settings', null);
    await waitFor(() => expect(toggle().getAttribute('aria-checked')).toBe('true'));
  });

  it('a settings file saved before the field existed renders off', async () => {
    const { secondaryMonitorBars: _omit, ...ui } = uiOf(h.committed);
    h.committed = { ...h.committed, ui } as never;
    h.feed.publish('settings', null);
    const { toggle } = await open();
    expect(toggle().getAttribute('aria-checked')).toBe('false');
  });

  it('is findable in settings search by "multiple monitors", "second monitor" and "taskbar on all displays"', async () => {
    const { view } = await mountSettings(h);
    const search = view.getByRole('searchbox', { name: 'Search settings' }) as HTMLInputElement;
    for (const term of ['multiple monitors', 'second monitor', 'all displays']) {
      await fireEvent.input(search, { target: { value: term } });
      const list = await view.findByRole('listbox', { name: 'Settings results' });
      const hit = within(list).getAllByRole('option').find((option) => option.textContent?.includes(NAME));
      expect(hit, term).toBeTruthy();
    }
  });
});
