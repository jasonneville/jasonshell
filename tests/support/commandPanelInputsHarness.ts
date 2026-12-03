// Shared harness for the Quick Commands declared-inputs component tests (Phases 4-6 of
// docs/plans/quick-commands-console-input-editor.md). Real mounted CommandPanelSurface; only Tauri is mocked.
// IPC names owned by Phase 2 (`get_quick_command_input_memory`, `run_quick_command` with `inputs`) are mocked here
// so these tests do not wait for them.
import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { beforeEach } from 'vitest';
import CommandPanelSurface from '../../src/components/CommandPanelSurface.svelte';
import { resetStateFeedsForTests } from '../../src/lib/stateFeed.svelte';
import { createFakeStateFeed, type FakeStateFeed } from './mockStateFeed';
import { tauriMocks } from '../components/setup';

export type InputDef =
  | { kind: 'text'; name: string; label: string; required: boolean; maxLength?: number; default?: string }
  | { kind: 'secret'; name: string; label: string; required: boolean; maxLength?: number; env?: string };
export type Entry = {
  id: string; label: string; mode: string; targetPath: string; args: string[]; commands: string[];
  cwd: string | null; artifactLocation: string | null; inputs?: InputDef[];
};

export const entry = (id: string, label: string, extra: Partial<Entry> = {}): Entry =>
  ({ id, label, mode: 'direct', targetPath: `${id}.exe`, args: [], commands: [], cwd: null, artifactLocation: null, ...extra });

/** Mockup "Publish release": two text inputs and one secret delivered as GH_TOKEN. */
export const TAG: InputDef = { kind: 'text', name: 'tag', label: 'Release tag', required: true, maxLength: 64 };
export const TITLE: InputDef = { kind: 'text', name: 'title', label: 'Release title', required: false, maxLength: 128, default: 'JasonShell' };
export const TOKEN: InputDef = { kind: 'secret', name: 'token', label: 'GitHub token', required: true, maxLength: 256, env: 'GH_TOKEN' };
export const PUBLISH_COMMAND = 'gh release create {tag} --title "{title}" --generate-notes';
export const publishEntry = (extra: Partial<Entry> = {}): Entry => entry('publish', 'Publish release', {
  mode: 'commandBlock', targetPath: '', commands: [PUBLISH_COMMAND], inputs: [structuredClone(TAG), structuredClone(TITLE), structuredClone(TOKEN)], ...extra
});

export const h = {
  entries: [] as Entry[],
  runs: [] as any[],
  calls: [] as { command: string; args: any }[],
  overrides: {} as Record<string, (args: any) => unknown>,
  memory: {} as Record<string, { name: string; value: string }[]>,
  listeners: new Map<string, (event: { payload: unknown }) => void>(),
  feed: undefined as unknown as FakeStateFeed
};

export const of = (command: string) => h.calls.filter((call) => call.command === command).map((call) => call.args);
export const saves = () => h.calls.filter((call) => call.command === 'save_quick_commands_settings').map((call) => call.args.quickCommands as { entries: Entry[] });
export const hides = () => of('hide_command_panel').length;
export const run = (commandId: string, runId: string, extra: Record<string, unknown> = {}) => ({
  commandId, runId, startedAtEpochMs: 1000, finishedAtEpochMs: 2000, processId: 42, exitCode: 0, running: false,
  stdout: '', stderr: '', stdoutTruncated: false, stderrTruncated: false, transcript: [], ...extra
});
export const line = (extra: Record<string, unknown>) => ({ kind: 'stdout', body: '', requestId: null, prompt: null, secret: false, redacted: false, maxLength: null, sequence: 1, atEpochMs: 1500, pending: false, ...extra });

export function installHarness(initial: () => Entry[]) {
  beforeEach(() => {
    (globalThis as any).CSS ??= {};
    (globalThis as any).CSS.escape ??= (value: string) => value;
    for (const name of ['setPointerCapture', 'releasePointerCapture', 'hasPointerCapture'] as const) (Element.prototype as any)[name] ??= () => false;
    h.entries = initial();
    h.runs = [];
    h.calls = [];
    h.overrides = {};
    h.memory = {};
    h.listeners = new Map();
    resetStateFeedsForTests();
    h.feed = createFakeStateFeed({ 'quick-command-history': [] });
    h.feed.project('quick-command-history', () => structuredClone(h.runs));
    const tauri = tauriMocks();
    tauri.listen.mockImplementation(async (name: string, callback: any) => { h.listeners.set(name, callback); return () => h.listeners.delete(name); });
    tauri.invoke.mockImplementation(h.feed.wrap(async (command: string, args: any) => {
      h.calls.push({ command, args });
      if (h.overrides[command]) return h.overrides[command](args);
      if (command === 'load_shell_settings') return { quickCommands: { entries: structuredClone(h.entries), history: [], orderVersion: 1, listWidth: 180 } };
      if (command === 'save_quick_commands_settings') { h.entries = structuredClone(args.quickCommands.entries); return args.quickCommands; }
      if (command === 'run_quick_command') return { runId: 'new-run', processId: 77 };
      if (command === 'get_quick_command_input_memory') return structuredClone(h.memory[args.request.id] ?? []);
      return null;
    }, 'command-panel'));
  });
}

export async function open() {
  const view = render(CommandPanelSurface);
  await waitFor(() => expect(document.querySelector('[data-command-id] .command-select')).toBeTruthy());
  return view;
}
import { expect } from 'vitest';

export const rowButton = (id: string) => document.querySelector<HTMLButtonElement>(`[data-command-id="${id}"] .command-select`)!;
export const selectedId = () => document.querySelector('[data-command-id][data-selected="true"]')?.getAttribute('data-command-id') ?? null;
export const live = () => [...document.querySelectorAll('[aria-live="polite"]')].map((node) => node.textContent ?? '').join(' | ');
/** Key press on whatever has focus, as the browser delivers it. Resolves to false when the event was cancelled. */
export const press = (key: string, init: KeyboardEventInit = {}) => fireEvent.keyDown((document.activeElement as HTMLElement) ?? document.body, { key, ...init });
export const labelField = () => screen.getByRole<HTMLInputElement>('textbox', { name: 'Label' });
export const commandsField = () => screen.getByRole<HTMLTextAreaElement>('textbox', { name: /^Commands/ });

/** Select a row, then Ctrl+E from it and wait for focus to land in Label. */
export async function editEntry(id: string) {
  await fireEvent.click(rowButton(id));
  rowButton(id).focus();
  await press('e', { ctrlKey: true });
  await waitFor(() => expect(document.activeElement).toBe(labelField()));
}

export const formDialog = (name: string) => screen.findByRole('dialog', { name });
export const inputRows = () => [...document.querySelectorAll<HTMLElement>('#command-panel-edit [data-input-row]')];
/** Row fields are named by 1-based position: "Input 1 name", "Input 1 label", "Input 1 kind", ... */
export const rowField = (position: number, field: string) => screen.getByLabelText<HTMLInputElement>(`Input ${position} ${field}`);
export const summary = () => document.querySelector<HTMLElement>('#command-panel-edit [data-validation-summary]');
export { render, screen, waitFor, within, fireEvent };
