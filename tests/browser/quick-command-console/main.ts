import '../../../src/app.css';
import { mount } from 'svelte';
import CommandPanelSurface from '../../../src/components/CommandPanelSurface.svelte';
import { createFakeStateFeed } from '../../support/mockStateFeed';
import { installPageMockIpc } from '../support/pageMockIpc';

// Production Quick Commands surface (Output | History | Edit, editor in place) behind the typed mock IPC.
// Saves are applied to an in-memory settings object so a saved label is what the next load returns. A run adds a
// running entry to the `quick-command-history` feed. No Tauri, no Windows shell, no subprocess.
const query = new URLSearchParams(location.search);
document.documentElement.dataset.theme = query.get('theme') ?? 'base-dark';

type Entry = { id: string; label: string; mode: string; targetPath: string; args: string[]; commands: string[]; cwd: string | null; artifactLocation: string | null };
const entry = (id: string, label: string): Entry => ({ id, label, mode: 'direct', targetPath: `C:/fixture/${id}.exe`, args: [], commands: [], cwd: null, artifactLocation: null });
let settings = { orderVersion: 1, listWidth: 180, completionSound: 'droplet', history: [] as unknown[], entries: [entry('alpha', 'Alpha'), entry('beta', 'Beta'), entry('gamma', 'Gamma')] };
let runs: unknown[] = [];
const feed = createFakeStateFeed({ 'quick-command-history': [] });
feed.project('quick-command-history', () => structuredClone(runs));

const handlers = {
  load_shell_settings: () => ({ quickCommands: structuredClone(settings) }),
  save_quick_commands_settings: (args: { quickCommands: typeof settings }) => { settings = structuredClone(args.quickCommands); return structuredClone(settings); },
  run_quick_command: (args: { request: { id: string } }) => {
    runs = [{ commandId: args.request.id, runId: `run-${runs.length + 1}`, startedAtEpochMs: Date.now(), finishedAtEpochMs: null, processId: 4242, exitCode: null, running: true,
      stdout: '', stderr: '', stdoutTruncated: false, stderrTruncated: false,
      transcript: [{ kind: 'stdout', body: 'fixture live output', requestId: null, prompt: null, secret: false, redacted: false, sequence: 1, atEpochMs: Date.now(), pending: false }] }, ...runs];
    feed.publish('quick-command-history', runs);
    return { runId: `run-${runs.length}`, processId: 4242 };
  },
  hide_command_panel: () => undefined,
  take_quick_command_notification_target: () => null,
  report_shell_surface_runtime_metrics: () => undefined,
  subscribe_state: (args: Record<string, unknown>) => feed.invoke('subscribe_state', args, 'command-panel'),
  ack_state: (args: Record<string, unknown>) => feed.invoke('ack_state', args, 'command-panel'),
  unsubscribe_state: (args: Record<string, unknown>) => feed.invoke('unsubscribe_state', args, 'command-panel')
};
const ipc = installPageMockIpc(handlers as never, { label: 'command-panel', strict: false });
mount(CommandPanelSurface, { target: document.getElementById('app')! });
Object.assign(window, { qcFixture: {
  calls: ipc.calls,
  saved: () => structuredClone(settings.entries),
  count: (command: string) => ipc.calls.filter((call) => call.command === command).length
} });
document.documentElement.dataset.ready = 'true';
