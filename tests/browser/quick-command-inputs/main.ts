import '../../../src/app.css';
import { mount } from 'svelte';
import CommandPanelSurface from '../../../src/components/CommandPanelSurface.svelte';
import { createFakeStateFeed } from '../../support/mockStateFeed';
import { installPageMockIpc } from '../support/pageMockIpc';

// Production Quick Commands surface behind the typed mock IPC for the declared-inputs journey (mockup "Publish
// release"). Saves are applied to an in-memory settings object. A run records the exact `run_quick_command` request
// and adds a running entry whose transcript starts with the masked `inputs` line (secrets as [secret]), as Rust does.
// No Tauri, no Windows shell, no subprocess.
const query = new URLSearchParams(location.search);
document.documentElement.dataset.theme = query.get('theme') ?? 'base-dark';

type Input = { kind: 'text' | 'secret'; name: string; label: string; required: boolean; maxLength?: number; default?: string; env?: string };
type Entry = { id: string; label: string; mode: string; targetPath: string; args: string[]; commands: string[]; cwd: string | null; artifactLocation: string | null; inputs?: Input[] };
const entry = (id: string, label: string, extra: Partial<Entry> = {}): Entry => ({ id, label, mode: 'commandBlock', targetPath: '', args: [], commands: ['echo ok'], cwd: null, artifactLocation: null, ...extra });
let settings = { orderVersion: 1, listWidth: 180, completionSound: 'droplet', history: [] as unknown[], entries: [
  entry('publish', 'Publish release', { commands: ['gh release create {tag} --title "{title}" --generate-notes'] }),
  entry('lint', 'Lint')
] };
// ?seed=inputs starts with the declared inputs of the mockup "Publish release" already saved.
if (query.get('seed') === 'inputs') {
  settings.entries[0].inputs = [
    { kind: 'text', name: 'tag', label: 'Release tag', required: true, maxLength: 64 },
    { kind: 'text', name: 'title', label: 'Release title', required: false, maxLength: 128, default: 'JasonShell' },
    { kind: 'secret', name: 'token', label: 'GitHub token', required: true, maxLength: 256, env: 'GH_TOKEN' }
  ];
}
const remembered: Record<string, { name: string; value: string }[]> = { publish: [] };
let runs: unknown[] = [];
const feed = createFakeStateFeed({ 'quick-command-history': [] });
feed.project('quick-command-history', () => structuredClone(runs));

const derived = (name: string) => `JS_INPUT_${name.toUpperCase()}`;
const handlers = {
  load_shell_settings: () => ({ quickCommands: structuredClone(settings) }),
  save_quick_commands_settings: (args: { quickCommands: typeof settings }) => { settings = structuredClone(args.quickCommands); return structuredClone(settings); },
  get_quick_command_input_memory: (args: { request: { id: string } }) => structuredClone(remembered[args.request.id] ?? []),
  run_quick_command: (args: { request: { id: string; inputs?: { name: string; value: string }[] } }) => {
    const command = settings.entries.find((item) => item.id === args.request.id)!;
    const body = (args.request.inputs ?? []).map((item) => {
      const def = command.inputs?.find((input) => input.name === item.name);
      return def?.kind === 'secret' ? `${def.env ?? derived(def.name)}=[secret]` : `${derived(item.name)}=${item.value}`;
    }).join('\n');
    const base = { requestId: null, prompt: null, secret: false, redacted: false, maxLength: null, pending: false, atEpochMs: Date.now() };
    runs = [{ commandId: command.id, runId: `run-${runs.length + 1}`, startedAtEpochMs: Date.now(), finishedAtEpochMs: null, processId: 4242, exitCode: null, running: true,
      stdout: '', stderr: '', stdoutTruncated: false, stderrTruncated: false,
      transcript: [...(body ? [{ ...base, kind: 'inputs', body, sequence: 1 }] : []), { ...base, kind: 'stdout', body: 'Creating release', sequence: 2 }] }, ...runs];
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
  count: (command: string) => ipc.calls.filter((call) => call.command === command).length,
  args: (command: string) => ipc.calls.filter((call) => call.command === command).map((call) => call.args),
  /** A running script asks for a secret: publishes a pending `password` request on the newest run of `id`. */
  askSecret: (id: string, prompt: string, maxLength: number) => {
    runs = (runs as { commandId: string; transcript: unknown[] }[]).map((item, index) => index === 0 && item.commandId === id
      ? { ...item, transcript: [...item.transcript, { kind: 'password', body: '', requestId: 'req-1', prompt, secret: true, redacted: false, maxLength, sequence: 9, atEpochMs: Date.now(), pending: true }] } : item);
    feed.publish('quick-command-history', runs);
  },
  remember: (id: string, values: { name: string; value: string }[]) => { remembered[id] = values; }
} });
document.documentElement.dataset.ready = 'true';
