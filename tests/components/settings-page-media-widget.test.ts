// PRD-33 (island pill update): Settings > Bars & clock has a "Now playing island" switch (hint: shows music and CPU/RAM in a pill
// you click) persisted in the `mediaWidget` preference.
import { fireEvent, waitFor, within } from '@testing-library/svelte';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { installSettingsIpc, mountSettings, type PageHarness } from '../support/settingsPageHarness';
import { tauriMocks } from './setup';

vi.mock('@tauri-apps/api/webviewWindow', () => ({ getCurrentWebviewWindow: () => ({ label: 'settings-panel', listen: tauriMocks().listen }) }));
vi.mock('@tauri-apps/api/window', () => ({ getCurrentWindow: () => ({ label: 'settings-panel', listen: tauriMocks().listen }) }));

let h: PageHarness;
beforeEach(() => { localStorage.clear(); h = installSettingsIpc(undefined, { uiState: true }); });

async function open() {
  const mounted = await mountSettings(h);
  await mounted.go('Bars & clock');
  const page = mounted.page('bars-clock');
  return { ...mounted, page };
}
const stored = () => h.ui!.value<{ mediaWidget?: boolean }>('preferences')?.mediaWidget;

describe('Bars & clock: Now playing island switch', () => {
  it('is a labelled switch, on by default, keyboard reachable', async () => {
    const { page } = await open();
    const control = within(page).getByRole('switch', { name: 'Now playing island' });
    expect(control.getAttribute('aria-checked')).toBe('true');
    expect((control as HTMLElement).tabIndex).toBeGreaterThanOrEqual(0);
    expect(control.hasAttribute('disabled')).toBe(false);
  });

  it('is no longer called plain Now playing and the CPU / Memory switches are gone from the page', async () => {
    const { page } = await open();
    expect(within(page).queryByRole('switch', { name: 'Now playing' })).toBeNull();
    expect(within(page).queryByRole('switch', { name: 'CPU' })).toBeNull();
    expect(within(page).queryByRole('switch', { name: 'Memory' })).toBeNull();
    expect(within(page).getByText(/music and CPU\/RAM/i)).toBeTruthy();
  });

  it('reflects a saved off preference', async () => {
    h.ui!.seed('preferences', { onboarding: { completedVersion: 1 }, mediaWidget: false });
    const { page } = await open();
    expect(within(page).getByRole('switch', { name: 'Now playing island' }).getAttribute('aria-checked')).toBe('false');
  });

  it('flipping it saves mediaWidget through the preferences path and round-trips', async () => {
    const { page } = await open();
    await fireEvent.click(within(page).getByRole('switch', { name: 'Now playing island' }));
    await waitFor(() => expect(stored()).toBe(false));
    await waitFor(() => expect(within(page).getByRole('switch', { name: 'Now playing island' }).getAttribute('aria-checked')).toBe('false'));
    await fireEvent.click(within(page).getByRole('switch', { name: 'Now playing island' }));
    await waitFor(() => expect(stored()).toBe(true));
  });

  it('does not disturb the status-widget flags when flipped', async () => {
    const { page } = await open();
    await fireEvent.click(within(page).getByRole('switch', { name: 'Now playing island' }));
    await waitFor(() => expect(stored()).toBe(false));
    const widgets = h.ui!.value<{ topBarWidgets?: Record<string, boolean> }>('preferences')?.topBarWidgets;
    expect(widgets === undefined || widgets.battery !== false).toBe(true);
  });

  it('a save that fails leaves the switch matching what Rust holds', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    const { page } = await open();
    h.ui!.failNextSave(new Error('disk full'));
    await fireEvent.click(within(page).getByRole('switch', { name: 'Now playing island' }));
    await waitFor(() => expect(within(page).getByRole('switch', { name: 'Now playing island' }).getAttribute('aria-checked')).toBe('true'));
    expect(stored() ?? true).toBe(true);
  });
});
