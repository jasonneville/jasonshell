import { fireEvent, render, waitFor } from '@testing-library/svelte';
import { tick } from 'svelte';
import { expect, it, vi } from 'vitest';
import CommandPanelSurface from '../../src/components/CommandPanelSurface.svelte';
import { resetStateFeedsForTests } from '../../src/lib/stateFeed.svelte';
import { createFakeStateFeed } from '../support/mockStateFeed';
import { tauriMocks } from './setup';

const HISTORY = 'quick-command-history';

function notificationTargetFixture(runId?: string) {
  const tauri = tauriMocks();
  const runs = ['recent', 'older'].map((id, index) => ({
    commandId: 'build', runId: id, startedAtEpochMs: 3000 - 2000 * index,
    finishedAtEpochMs: 3500 - 2000 * index, processId: 10 + index,
    exitCode: 0, running: false, stdout: '', stderr: '', stdoutTruncated: false, stderrTruncated: false,
    transcript: [{ kind: 'stdout', body: `${id} output sentinel`, requestId: null, prompt: null,
      secret: false, redacted: false, sequence: 1, atEpochMs: 3200 - 2000 * index, pending: false }],
  }));
  let target = runId ? { commandId: 'build', runId } : null;
  const listeners = new Map<string, (event: { payload: unknown }) => void>();
  tauri.listen.mockImplementation(async (name, callback) => { listeners.set(name, callback); return vi.fn(); });
  // Rust's run list is the `quick-command-history` feed (window `command-panel`); `served` is what its next frame carries.
  resetStateFeedsForTests();
  let served: typeof runs = runs;
  const feed = createFakeStateFeed({ [HISTORY]: runs });
  feed.project(HISTORY, () => served);
  tauri.invoke.mockImplementation(feed.wrap(async (command: string) => {
    if (command === 'load_shell_settings') return { quickCommands: {
      entries: [{ id: 'build', label: 'Build', mode: 'direct', targetPath: 'fixture.exe', args: [], commands: [], cwd: null, artifactLocation: null }],
      history: [], orderVersion: 1, listWidth: 180,
    } };
    if (command === 'take_quick_command_notification_target') {
      const next = target;
      target = null;
      return next;
    }
    return null;
  }, 'command-panel'));
  const view = render(CommandPanelSurface);
  return Object.assign(view, {
    wake(runId: string) { target = { commandId: 'build', runId }; listeners.get('command-panel:notification-target')!({ payload: null }); },
    /** Rust is slow to produce the next history read: its first frame arrives only when the returned function runs. */
    deferHistory() {
      feed.hold(HISTORY);
      return (retain = true) => { served = retain ? runs : []; feed.release(HISTORY); };
    },
    historyCalls: () => feed.subscribeCalls.filter((call) => call.topic === HISTORY).length,
    feed,
  });
}

it('opens the exact older run from a notification target retained before panel mount', async () => {
  const view = notificationTargetFixture('older');
  await view.findByRole('button', { name: 'Build' });
  await waitFor(() => {
    expect(view.queryByText('older output sentinel')?.closest('details')?.open).toBe(true);
  });
  expect(view.getByText('recent output sentinel').closest('details')?.open).toBe(false);
});

it('explains evicted notification output without expanding another retained run', async () => {
  const view = notificationTargetFixture('evicted');
  await view.findByRole('button', { name: 'Build' });
  await waitFor(() => expect(view.queryByRole('alert')?.textContent).toMatch(/unavailable|no longer available/i));
  expect(view.container.querySelector('details[open]')).toBeNull();
});

it('does not navigate when the panel hides during a deferred notification history read', async () => {
  const view = notificationTargetFixture();
  await view.findByRole('button', { name: 'Build' });
  const count = view.historyCalls();
  const release = view.deferHistory();
  view.wake('older');
  await waitFor(() => expect(view.historyCalls()).toBe(count + 1));
  const visibility = vi.spyOn(document, 'hidden', 'get').mockReturnValue(true);
  try {
    document.dispatchEvent(new Event('visibilitychange'));
    release();
    // Cross a task boundary so the deferred IPC and DOM update have settled.
    await new Promise(resolve => setTimeout(resolve, 0));
    expect(view.queryByText('older output sentinel')).toBeNull();
  } finally { visibility.mockRestore(); }
});

it('preserves a dirty command label when a retained notification target arrives', async () => {
  const view = notificationTargetFixture();
  await fireEvent.click(await view.findByRole('button', { name: 'Build' }));
  await fireEvent.click(view.getByRole('tab', { name: 'Edit' }));
  const label = view.getByLabelText('Label') as HTMLInputElement;
  await fireEvent.input(label, { target: { value: 'Unsaved build' } });
  view.wake('older');
  await waitFor(() => expect(view.queryByRole('alert')?.textContent ?? '').toMatch(/edit/i));
  await tick();
  expect(label.value).toBe('Unsaved build');
  expect(view.queryByText('older output sentinel')).toBeNull();
});

it('disposes late listener registration exactly once after unmount', async () => {
  const tauri = tauriMocks();
  let resolve!: (unlisten: () => void) => void;
  tauri.listen.mockImplementation(() => new Promise<() => void>((done) => { resolve = done; }));
  tauri.invoke.mockResolvedValue({ quickCommands: { entries: [], history: [], orderVersion: 1, listWidth: 180 } });
  const unlisten = vi.fn();
  const view = render(CommandPanelSurface);
  await waitFor(() => expect(tauri.listen).toHaveBeenCalled());
  view.unmount();
  resolve(unlisten);
  await waitFor(() => expect(unlisten).toHaveBeenCalledTimes(1));
});

it('ignores deferred settings/history response after unmount without follow-up invoke or output', async () => {
  const tauri = tauriMocks();
  let resolveSettings!: (value: unknown) => void;
  resetStateFeedsForTests();
  const feed = createFakeStateFeed({ [HISTORY]: [] });
  // Rust has not produced the first history frame yet.
  feed.hold(HISTORY);
  tauri.invoke.mockImplementation(feed.wrap((command: string) => {
    if (command === 'load_shell_settings') return new Promise((resolve) => { resolveSettings = resolve; });
    return Promise.resolve(null);
  }, 'command-panel'));
  tauri.listen.mockResolvedValue(vi.fn());
  const view = render(CommandPanelSurface);
  await waitFor(() => expect(tauri.invoke.mock.calls.some((args) => args[0] === 'load_shell_settings')).toBe(true));
  await waitFor(() => expect(feed.subscribeCalls.some((call) => call.topic === HISTORY)).toBe(true));
  view.unmount();
  // Closing releases the feed (the last panel reference unsubscribes)...
  await waitFor(() => expect(feed.unsubscribeCalls.some((call) => call.topic === HISTORY && call.removed)).toBe(true));
  const callsAfterUnmount = tauri.invoke.mock.calls.length;
  // ...and nothing that completes later reaches the disposed panel.
  resolveSettings({ entries: [], history: [], orderVersion: 1, listWidth: 180 });
  feed.release(HISTORY);
  await Promise.resolve();
  expect(tauri.invoke).toHaveBeenCalledTimes(callsAfterUnmount);
  expect(view.container.textContent).toBe('');
});

it('ignores a late registered run event after unmount without requesting history', async () => {
  const tauri = tauriMocks();
  let deliver!: (event: { payload: unknown }) => void;
  tauri.listen.mockImplementation(async (_: string, callback: typeof deliver) => { deliver = callback; return vi.fn(); });
  resetStateFeedsForTests();
  const feed = createFakeStateFeed({ [HISTORY]: [] });
  tauri.invoke.mockImplementation(feed.wrap(() => Promise.resolve({ entries: [], history: [], orderVersion: 1, listWidth: 180 }), 'command-panel'));
  const view = render(CommandPanelSurface);
  await waitFor(() => expect(deliver).toBeTypeOf('function'));
  view.unmount();
  await waitFor(() => expect(feed.unsubscribeCalls.some((call) => call.topic === HISTORY && call.removed)).toBe(true));
  const before = tauri.invoke.mock.calls.length;
  deliver({ payload: { kind: 'finished', commandId: 'cmd', runId: 'late-run' } });
  await Promise.resolve();
  expect(tauri.invoke).toHaveBeenCalledTimes(before);
  expect(view.container.textContent).toBe('');
});

it('close request followed by surface disposal rejects late settings and history completions', async () => {
  const tauri = tauriMocks();
  let resolveSettings!: (value: unknown) => void;
  tauri.listen.mockResolvedValue(vi.fn());
  resetStateFeedsForTests();
  const feed = createFakeStateFeed({ [HISTORY]: [] });
  feed.hold(HISTORY);
  tauri.invoke.mockImplementation(feed.wrap((command: string) => {
    if (command === 'load_shell_settings') return new Promise((resolve) => { resolveSettings = resolve; });
    return Promise.resolve(null);
  }, 'command-panel'));
  const view = render(CommandPanelSurface);
  await waitFor(() => expect(feed.subscribeCalls.some((call) => call.topic === HISTORY)).toBe(true));
  await fireEvent.click(view.getByRole('button', { name: 'Close quick commands' }));
  expect(tauri.invoke.mock.calls.some((args) => args[0] === 'hide_command_panel')).toBe(true);
  view.unmount(); // Tauri closes the surface; component disposal is the observable lifecycle boundary.
  await waitFor(() => expect(feed.unsubscribeCalls.some((call) => call.topic === HISTORY && call.removed)).toBe(true));
  const before = tauri.invoke.mock.calls.length;
  resolveSettings({ entries: [], history: [], orderVersion: 1, listWidth: 180 });
  feed.release(HISTORY);
  await Promise.resolve();
  expect(tauri.invoke).toHaveBeenCalledTimes(before);
  expect(view.container.textContent).toBe('');
});

// Tier 1 PRD-03: search Shift+Enter opens the panel at a command with a show-only target
// (empty runId = select/edit that command; there is no run to open). Must not report an error.
it('opens the targeted command without a run when the notification target has an empty run id', async () => {
  const view = notificationTargetFixture();
  await view.findByRole('button', { name: 'Build' });
  view.wake('');
  // Reveal selects the command on Output; the editor opens only on request (Ctrl+E / Edit tab).
  await waitFor(() => expect(view.container.querySelector('[data-command-id="build"]')?.getAttribute('data-selected')).toBe('true'));
  expect(view.getByRole('tab', { name: 'Output', selected: true })).toBeTruthy();
  expect(view.queryByRole('alert')).toBeNull();
});

it('opens the row menu from the keyboard, focuses its first action and returns focus on Escape without hiding', async () => {
  vi.stubGlobal('CSS', { escape: (value: string) => value }); // jsdom has no CSS.escape
  const view = notificationTargetFixture();
  const row = await view.findByRole('button', { name: 'Build' });
  row.focus();
  await fireEvent.keyDown(row, { key: 'F10', shiftKey: true });
  await waitFor(() => expect(document.activeElement).toBe(view.getByRole('menuitem', { name: 'View output history' })));
  await fireEvent.keyDown(document.activeElement!, { key: 'Escape' });
  await waitFor(() => expect(view.queryByRole('menu')).toBeNull());
  expect(document.activeElement).toBe(view.getByRole('button', { name: 'Build' }));
  expect(tauriMocks().invoke.mock.calls.map(([command]) => command)).not.toContain('hide_command_panel');
});

it('transcript zoom: Ctrl+wheel and Ctrl+plus/minus change only the transcript font, clamped, and plain keys do nothing', async () => {
  const view = notificationTargetFixture('older');
  await view.findByText('older output sentinel');
  const panel = view.getByRole('dialog', { name: 'Quick Commands' });
  const size = () => /--quick-command-transcript-font-size: (\d+)px/.exec(panel.getAttribute('style') ?? '')![1];
  const shell = view.getAllByRole('region', { name: 'Merged transcript' })[0];
  const start = Number(size());
  await fireEvent.wheel(shell, { ctrlKey: true, deltaY: -1 });
  expect(Number(size())).toBe(start + 1);
  await fireEvent.wheel(shell, { deltaY: -1 });
  expect(Number(size())).toBe(start + 1);
  await fireEvent.keyDown(shell, { key: '-', ctrlKey: true });
  expect(Number(size())).toBe(start);
  await fireEvent.keyDown(shell, { key: '-' });
  expect(Number(size())).toBe(start);
  for (let index = 0; index < 40; index += 1) await fireEvent.keyDown(shell, { key: '-', ctrlKey: true });
  const smallest = Number(size());
  await fireEvent.keyDown(shell, { key: '-', ctrlKey: true });
  expect(Number(size())).toBe(smallest);
  expect(smallest).toBeLessThan(start);
});

it('a history feed that fails before its first frame says so in the panel error line', async () => {
  const tauri = tauriMocks();
  tauri.listen.mockResolvedValue(vi.fn());
  resetStateFeedsForTests();
  const feed = createFakeStateFeed({ [HISTORY]: [] });
  feed.fail(HISTORY, 'unavailable');
  tauri.invoke.mockImplementation(feed.wrap(async (command: string) => command === 'load_shell_settings'
    ? { quickCommands: { entries: [], history: [], orderVersion: 1, listWidth: 180 } } : null, 'command-panel'));
  const view = render(CommandPanelSurface);
  await waitFor(() => expect(view.getByRole('alert').textContent).toContain('Run history is unavailable.'));
});
