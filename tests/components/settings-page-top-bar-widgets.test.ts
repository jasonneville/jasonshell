// PRD-34 (island pill update): Settings > Bars & clock keeps one switch per remaining top-bar status widget (battery, network, disk),
// persisted in the `topBarWidgets` preference. CPU and Memory switches are gone (those metrics live in the island panel); the
// `cpu`/`memory` flags stay in the stored object for back-compat.
import { fireEvent, waitFor, within } from '@testing-library/svelte';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { installSettingsIpc, mountSettings, type PageHarness } from '../support/settingsPageHarness';
import { tauriMocks } from './setup';

vi.mock('@tauri-apps/api/webviewWindow', () => ({ getCurrentWebviewWindow: () => ({ label: 'settings-panel', listen: tauriMocks().listen }) }));
vi.mock('@tauri-apps/api/window', () => ({ getCurrentWindow: () => ({ label: 'settings-panel', listen: tauriMocks().listen }) }));

let h: PageHarness;
beforeEach(() => { localStorage.clear(); h = installSettingsIpc(undefined, { uiState: true }); });

const NAMES = ['Battery', 'Network', 'Disk'] as const;
const KEYS: Record<(typeof NAMES)[number], string> = { Battery: 'battery', Network: 'network', Disk: 'disk' };
const DEFAULTS = { battery: true, network: true, cpu: true, memory: true, disk: false };

async function open() {
  const mounted = await mountSettings(h);
  await mounted.go('Bars & clock');
  const page = mounted.page('bars-clock');
  const widgets = within(page).getByRole('group', { name: 'Top bar widgets' });
  return { ...mounted, page, widgets };
}
const stored = () => (h.ui!.value<{ topBarWidgets?: Record<string, boolean> }>('preferences')?.topBarWidgets);

describe('Bars & clock: top bar widgets', () => {
  it('lists exactly battery, network and disk with the default states (disk off, the rest on)', async () => {
    const { widgets } = await open();
    const switches = within(widgets).getAllByRole('switch');
    expect(switches.map((node) => node.getAttribute('aria-label') ?? node.textContent!.trim())).toEqual([...NAMES]);
    expect(within(widgets).queryByRole('switch', { name: 'CPU' })).toBeNull();
    expect(within(widgets).queryByRole('switch', { name: 'Memory' })).toBeNull();
    for (const name of NAMES) {
      const control = within(widgets).getByRole('switch', { name });
      expect(control.getAttribute('aria-checked'), name).toBe(String(DEFAULTS[KEYS[name] as keyof typeof DEFAULTS]));
    }
  });

  it('reflects saved preferences', async () => {
    h.ui!.seed('preferences', { onboarding: { completedVersion: 1 }, topBarWidgets: { battery: false, network: false, cpu: true, memory: false, disk: true } });
    const { widgets } = await open();
    const state = (name: string) => within(widgets).getByRole('switch', { name }).getAttribute('aria-checked');
    expect([state('Battery'), state('Network'), state('Disk')]).toEqual(['false', 'false', 'true']);
  });

  it.each(NAMES)('flipping %s saves only that flag through the preferences path', async (name) => {
    const { widgets } = await open();
    const control = within(widgets).getByRole('switch', { name });
    const before = control.getAttribute('aria-checked') === 'true';
    await fireEvent.click(control);
    await waitFor(() => expect(stored()?.[KEYS[name]]).toBe(!before));
    expect(stored()).toEqual({ ...DEFAULTS, [KEYS[name]]: !before });
    await waitFor(() => expect(within(widgets).getByRole('switch', { name }).getAttribute('aria-checked')).toBe(String(!before)));
    // And back: the value round-trips.
    await fireEvent.click(within(widgets).getByRole('switch', { name }));
    await waitFor(() => expect(stored()?.[KEYS[name]]).toBe(before));
  });

  it('a save that fails leaves the switch matching what Rust holds', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    const { widgets } = await open();
    h.ui!.failNextSave(new Error('disk full'));
    await fireEvent.click(within(widgets).getByRole('switch', { name: 'Disk' }));
    await waitFor(() => expect(within(widgets).getByRole('switch', { name: 'Disk' }).getAttribute('aria-checked')).toBe('false'));
    expect(stored()?.disk ?? false).toBe(false);
  });

  it('every switch is keyboard reachable', async () => {
    const { widgets } = await open();
    for (const name of NAMES) {
      const control = within(widgets).getByRole('switch', { name }) as HTMLElement;
      expect(control.tabIndex, name).toBeGreaterThanOrEqual(0);
      expect(control.hasAttribute('disabled'), name).toBe(false);
    }
  });
});
