// Contract section 6.5 (Updates & power).
import { fireEvent, waitFor, within } from '@testing-library/svelte';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { UpdaterStatus } from '../../src/ipc/bindings';
import { installSettingsIpc, mountSettings, type PageHarness } from '../support/settingsPageHarness';
import { tauriMocks } from './setup';

vi.mock('@tauri-apps/api/webviewWindow', () => ({ getCurrentWebviewWindow: () => ({ label: 'settings-panel', listen: tauriMocks().listen }) }));
vi.mock('@tauri-apps/api/window', () => ({ getCurrentWindow: () => ({ label: 'settings-panel', listen: tauriMocks().listen }) }));

let h: PageHarness;
beforeEach(() => { localStorage.clear(); h = installSettingsIpc(); });

const phases: [string, UpdaterStatus, string][] = [
  ['idle', { state: 'idle', currentVersion: '0.1.0' }, 'current'],
  ['upToDate', { state: 'upToDate', currentVersion: '0.1.0' }, 'current'],
  ['available', { state: 'available', currentVersion: '0.1.0', version: '0.2.0', notes: 'Faster search.', sizeBytes: null }, 'available'],
  ['downloading', { state: 'downloading', currentVersion: '0.1.0', version: '0.2.0', downloadedBytes: 0, totalBytes: null }, 'downloading'],
  ['readyToInstall', { state: 'readyToInstall', currentVersion: '0.1.0', version: '0.2.0' }, 'ready'],
  ['error', { state: 'error', currentVersion: '0.1.0', code: 'internal' as any, message: 'Update check failed.' }, 'error'],
  ['disabled', { state: 'disabled', currentVersion: '0.1.0', reason: 'devBuild' as any, message: 'Updates are off in development builds.' }, 'disabled']
];

async function open(status?: UpdaterStatus) {
  if (status) { h.updater = status; }
  const mounted = await mountSettings(h);
  await mounted.go('Updates & power');
  return { ...mounted, page: mounted.page('updates-power') };
}

describe('Updates & power page (6.5)', () => {
  it.each(phases)('the update card carries data-update-phase for %s', async (_name, status, phase) => {
    const { page } = await open(status);
    await waitFor(() => expect(page.querySelector('[data-update-phase]')?.getAttribute('data-update-phase')).toBe(phase));
  });

  it('follows the feed from current to available to ready', async () => {
    const { page } = await open();
    const phase = () => page.querySelector('[data-update-phase]')?.getAttribute('data-update-phase');
    await waitFor(() => expect(phase()).toBe('current'));
    h.publishUpdater(phases[2][1]);
    await waitFor(() => expect(phase()).toBe('available'));
    h.publishUpdater(phases[4][1]);
    await waitFor(() => expect(phase()).toBe('ready'));
  });

  it('keeps the install confirmation copy and buttons', async () => {
    const { page, view } = await open(phases[4][1]);
    await fireEvent.click(await within(page).findByRole('button', { name: 'Install update' }));
    const dialog = await view.findByRole('alertdialog');
    expect(dialog.textContent).toContain('Install version 0.2.0?');
    expect(dialog.textContent).toMatch(/Unsaved work will be lost/);
    expect(within(dialog).getByRole('button', { name: 'Close and install' })).toBeTruthy();
    expect(within(page).getByRole('button', { name: 'Discard download' })).toBeTruthy();
  });

  it('Power actions sit in their own danger-zone region, with Exit not on this page', async () => {
    const { page, nav } = await open();
    const power = within(page).getByRole('region', { name: 'Power' });
    expect(power.matches('[data-danger-zone="true"], [data-zone="danger"], .danger-zone') || power.className.includes('danger')).toBe(true);
    for (const name of ['Sleep', 'Restart', 'Turn Off']) expect(within(power).getByRole('button', { name })).toBeTruthy();
    expect(within(page).queryByRole('button', { name: 'Exit JasonShell' })).toBeNull();
    expect(within(nav).getByRole('button', { name: 'Exit JasonShell' })).toBeTruthy();
    expect(page.querySelector('[data-update-phase]')!.closest('[role="region"][aria-label="Power"]')).toBeNull();
  });

  it('power confirmation stays inline: Cancel dismisses with no native action', async () => {
    const { page } = await open();
    const power = within(page).getByRole('region', { name: 'Power' });
    await fireEvent.click(within(power).getByRole('button', { name: 'Restart' }));
    const confirm = await within(power).findByRole('alertdialog');
    await fireEvent.click(within(confirm).getByRole('button', { name: 'Cancel' }));
    await waitFor(() => expect(within(power).queryByRole('alertdialog')).toBeNull());
    expect(h.calls('trigger_system_power_action')).toHaveLength(0);
  });
});
