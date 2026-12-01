import { render, waitFor, within } from '@testing-library/svelte';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import SettingsPanelSurface from '../../src/components/SettingsPanelSurface.svelte';
import { openSettingsPage } from '../support/settingsPageHarness';
import { defaultShellSettings } from '../../src/lib/settings';
import { createSettingsFeed } from '../support/settingsFeed';
import type { FakeStateFeed } from '../support/mockStateFeed';
import { tauriMocks } from './setup';

// Lazy speech model: `unloaded` = installed on disk, not in memory. Settings must present it as
// ready-to-load (informational), never as an error or missing, and must not poll it like `loading`. Rust pushes the model
// status on the `speech-model` feed, so there is no status pull to poll.
type Status = { state: string; source: 'installed' | 'bundled' | null; error: string | null };

function shortcutStatus() {
  return {
    revision: 1,
    bindings: Object.entries(defaultShellSettings().hotkeys).map(([action, binding], index) => ({
      action, binding, id: index + 1, active: true, reason: null, state: 'active'
    }))
  };
}

let status: Status;
let feed: FakeStateFeed;

beforeEach(() => {
  vi.useRealTimers();
  localStorage.clear();
  status = { state: 'unloaded', source: 'installed', error: null };
  feed = createSettingsFeed();
  feed.project('speech-model', () => ({ ...status }));
  const tauri = tauriMocks();
  tauri.listen.mockResolvedValue(vi.fn());
  tauri.invoke.mockImplementation(feed.wrap((command: string) => {
    if (command === 'get_standard_hotkey_status') return Promise.resolve(shortcutStatus());
    throw new Error(`Unexpected Settings IPC: ${command}`);
  }, 'settings-panel'));
});

async function mount() {
  const view = render(SettingsPanelSurface);
  await openSettingsPage(view, 'Speech');
  await waitFor(() => expect(feed.ackCalls.some((ack) => ack.topic === 'speech-model')).toBe(true));
  return { view, speech: within(view.getByRole('region', { name: 'Speech' })) };
}

describe('Settings speech model: unloaded state', () => {
  it('shows an installed-but-unloaded model as informational, not an error', async () => {
    const { speech } = await mount();
    await waitFor(() => expect(speech.getByRole('status').textContent).toMatch(/installed/i));
    const text = speech.getByRole('status').textContent ?? '';
    expect(text).toMatch(/loads? (automatically )?on first use|ready to load/i);
    expect(text).not.toMatch(/not installed|unavailable|checking|error/i);
    expect(speech.queryByRole('alert')).toBeNull();
  });

  it('keeps import actions enabled and does not poll like a loading model', async () => {
    const { speech } = await mount();
    await waitFor(() => expect(speech.getByRole('status').textContent).toMatch(/installed/i));
    expect((speech.getByRole('button', { name: 'Import speech model' }) as HTMLButtonElement).disabled).toBe(false);
    expect((speech.getByRole('button', { name: 'Import speech model folder' }) as HTMLButtonElement).disabled).toBe(false);
    // No poll timer: past the old 1 s poll period nothing but the one subscription was ever sent for the model.
    const calls = () => tauriMocks().invoke.mock.calls.length;
    const before = calls();
    await new Promise((resolve) => setTimeout(resolve, 1300));
    expect(calls()).toBe(before);
    expect(feed.subscribeCalls.filter((call) => call.topic === 'speech-model')).toHaveLength(1);
  });

  it('is visibly distinct from missing and from loading', async () => {
    status = { state: 'missing', source: null, error: null };
    const missing = await mount();
    await waitFor(() => expect(missing.speech.getByRole('status').textContent).toMatch(/not installed/i));
    missing.view.unmount();
    status = { state: 'unloaded', source: 'installed', error: null };
    const unloaded = await mount();
    await waitFor(() => expect(unloaded.speech.getByRole('status').textContent).toMatch(/installed/i));
    expect(unloaded.speech.getByRole('status').textContent).not.toMatch(/not installed/i);
    expect(unloaded.speech.getByRole('status').textContent).not.toMatch(/loading speech model/i);
  });
});
