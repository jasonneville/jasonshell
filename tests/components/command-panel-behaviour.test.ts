// Behaviour suite for the Quick Commands panel. Replaces the source-text guards of
// commandPanelWiring/commandPanelTheme: ordering and migration, optimistic saves with rollback,
// run/stop states, delete confirmation, row and context actions, and backend input prompts.
import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it } from 'vitest';
import CommandPanelSurface from '../../src/components/CommandPanelSurface.svelte';
import { resetStateFeedsForTests } from '../../src/lib/stateFeed.svelte';
import { createFakeStateFeed, type FakeStateFeed } from '../support/mockStateFeed';
import { tauriMocks } from './setup';

type Entry = { id: string; label: string; mode: string; targetPath: string; args: string[]; commands: string[]; cwd: string | null; artifactLocation: string | null };
const entry = (id: string, label: string, extra: Partial<Entry> = {}): Entry => ({ id, label, mode: 'direct', targetPath: `${id}.exe`, args: [], commands: [], cwd: null, artifactLocation: null, ...extra });

let entries: Entry[];
let orderVersion: number;
let runs: any[];
let calls: { command: string; args: any }[];
let listeners: Map<string, (event: { payload: unknown }) => void>;
let overrides: Record<string, (args: any) => unknown>;
// Rust's run list is the `quick-command-history` feed (window `command-panel`); `runs` is what it holds.
let feed: FakeStateFeed;
let failNextSave: Error | null;
const historyReads = () => feed.subscribeCalls.filter((call) => call.topic === 'quick-command-history').length;

const of = (command: string) => calls.filter((call) => call.command === command).map((call) => call.args);
const saves = () => calls.filter((call) => /quick_commands_settings/.test(call.command) && call.command.startsWith('save')).map((call) => call.args);
const savedOrder = (args: any) => JSON.stringify(args).match(/"id":"([a-z]+)"/g)?.map((match) => match.slice(6, -1));

const run = (commandId: string, runId: string, extra: Record<string, unknown> = {}) => ({
  commandId, runId, startedAtEpochMs: 1000, finishedAtEpochMs: 2000, processId: 42, exitCode: 0, running: false,
  stdout: '', stderr: '', stdoutTruncated: false, stderrTruncated: false, transcript: [], ...extra
});
const line = (extra: Record<string, unknown>) => ({ kind: 'stdout', body: '', requestId: null, prompt: null, secret: false, redacted: false, sequence: 1, atEpochMs: 1500, pending: false, ...extra });

beforeEach(() => {
  // jsdom gaps the panel relies on.
  (globalThis as any).CSS ??= {};
  (globalThis as any).CSS.escape ??= (value: string) => value;
  for (const name of ['setPointerCapture', 'releasePointerCapture', 'hasPointerCapture'] as const) (Element.prototype as any)[name] ??= () => false;
  entries = [entry('alpha', 'Alpha'), entry('beta', 'Beta'), entry('gamma', 'Gamma')];
  orderVersion = 1;
  runs = [];
  calls = [];
  overrides = {};
  failNextSave = null;
  listeners = new Map();
  resetStateFeedsForTests();
  feed = createFakeStateFeed({ 'quick-command-history': [] });
  feed.project('quick-command-history', () => structuredClone(runs));
  const tauri = tauriMocks();
  tauri.listen.mockImplementation(async (name: string, callback: any) => { listeners.set(name, callback); return () => listeners.delete(name); });
  tauri.invoke.mockImplementation(feed.wrap(async (command: string, args: any) => {
    calls.push({ command, args });
    if (failNextSave && command.startsWith('save') && /quick_commands_settings/.test(command)) { const error = failNextSave; failNextSave = null; throw error; }
    if (overrides[command]) return overrides[command](args);
    if (command === 'load_shell_settings') return { quickCommands: { entries, history: [], orderVersion, listWidth: 180 } };
    if (command.startsWith('save') && /quick_commands_settings/.test(command)) {
      const payload = args.request ?? args.settings ?? args.quickCommands ?? args;
      return payload.quickCommands ?? payload;
    }
    if (command === 'run_quick_command') return { runId: 'new-run', processId: 77 };
    return null;
  }, 'command-panel'));
});

async function open() {
  const view = render(CommandPanelSurface);
  await screen.findByRole('button', { name: 'Edit Alpha' });
  return view;
}
const labels = () => screen.getAllByRole('button', { name: /^Edit / }).map((button) => button.textContent);

describe('order', () => {
  it('keeps the saved order as authoritative', async () => {
    entries = [entry('gamma', 'Gamma'), entry('alpha', 'Alpha'), entry('beta', 'Beta')];
    await open();
    expect(labels()).toEqual(['Gamma', 'Alpha', 'Beta']);
    expect(saves()).toHaveLength(0);
  });

  it('migrates a legacy order exactly once and saves the sorted result', async () => {
    entries = [entry('gamma', 'Gamma'), entry('alpha', 'Alpha')];
    orderVersion = 0;
    await open();
    await waitFor(() => expect(saves()).toHaveLength(1));
    expect(labels()).toEqual(['Alpha', 'Gamma']);
    expect(savedOrder(saves()[0])).toEqual(['alpha', 'gamma']);
  });

  it('Alt+ArrowDown moves a row, announces it, saves the new order and keeps focus on it', async () => {
    await open();
    const row = screen.getByRole('button', { name: 'Edit Alpha' });
    row.focus();
    await fireEvent.keyDown(row, { key: 'ArrowDown', altKey: true });
    expect(labels()).toEqual(['Beta', 'Alpha', 'Gamma']);
    expect(screen.getByText(/Alpha moved to position 2 of 3/)).toBeTruthy();
    await waitFor(() => expect(saves()).toHaveLength(1));
    expect(savedOrder(saves()[0])).toEqual(['beta', 'alpha', 'gamma']);
    await waitFor(() => expect(document.activeElement).toBe(screen.getByRole('button', { name: 'Edit Alpha' })));
  });

  it('a failed reorder save restores the previous order and reports it', async () => {
    await open();
    failNextSave = new Error('disk full');
    await fireEvent.keyDown(screen.getByRole('button', { name: 'Edit Gamma' }), { key: 'Home', altKey: true });
    await waitFor(() => expect(labels()).toEqual(['Alpha', 'Beta', 'Gamma']));
    expect(await screen.findByText(/disk full/)).toBeTruthy();
  });

  it('a move past either end changes nothing and saves nothing', async () => {
    await open();
    await fireEvent.keyDown(screen.getByRole('button', { name: 'Edit Alpha' }), { key: 'ArrowUp', altKey: true });
    expect(labels()).toEqual(['Alpha', 'Beta', 'Gamma']);
    expect(saves()).toHaveLength(0);
  });
});

describe('run and stop', () => {
  it('Run sends only the id, switches to Previous runs, and disables other run buttons meanwhile', async () => {
    const user = userEvent.setup();
    let finish!: (value: unknown) => void;
    overrides.run_quick_command = () => new Promise((resolve) => { finish = resolve; });
    await open();
    await user.click(screen.getByRole('button', { name: 'Run Beta' }));
    expect(of('run_quick_command')).toEqual([{ request: { id: 'beta' } }]);
    expect(screen.getByRole<HTMLButtonElement>('button', { name: 'Run Alpha' }).disabled).toBe(true);
    runs = [run('beta', 'new-run', { running: true, exitCode: null, processId: 77 })];
    finish({ runId: 'new-run', processId: 77 });
    expect(await screen.findByRole('tab', { name: 'Previous runs', selected: true })).toBeTruthy();
    expect(await screen.findByRole('button', { name: 'Stop Beta' })).toBeTruthy();
    await waitFor(() => expect(screen.getByRole<HTMLButtonElement>('button', { name: 'Run Alpha' }).disabled).toBe(false));
  });

  it('a failed launch is reported and leaves the command runnable', async () => {
    overrides.run_quick_command = () => { throw new Error('not found: beta.exe'); };
    const user = userEvent.setup();
    await open();
    await user.click(screen.getByRole('button', { name: 'Run Beta' }));
    expect(await screen.findByText('not found: beta.exe')).toBeTruthy();
    await waitFor(() => expect(screen.getByRole<HTMLButtonElement>('button', { name: 'Run Beta' }).disabled).toBe(false));
  });

  it('Stop targets the exact run; a stopping run shows a disabled affordance; the exit event clears it', async () => {
    runs = [run('beta', 'live', { running: true, exitCode: null, processId: 91 })];
    const user = userEvent.setup();
    await open();
    await user.click(await screen.findByRole('button', { name: 'Stop Beta' }));
    await waitFor(() => expect(of('stop_quick_command')).toHaveLength(1));
    expect(of('stop_quick_command')[0]).toEqual({ request: { id: 'beta', processId: 91, runId: 'live' } });

    const emit = (extra: Record<string, unknown>) => listeners.get('quick-command:run-updated')!({ payload: { runId: 'live', commandId: 'beta', processId: 91, ...line(extra) } });
    emit({ kind: 'stopping', sequence: 2 });
    const stopping = await screen.findByRole<HTMLButtonElement>('button', { name: 'Beta is stopping' });
    expect(stopping.disabled).toBe(true);
    runs = [run('beta', 'live', { processId: 91 })];
    emit({ kind: 'exit', body: '0', sequence: 3 });
    expect(await screen.findByRole('button', { name: 'Run Beta' })).toBeTruthy();
    expect(screen.queryByRole('button', { name: 'Stop Beta' })).toBeNull();
  });

  it('a stop-failed event makes the run stoppable again', async () => {
    runs = [run('beta', 'live', { running: true, exitCode: null, processId: 91 })];
    await open();
    await screen.findByRole('button', { name: 'Stop Beta' });
    const emit = (extra: Record<string, unknown>) => listeners.get('quick-command:run-updated')!({ payload: { runId: 'live', commandId: 'beta', processId: 91, ...line(extra) } });
    emit({ kind: 'stopping', sequence: 2 });
    await screen.findByRole('button', { name: 'Beta is stopping' });
    emit({ kind: 'stop-failed', sequence: 3 });
    expect(await screen.findByRole<HTMLButtonElement>('button', { name: 'Stop Beta' })).toBeTruthy();
  });

  it('a new run collapses earlier expanded runs of that command only', async () => {
    runs = [run('beta', 'old-beta', { transcript: [line({ body: 'old beta output' })] })];
    const user = userEvent.setup();
    await open();
    await user.click(screen.getByRole('button', { name: 'Edit Beta' }));
    await user.click(screen.getByRole('tab', { name: 'Previous runs' }));
    const details = (await screen.findByText('old beta output')).closest('details')!;
    details.open = true;
    await fireEvent(details, new Event('toggle'));
    runs = [run('beta', 'new-run', { running: true, startedAtEpochMs: 5000, exitCode: null, transcript: [line({ body: 'new beta output' })] }), ...runs];
    await user.click(screen.getByRole('button', { name: 'Run Beta' }));
    await waitFor(() => expect(screen.getByText('new beta output').closest('details')!.open).toBe(true));
    expect(screen.getByText('old beta output').closest('details')!.open).toBe(false);
  });
});

describe('delete', () => {
  it('asks first, focuses Cancel, and Escape deletes nothing and returns focus', async () => {
    const user = userEvent.setup();
    await open();
    const trigger = screen.getByRole('button', { name: 'Delete Beta' });
    await user.click(trigger);
    const dialog = await screen.findByRole('alertdialog', { name: 'Confirm Delete' });
    await waitFor(() => expect(document.activeElement).toBe(within(dialog).getByRole('button', { name: 'Cancel' })));
    await user.keyboard('{Escape}');
    expect(screen.queryByRole('alertdialog')).toBeNull();
    await waitFor(() => expect(document.activeElement).toBe(trigger));
    expect(saves()).toHaveLength(0);
  });

  it('confirm removes the command and saves the rest', async () => {
    const user = userEvent.setup();
    await open();
    await user.click(screen.getByRole('button', { name: 'Delete Beta' }));
    await user.click(within(await screen.findByRole('alertdialog')).getByRole('button', { name: 'Delete' }));
    await waitFor(() => expect(saves()).toHaveLength(1));
    expect(savedOrder(saves()[0])).toEqual(['alpha', 'gamma']);
    expect(labels()).toEqual(['Alpha', 'Gamma']);
  });

  it('refuses when a fresh history read shows the command running', async () => {
    const user = userEvent.setup();
    await open();
    await user.click(screen.getByRole('button', { name: 'Delete Beta' }));
    runs = [run('beta', 'live', { running: true, exitCode: null })];
    await user.click(within(await screen.findByRole('alertdialog')).getByRole('button', { name: 'Delete' }));
    expect(await screen.findByText('Cannot delete quick command while it is running.')).toBeTruthy();
    expect(saves()).toHaveLength(0);
    expect(labels()).toContain('Beta');
  });

  it('Tab cycles inside the confirmation', async () => {
    const user = userEvent.setup();
    await open();
    await user.click(screen.getByRole('button', { name: 'Delete Beta' }));
    const dialog = await screen.findByRole('alertdialog');
    const cancel = within(dialog).getByRole('button', { name: 'Cancel' });
    await waitFor(() => expect(document.activeElement).toBe(cancel));
    await fireEvent.keyDown(dialog, { key: 'Tab' });
    expect(document.activeElement).toBe(within(dialog).getByRole('button', { name: 'Delete' }));
    await fireEvent.keyDown(dialog, { key: 'Tab' });
    expect(document.activeElement).toBe(cancel);
  });
});

describe('editing', () => {
  it('validates before saving', async () => {
    const user = userEvent.setup();
    await open();
    await user.click(screen.getByRole('button', { name: 'Create command' }));
    await user.click(screen.getByRole('button', { name: 'Save command' }));
    const alert = screen.getByRole('alert');
    expect(alert.textContent).toContain('Label is required.');
    expect(alert.textContent).toContain('Program is required.');
    expect(saves()).toHaveLength(0);
  });

  it('a failed save keeps the draft, restores the list and shows the error', async () => {
    const user = userEvent.setup();
    await open();
    await user.click(screen.getByRole('button', { name: 'Edit Beta' }));
    const label = screen.getByRole<HTMLInputElement>('textbox', { name: 'Label' });
    await user.clear(label);
    await user.type(label, 'Renamed');
    failNextSave = new Error('read-only');
    await user.click(screen.getByRole('button', { name: 'Save command' }));
    await waitFor(() => expect(screen.getByRole('alert').textContent).toContain('read-only'));
    expect(label.value).toBe('Renamed');
    expect(labels()).toEqual(['Alpha', 'Beta', 'Gamma']);
  });

  it('selecting another command while on Previous runs keeps that tab and loads its history', async () => {
    runs = [run('beta', 'b1', { transcript: [line({ body: 'beta output' })] })];
    const user = userEvent.setup();
    await open();
    await user.click(screen.getByRole('button', { name: 'Edit Alpha' }));
    await user.click(screen.getByRole('tab', { name: 'Previous runs' }));
    expect(await screen.findByText('No runs yet.')).toBeTruthy();
    const before = historyReads();
    await user.click(screen.getByRole('button', { name: 'Edit Beta' }));
    expect(screen.getByRole('tab', { name: 'Previous runs', selected: true })).toBeTruthy();
    expect(await screen.findByText('beta output')).toBeTruthy();
    expect(historyReads()).toBe(before + 1);
  });

  it('context actions: history opens Previous runs, Edit returns to Configuration, Duplicate prefills an unsaved copy', async () => {
    const user = userEvent.setup();
    await open();
    const menuFor = async (name: string) => { await fireEvent.contextMenu(screen.getByRole('button', { name: `Edit ${name}` })); return screen.findByRole('menu'); };
    await user.click(within(await menuFor('Beta')).getByText('View output history'));
    expect(screen.getByRole('tab', { name: 'Previous runs', selected: true })).toBeTruthy();
    await user.click(within(await menuFor('Beta')).getByText('Edit command'));
    expect(screen.getByRole('tab', { name: 'Configuration', selected: true })).toBeTruthy();
    expect(screen.getByRole<HTMLInputElement>('textbox', { name: 'Label' }).value).toBe('Beta');
    await user.click(within(await menuFor('Beta')).getByText('Duplicate command'));
    expect(screen.getByRole('heading', { name: 'New command' })).toBeTruthy();
    expect(screen.getByRole<HTMLInputElement>('textbox', { name: 'Label' }).value).not.toBe('Beta');
    expect(saves()).toHaveLength(0);
  });

  it('the artifact folder opens by saved command id only, never by path', async () => {
    entries = [entry('alpha', 'Alpha', { artifactLocation: 'C:\\out' })];
    const user = userEvent.setup();
    await open();
    await user.click(screen.getByRole('button', { name: 'Edit Alpha' }));
    await user.click(screen.getByRole('tab', { name: 'Previous runs' }));
    await user.click(screen.getByRole('button', { name: 'Open artifact folder' }));
    await waitFor(() => expect(of('open_quick_command_artifact_location')).toHaveLength(1));
    const payload = JSON.stringify(of('open_quick_command_artifact_location')[0]);
    expect(payload).toContain('alpha');
    expect(payload).not.toContain('out');
  });
});

describe('backend input', () => {
  const asking = (secret: boolean) => [run('beta', 'live', {
    running: true, exitCode: null, processId: 91,
    transcript: [line({ kind: secret ? 'password' : 'text', requestId: 'req-1', prompt: 'Token?', secret, pending: true })]
  })];

  it('a secret request uses a password field, submits once to the exact run and clears the draft', async () => {
    runs = asking(true);
    const user = userEvent.setup();
    const view = await open();
    const region = await screen.findByRole('region', { name: 'Backend input required' });
    const input = region.querySelector<HTMLInputElement>('input[type="password"]')!;
    await user.type(input, 'hunter2');
    expect(view.container.textContent).not.toContain('hunter2');
    runs = [run('beta', 'live', { running: true, exitCode: null, processId: 91, transcript: [line({ kind: 'input-submitted', requestId: 'req-1', secret: true, redacted: true, sequence: 2 })] })];
    await user.click(within(region).getByRole('button', { name: 'Submit input' }));
    await waitFor(() => expect(of('send_quick_command_input')).toHaveLength(1));
    expect(of('send_quick_command_input')[0].request).toMatchObject({ id: 'beta', runId: 'live', processId: 91, requestId: 'req-1', value: 'hunter2', secret: true });
    await waitFor(() => expect(screen.queryByRole('region', { name: 'Backend input required' })).toBeNull());
    expect(calls.filter((call) => JSON.stringify(call.args ?? null).includes('hunter2'))).toHaveLength(1);
  });

  it('a rejected submit reports without losing the prompt', async () => {
    runs = asking(false);
    overrides.send_quick_command_input = () => { throw new Error('input pipe closed'); };
    const user = userEvent.setup();
    await open();
    const region = await screen.findByRole('region', { name: 'Backend input required' });
    await user.type(within(region).getByRole('textbox'), 'yes');
    await user.click(within(region).getByRole('button', { name: 'Submit input' }));
    expect(await screen.findByText('input pipe closed')).toBeTruthy();
    expect(screen.getByRole('region', { name: 'Backend input required' })).toBeTruthy();
  });
});

it('transcript links open through the validated command, not the anchor', async () => {
  runs = [run('alpha', 'a1', { transcript: [line({ body: 'see https://example.com/build for details' })] })];
  const user = userEvent.setup();
  await open();
  await user.click(screen.getByRole('button', { name: 'Edit Alpha' }));
  await user.click(screen.getByRole('tab', { name: 'Previous runs' }));
  const link = await screen.findByText('https://example.com/build');
  const event = new MouseEvent('click', { bubbles: true, cancelable: true });
  link.dispatchEvent(event);
  expect(event.defaultPrevented).toBe(true);
  await waitFor(() => expect(of('open_quick_command_url')).toHaveLength(1));
  expect(JSON.stringify(of('open_quick_command_url')[0])).toContain('https://example.com/build');
});
