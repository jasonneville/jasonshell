// Quick Commands declared inputs, Phase 2: the other two ways a command that needs its inputs reaches the panel.
//  - hotkey / voice / CLI: Rust emits `quick-command-notification:open-panel` with `{ id, focusInputs }`;
//  - Ctrl+K Run: the search action follow-up `{ kind: 'revealQuickCommand', commandId, focusInputs }`.
// Behaviour with mocked IPC; no native shell.
import { render, screen, waitFor } from '@testing-library/svelte';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import TopBar from '../../src/components/TopBar.svelte';
import { SearchActivator, type SearchActivationDeps } from '../../src/features/top-bar/topBarSearchActivation';
import { installTopBarEnv, type TopBarEnv } from '../support/topBarHarness';

vi.mock('@tauri-apps/api/event', async () => (await import('../support/topBarHarness')).eventMockFactory());
vi.mock('@tauri-apps/api/window', async () => (await import('../support/topBarHarness')).windowMockFactory());
vi.mock('@tauri-apps/api/webviewWindow', async () => (await import('../support/topBarHarness')).webviewMockFactory());

let env: TopBarEnv;

beforeEach(() => { env = installTopBarEnv(); });

async function mount() {
  render(TopBar);
  await screen.findByRole('button', { name: 'Open search' });
  await waitFor(() => expect(env.events.listenerCount('quick-command-notification:open-panel')).toBe(1));
  for (let attempt = 0; attempt < 200 && !env.feed.ackCalls.some((ack) => ack.topic === 'settings'); attempt += 1) await new Promise((resolve) => setTimeout(resolve, 5));
  await waitFor(() => expect(env.commands()).toContain('resize_shell_bar'));
  await new Promise((resolve) => setTimeout(resolve, 30));
  env.ipc.reset();
}
const shown = () => env.ipc.callsOf('show_command_panel' as never);
const request = (index = 0) => env.ipc.argsOf('show_command_panel' as never)[index].request as Record<string, unknown>;

describe('automation open-panel event', () => {
  it('routes a kind:command payload to the saved command and forwards focusInputs: true', async () => {
    await mount();
    await env.events.emit('quick-command-notification:open-panel', { id: 'release', kind: 'command', focusInputs: true });
    await waitFor(() => expect(shown()).toHaveLength(1));
    expect(request()).toMatchObject({ commandId: 'release', focusInputs: true });
    expect(request().notificationId).toBeUndefined();
  });

  it('a kind:command payload without focusInputs reveals the command without focusing', async () => {
    await mount();
    await env.events.emit('quick-command-notification:open-panel', { id: 'release', kind: 'command', focusInputs: false });
    await waitFor(() => expect(shown()).toHaveLength(1));
    expect(request().commandId).toBe('release');
    expect(request().notificationId).toBeUndefined();
    expect(request().focusInputs ?? false).toBe(false);
  });

  it('a legacy { id } payload with no kind stays on the notification path', async () => {
    await mount();
    await env.events.emit('quick-command-notification:open-panel', { id: 'note-7' });
    await waitFor(() => expect(shown()).toHaveLength(1));
    expect(request(0).notificationId).toBe('note-7');
    expect(request(0).commandId).toBeUndefined();
    expect(request(0).focusInputs ?? false).toBe(false);
  });

  it('focusInputs without kind:command is not honoured, and a non-boolean value is never coerced', async () => {
    await mount();
    await env.events.emit('quick-command-notification:open-panel', { id: 'note-8', focusInputs: true });
    await waitFor(() => expect(shown()).toHaveLength(1));
    expect(request(0).notificationId).toBe('note-8');
    expect(request(0).focusInputs ?? false).toBe(false);
    await env.events.emit('quick-command-notification:open-panel', { id: 'release', kind: 'command', focusInputs: 'yes' });
    await waitFor(() => expect(shown()).toHaveLength(2));
    expect(request(1).commandId).toBe('release');
    expect(request(1).focusInputs ?? false).toBe(false);
  });
});

describe('Ctrl+K Run follow-up', () => {
  const make = () => {
    const deps = {
      openWindows: () => [],
      reportFailure: vi.fn(),
      revealQuickCommand: vi.fn(async () => undefined),
      openStackPath: vi.fn(async () => undefined),
      closePanel: vi.fn(async () => undefined),
      openSettings: vi.fn(async () => undefined),
      rerunQuery: vi.fn(),
      resultsSequence: () => 1
    } satisfies SearchActivationDeps;
    return { deps, activator: new SearchActivator(deps) };
  };

  it('reveals the command with focusInputs: true when Rust asks for it', async () => {
    const { deps, activator } = make();
    await activator.followUp({ kind: 'revealQuickCommand', commandId: 'release', focusInputs: true } as never);
    expect(deps.revealQuickCommand).toHaveBeenCalledTimes(1);
    const [commandId, options] = deps.revealQuickCommand.mock.calls[0] as unknown as [string, { focusInputs?: boolean } | undefined];
    expect(commandId).toBe('release');
    expect(options?.focusInputs).toBe(true);
    expect(deps.reportFailure).not.toHaveBeenCalled();
  });

  it('keeps a plain reveal when focusInputs is false or absent', async () => {
    const { deps, activator } = make();
    await activator.followUp({ kind: 'revealQuickCommand', commandId: 'release', focusInputs: false } as never);
    await activator.followUp({ kind: 'revealQuickCommand', commandId: 'release' } as never);
    for (const call of deps.revealQuickCommand.mock.calls as unknown as [string, { focusInputs?: boolean } | undefined][]) {
      expect(call[0]).toBe('release');
      expect(call[1]?.focusInputs ?? false).toBe(false);
    }
    expect(deps.revealQuickCommand).toHaveBeenCalledTimes(2);
  });
});
