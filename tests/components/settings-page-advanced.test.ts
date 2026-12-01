// Contract section 6.6 (Advanced / Ledger).
import { waitFor, within } from '@testing-library/svelte';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { SETTINGS_REGISTRY } from '../../src/features/settings/settingsRegistry';
import { installSettingsIpc, mountSettings, type PageHarness } from '../support/settingsPageHarness';
import { tauriMocks } from './setup';

vi.mock('@tauri-apps/api/webviewWindow', () => ({ getCurrentWebviewWindow: () => ({ label: 'settings-panel', listen: tauriMocks().listen }) }));
vi.mock('@tauri-apps/api/window', () => ({ getCurrentWindow: () => ({ label: 'settings-panel', listen: tauriMocks().listen }) }));

let h: PageHarness;
beforeEach(() => { localStorage.clear(); });

const rowFor = (page: HTMLElement, label: string) => {
  const entry = SETTINGS_REGISTRY.find((item) => item.page === 'advanced' && item.label === label)!;
  return page.querySelector(`[data-setting-id="${entry.id}"]`) as HTMLElement;
};
async function open(customized: boolean) {
  h = installSettingsIpc((harness) => {
    if (customized) harness.committed.quickCommands = { ...harness.committed.quickCommands, completionSound: 'quiet-tick' } as any;
  });
  const mounted = await mountSettings(h);
  await mounted.go('Advanced');
  const page = mounted.page('advanced');
  await waitFor(() => expect(page.querySelector('button.melt-select-trigger[aria-label="Completion sound"]')?.hasAttribute('disabled')).toBe(false));
  return { ...mounted, page };
}

describe('Advanced page (6.6)', () => {
  it('lists the Stack Browser terminal and Completion sound rows, each with its stored key in <code>', async () => {
    const { page } = await open(false);
    const stack = rowFor(page, 'Stack Browser terminal');
    const sound = rowFor(page, 'Completion sound');
    expect(stack.querySelector('code')?.textContent).toBe('stackTerminalProfile');
    expect(sound.querySelector('code')?.textContent).toBe('quickCommands.completionSound');
    expect(stack.querySelector('button.melt-select-trigger[aria-label="Stack Browser terminal"]')).toBeTruthy();
    expect(sound.querySelector('button.melt-select-trigger[aria-label="Completion sound"]')).toBeTruthy();
    expect(within(sound).getByRole('button', { name: /^Preview/i })).toBeTruthy();
  });

  it('shows no Modified marker when values equal their defaults', async () => {
    const { page } = await open(false);
    expect(within(rowFor(page, 'Stack Browser terminal')).queryByText('Modified')).toBeNull();
    expect(within(rowFor(page, 'Completion sound')).queryByText('Modified')).toBeNull();
  });

  it('shows a Modified marker only on the row whose value differs from its default', async () => {
    const { page } = await open(true);
    expect(within(rowFor(page, 'Completion sound')).getByText('Modified')).toBeTruthy();
    expect(within(rowFor(page, 'Stack Browser terminal')).queryByText('Modified')).toBeNull();
  });
});
