// PRD-55 first run: the top bar opens Settings once per boot, only from a Rust-confirmed ui-state snapshot whose
// preferences.onboarding.completedVersion is below ONBOARDING_VERSION. Production-mounted TopBar; only the native boundary is mocked.
import { cleanup, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import TopBar from '../../src/components/TopBar.svelte';
import { ONBOARDING_VERSION, resetOnboardingForTests } from '../../src/features/onboarding/onboarding';
import { installTopBarEnv, type TopBarEnv } from '../support/topBarHarness';

vi.mock('@tauri-apps/api/event', async () => (await import('../support/topBarHarness')).eventMockFactory());
vi.mock('@tauri-apps/api/window', async () => (await import('../support/topBarHarness')).windowMockFactory());
vi.mock('@tauri-apps/api/webviewWindow', async () => (await import('../support/topBarHarness')).webviewMockFactory());

let env: TopBarEnv;
const settle = (ms = 80) => new Promise((resolve) => setTimeout(resolve, ms));
const shows = () => env.ipc.callsOf('show_settings_panel' as never).length;

beforeEach(() => {
  resetOnboardingForTests();
  env = installTopBarEnv();
});
afterEach(() => { cleanup(); });

async function mountBar() {
  render(TopBar);
  await screen.findByRole('button', { name: 'Open search' });
  await waitFor(() => expect(env.feed.ackCalls.some((ack) => ack.topic === 'settings')).toBe(true));
}
const cachePreferences = (value: unknown) => localStorage.setItem('jasonshell.uiPreferences', JSON.stringify(value));

describe('first-run Settings open', () => {
  it('opens Settings once for a fresh install (confirmed snapshot, no preferences yet), anchored and not as a toggle', async () => {
    await mountBar();
    await waitFor(() => expect(shows()).toBe(1));
    const request = env.ipc.argsOf('show_settings_panel' as never)[0].request as { anchorLeft: number; anchorWidth: number; toggle?: boolean };
    expect(typeof request.anchorLeft).toBe('number');
    expect(typeof request.anchorWidth).toBe('number');
    expect(request.toggle).not.toBe(true);
  });

  it.each([
    ['completedVersion null', { onboarding: { completedVersion: null } }],
    ['completedVersion 0', { onboarding: { completedVersion: 0 } }],
    ['garbage completedVersion', { onboarding: { completedVersion: 'yes' } }],
    ['garbage onboarding', { onboarding: 'done' }],
    ['unrelated preferences only', { fontId: 'inter' }]
  ])('opens for an incomplete saved preference (%s)', async (_name, preferences) => {
    env.uiState.seed('preferences', preferences);
    await mountBar();
    await waitFor(() => expect(shows()).toBe(1));
  });

  it.each([ONBOARDING_VERSION, ONBOARDING_VERSION + 1])('does not open when completedVersion is %i', async (version) => {
    env.uiState.seed('preferences', { onboarding: { completedVersion: version } });
    await mountBar();
    await settle();
    expect(shows()).toBe(0);
  });

  it('waits for the Rust snapshot: nothing opens while ui-state is held, even with an incomplete first-paint cache', async () => {
    cachePreferences({ onboarding: { completedVersion: null } });
    env.feed.hold('ui-state');
    await mountBar();
    await settle(150);
    expect(shows()).toBe(0);
    env.feed.release('ui-state');
    await waitFor(() => expect(shows()).toBe(1));
  });

  it('a held snapshot that turns out completed never opens Settings', async () => {
    cachePreferences({});
    env.uiState.seed('preferences', { onboarding: { completedVersion: 1 } });
    env.feed.hold('ui-state');
    await mountBar();
    await settle(100);
    env.feed.release('ui-state');
    await settle(150);
    expect(shows()).toBe(0);
  });

  it('a stale first-paint cache that says incomplete does not beat a confirmed completed snapshot', async () => {
    env.uiState.seed('preferences', { onboarding: { completedVersion: 1 } });
    cachePreferences({ onboarding: { completedVersion: null } });
    await mountBar();
    await settle();
    expect(shows()).toBe(0);
  });

  it('stays closed offline: when the ui-state feed fails there is no confirmed snapshot', async () => {
    cachePreferences({ onboarding: { completedVersion: null } });
    env.feed.fail('ui-state', 'unavailable');
    await mountBar();
    await settle(150);
    expect(shows()).toBe(0);
    expect(screen.getByRole('button', { name: 'Open search' })).toBeTruthy();
  });

  it('opens only once per boot: later preference changes and a remounted bar do not reopen it', async () => {
    await mountBar();
    await waitFor(() => expect(shows()).toBe(1));
    env.uiState.seed('preferences', { fontId: 'inter', onboarding: { completedVersion: null } });
    env.uiState.seed('preferences', { fontId: 'inter', onboarding: { completedVersion: 0 } });
    await settle(120);
    expect(shows()).toBe(1);

    cleanup();
    await mountBar();
    await settle(150);
    expect(shows()).toBe(1);
  });

  it('does not open for a bar that mounts after the user completed the tour in another window', async () => {
    await mountBar();
    await waitFor(() => expect(shows()).toBe(1));
    env.uiState.seed('preferences', { onboarding: { completedVersion: 1 } });
    cleanup();
    resetOnboardingForTests();
    await mountBar();
    await settle(150);
    expect(shows()).toBe(1);
  });
});
