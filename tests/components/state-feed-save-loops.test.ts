import { render, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import BottomBar from '../../src/components/BottomBar.svelte';
import { ControlOrderController } from '../../src/features/top-bar/topBarControlOrder.svelte';
import { installShellPreferencesSync } from '../../src/lib/shellPreferences';
import { installShellThemeSync, subscribeShellThemes } from '../../src/lib/themes';
import { reconcileStringList, saveStringList, uiState } from '../../src/lib/uiState';
import { installBottomBarEnv, launcher, type BottomBarEnv } from '../support/bottomBarHarness';
import { createUiStateIpc } from '../support/uiStateIpc';
import { createMockEvents, createMockIpc } from '../support/mockIpc';
import { tauriMocks } from './setup';

// A writer that reacts to a state frame must not write again because of the frame of its own write (or of another
// window's write): every save here commits in the fake Rust, which republishes `ui-state` exactly as Rust does, so a
// loop shows up as an unbounded save count. Each test lets the system run, then checks that the count is small and
// stays put.

const A = 'C:\\Taskbar\\A.lnk';
const B = 'C:\\Taskbar\\B.lnk';
const C = 'C:\\Taskbar\\C.lnk';
const quiet = (ms = 150) => new Promise((resolve) => setTimeout(resolve, ms));

async function expectBounded(saves: () => number, max: number) {
  await quiet();
  const first = saves();
  expect(first).toBeLessThanOrEqual(max);
  await quiet();
  expect(saves(), 'no further writes once settled').toBe(first);
}

describe('launcher order', () => {
  let env: BottomBarEnv;
  beforeEach(() => { vi.spyOn(console, 'warn').mockImplementation(() => undefined); });
  afterEach(() => vi.restoreAllMocks());

  async function mount(order: string[] | null) {
    env = installBottomBarEnv({ windows: [], launchers: [launcher('A'), launcher('B'), launcher('C')] });
    if (order) env.uiState.seed('launcherOrder', order);
    render(BottomBar);
    await waitFor(() => expect(env.feed.subscribers('taskbar-launchers').map((sub) => sub.label)).toEqual(['bottom-bar']));
  }

  it('a saved order that differs from the first-paint list is written at most once', async () => {
    await mount([B, A]);
    await waitFor(() => expect(env.uiState.value('launcherOrder')).toEqual([B, A, C]));
    await expectBounded(() => env.uiState.saves(), 2);
    expect(env.uiState.value('launcherOrder')).toEqual([B, A, C]);
  });

  it('an absent order is written once with the live launchers and never rewritten', async () => {
    await mount(null);
    await expectBounded(() => env.uiState.saves(), 1);
  });

  it('another window saving conflicting orders again and again causes no write here and the stored order wins', async () => {
    await mount([B, A]);
    await waitFor(() => expect(env.uiState.value('launcherOrder')).toEqual([B, A, C]));
    await quiet();
    const before = env.uiState.saves();
    for (const order of [[C, B, A], [A, C, B], [B, A, C], [C, A, B]]) {
      env.uiState.seed('launcherOrder', order);
      await quiet(40);
    }
    await expectBounded(() => env.uiState.saves(), before);
    expect(env.uiState.value('launcherOrder')).toEqual([C, A, B]);
  });

  it('two writers with queued requests derived from different lists converge on the stored order', async () => {
    const ipc = createUiStateIpc();
    const mocks = tauriMocks();
    const mock = createMockIpc(ipc.handlers as never, { strict: false });
    mocks.invoke.mockImplementation(mock.invoke);
    mocks.listen.mockImplementation(createMockEvents().listen);
    const client = uiState();
    await client.whenSettled();
    ipc.seed('launcherOrder', [B, A]);
    // Both requests are queued before either runs; each derives its list when it runs.
    await Promise.all([
      reconcileStringList('launcherOrder', (current) => [...current.filter((key) => key !== C), C]),
      reconcileStringList('launcherOrder', (current) => [...current.filter((key) => key !== C), C]),
      reconcileStringList('launcherOrder', (current) => current),
    ]);
    expect(ipc.value('launcherOrder')).toEqual([B, A, C]);
    expect(ipc.saves()).toBe(1);
  });
});

describe('other writers that follow frames', () => {
  beforeEach(() => { vi.spyOn(console, 'warn').mockImplementation(() => undefined); vi.spyOn(console, 'error').mockImplementation(() => undefined); });
  afterEach(() => vi.restoreAllMocks());

  function install() {
    const events = createMockEvents();
    const ipc = createUiStateIpc(events);
    const mock = createMockIpc(ipc.handlers as never, { strict: false });
    const mocks = tauriMocks();
    mocks.invoke.mockImplementation(mock.invoke);
    mocks.listen.mockImplementation(events.listen);
    try { localStorage.clear(); } catch { /* unavailable */ }
    return { ipc, mock };
  }

  it('the top bar control order never writes in answer to its own or another window\'s frame', async () => {
    const { ipc } = install();
    const controller = new ControlOrderController({ controls: undefined } as never);
    controller.mount();
    await quiet();
    ipc.seed('controlOrder', ['sound', 'terminal', 'mic']);
    await quiet(60);
    ipc.seed('controlOrder', ['terminal', 'sound', 'mic']);
    await expectBounded(() => ipc.saves(), 0);
    controller.dispose();
  });

  it('preferences and theme frames only apply: no write follows them', async () => {
    const { ipc } = install();
    const stopPreferences = installShellPreferencesSync();
    const stopThemes = installShellThemeSync();
    const stopPickers = subscribeShellThemes(() => undefined);
    ipc.seed('preferences', { fontId: 'system', compactDensity: true });
    ipc.seed('themes', { selectedId: 'nord', customThemes: [] });
    await expectBounded(() => ipc.saves(), 0);
    stopPickers(); stopThemes(); stopPreferences();
  });

  it('saveStringList of an unchanged list is a no-op, so a frame-driven repeat cannot churn revisions', async () => {
    const { ipc } = install();
    await uiState().whenSettled();
    await saveStringList('controlOrder', ['a', 'b']);
    await saveStringList('controlOrder', ['a', 'b']);
    await saveStringList('controlOrder', ['a', 'b']);
    expect(ipc.saves()).toBe(1);
    expect(ipc.revision('controlOrder')).toBe(1);
  });
});
