// Phase 3 of the Quick Commands console redesign (docs/plans/quick-commands-console-input-editor.md, section 6/7):
// Output | History | Edit tabs, the editor in place, Ctrl+E / Ctrl+S / Ctrl+Enter, the unsaved-changes dialog,
// F2 rename, Enter = Run, "+" New, Escape layering and the polite live region. There is no declared-inputs UI yet.
// Real mounted production component; only Tauri is mocked. These tests were written RED before the implementation.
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
let runs: any[];
let calls: { command: string; args: any }[];
let listeners: Map<string, (event: { payload: unknown }) => void>;
let overrides: Record<string, (args: any) => unknown>;
let feed: FakeStateFeed;

const of = (command: string) => calls.filter((call) => call.command === command).map((call) => call.args);
const saves = () => calls.filter((call) => call.command === 'save_quick_commands_settings').map((call) => call.args.quickCommands as { entries: Entry[] });
const hides = () => of('hide_command_panel').length;
const run = (commandId: string, runId: string, extra: Record<string, unknown> = {}) => ({
  commandId, runId, startedAtEpochMs: 1000, finishedAtEpochMs: 2000, processId: 42, exitCode: 0, running: false,
  stdout: '', stderr: '', stdoutTruncated: false, stderrTruncated: false, transcript: [], ...extra
});
const line = (extra: Record<string, unknown>) => ({ kind: 'stdout', body: '', requestId: null, prompt: null, secret: false, redacted: false, sequence: 1, atEpochMs: 1500, pending: false, ...extra });

beforeEach(() => {
  (globalThis as any).CSS ??= {};
  (globalThis as any).CSS.escape ??= (value: string) => value;
  for (const name of ['setPointerCapture', 'releasePointerCapture', 'hasPointerCapture'] as const) (Element.prototype as any)[name] ??= () => false;
  entries = [entry('alpha', 'Alpha'), entry('beta', 'Beta'), entry('gamma', 'Gamma')];
  runs = [];
  calls = [];
  overrides = {};
  listeners = new Map();
  resetStateFeedsForTests();
  feed = createFakeStateFeed({ 'quick-command-history': [] });
  feed.project('quick-command-history', () => structuredClone(runs));
  const tauri = tauriMocks();
  tauri.listen.mockImplementation(async (name: string, callback: any) => { listeners.set(name, callback); return () => listeners.delete(name); });
  tauri.invoke.mockImplementation(feed.wrap(async (command: string, args: any) => {
    calls.push({ command, args });
    if (overrides[command]) return overrides[command](args);
    if (command === 'load_shell_settings') return { quickCommands: { entries, history: [], orderVersion: 1, listWidth: 180 } };
    if (command === 'save_quick_commands_settings') return args.quickCommands;
    if (command === 'run_quick_command') return { runId: 'new-run', processId: 77 };
    return null;
  }, 'command-panel'));
});

async function open() {
  const view = render(CommandPanelSurface);
  await waitFor(() => expect(document.querySelector('[data-command-id="alpha"] .command-select')).toBeTruthy());
  return view;
}
/** The list row's select button, found by its stable hooks so the test does not pin the row's accessible name. */
const rowButton = (id: string) => document.querySelector<HTMLButtonElement>(`[data-command-id="${id}"] .command-select`)!;
const rowItem = (id: string) => document.querySelector<HTMLElement>(`[data-command-id="${id}"]`)!;
const selectedId = () => document.querySelector('[data-command-id][data-selected="true"]')?.getAttribute('data-command-id') ?? null;
const live = () => [...document.querySelectorAll('[aria-live="polite"]')].map((node) => node.textContent ?? '').join(' | ');
/** Key press on whatever has focus, as the browser would deliver it. Resolves to false when the event was cancelled. */
const press = (key: string, init: KeyboardEventInit = {}) => fireEvent.keyDown((document.activeElement as HTMLElement) ?? document.body, { key, ...init });
const labelField = () => screen.getByRole<HTMLInputElement>('textbox', { name: 'Label' });

/** Select a row, open the editor with Ctrl+E and wait for focus to land in Label. */
async function editAlpha() {
  rowButton('alpha').focus();
  await fireEvent.click(rowButton('alpha'));
  rowButton('alpha').focus();
  await press('e', { ctrlKey: true });
  await waitFor(() => expect(document.activeElement).toBe(labelField()));
}
async function dirtyLabel(value = 'Alpha edited') {
  const user = userEvent.setup();
  await user.clear(labelField());
  await user.type(labelField(), value);
}

describe('tabs: Output | History | Edit', () => {
  it('exposes exactly Output, History and Edit, Output first and selected, with command-panel-<id> panels', async () => {
    await open();
    expect(screen.getAllByRole('tab').map((tab) => tab.textContent?.trim())).toEqual(['Output', 'History', 'Edit']);
    expect(screen.queryByRole('tab', { name: 'Configuration' })).toBeNull();
    expect(screen.queryByRole('tab', { name: 'Previous runs' })).toBeNull();
    expect(screen.getByRole('tab', { name: 'Output' }).getAttribute('aria-selected')).toBe('true');
    for (const [name, id] of [['Output', 'command-panel-output'], ['History', 'command-panel-history'], ['Edit', 'command-panel-edit']] as const) {
      expect(screen.getByRole('tab', { name }).getAttribute('aria-controls')).toBe(id);
    }
    const panel = document.getElementById('command-panel-output')!;
    expect(panel.getAttribute('role')).toBe('tabpanel');
    expect(document.getElementById('command-panel-configuration')).toBeNull();
    expect(document.getElementById('command-panel-previous-runs')).toBeNull();
  });

  it('selecting a command stays on Output and does not open the editor', async () => {
    await open();
    await fireEvent.click(rowButton('beta'));
    expect(selectedId()).toBe('beta');
    expect(screen.getByRole('tab', { name: 'Output', selected: true })).toBeTruthy();
    expect(screen.queryByRole('textbox', { name: 'Label' })).toBeNull();
  });

  it('Output shows the selected command\'s latest finished run without expanding anything', async () => {
    runs = [run('beta', 'b2', { startedAtEpochMs: 5000, transcript: [line({ body: 'beta latest sentinel' })] }), run('beta', 'b1', { transcript: [line({ body: 'beta older sentinel' })] })];
    await open();
    await fireEvent.click(rowButton('beta'));
    const panel = document.getElementById('command-panel-output')!;
    expect(await within(panel).findByText('beta latest sentinel')).toBeTruthy();
    expect(within(panel).queryByText('beta older sentinel')).toBeNull();
  });

  it('Output shows an empty state for a command that has never run', async () => {
    await open();
    await fireEvent.click(rowButton('alpha'));
    expect(within(document.getElementById('command-panel-output')!).getByText(/no (runs|output) yet/i)).toBeTruthy();
  });

  it('Output follows a live run and History lists today\'s runs', async () => {
    const user = userEvent.setup();
    await open();
    await user.click(screen.getByRole('button', { name: 'Run Beta' }));
    runs = [run('beta', 'new-run', { running: true, exitCode: null, processId: 77, transcript: [line({ body: 'live sentinel' })] }), run('beta', 'old', { transcript: [line({ body: 'old sentinel' })] })];
    feed.publish('quick-command-history', runs);
    const output = document.getElementById('command-panel-output')!;
    expect(await within(output).findByText('live sentinel')).toBeTruthy();
    expect(within(output).queryByText('old sentinel')).toBeNull();
    await user.click(screen.getByRole('tab', { name: 'History' }));
    const history = document.getElementById('command-panel-history')!;
    expect(await within(history).findByText('old sentinel')).toBeTruthy();
    expect(within(history).getByText('live sentinel')).toBeTruthy();
  });

  it('the Edit tab shows the editor for the selected command', async () => {
    const user = userEvent.setup();
    await open();
    await user.click(rowButton('beta'));
    await user.click(screen.getByRole('tab', { name: 'Edit' }));
    expect(screen.getByRole('tab', { name: 'Edit', selected: true })).toBeTruthy();
    expect(document.getElementById('command-panel-edit')!.getAttribute('role')).toBe('tabpanel');
    expect(labelField().value).toBe('Beta');
  });

  it('a notification deep link with a run id lands on History with that run expanded', async () => {
    runs = [run('beta', 'r2', { startedAtEpochMs: 3000, transcript: [line({ body: 'r2 sentinel' })] }), run('beta', 'r1', { transcript: [line({ body: 'r1 sentinel' })] })];
    let target: { commandId: string; runId: string } | null = { commandId: 'beta', runId: 'r1' };
    overrides.take_quick_command_notification_target = () => { const next = target; target = null; return next; };
    await open();
    expect(await screen.findByRole('tab', { name: 'History', selected: true })).toBeTruthy();
    await waitFor(() => expect(screen.getByText('r1 sentinel').closest('details')?.open).toBe(true));
    expect(screen.getByText('r2 sentinel').closest('details')?.open).toBe(false);
  });
});

describe('Ctrl+E, Ctrl+S, Ctrl+Enter', () => {
  it('Ctrl+E opens Edit for the selected command with focus in Label', async () => {
    await open();
    await editAlpha();
    expect(screen.getByRole('tab', { name: 'Edit', selected: true })).toBeTruthy();
    expect(labelField().value).toBe('Alpha');
  });

  it('Ctrl+S saves the draft without running, prevents the browser default and announces "Saved"', async () => {
    await open();
    await editAlpha();
    await dirtyLabel('Alpha saved');
    const proceeded = await press('s', { ctrlKey: true });
    expect(proceeded).toBe(false);
    await waitFor(() => expect(saves()).toHaveLength(1));
    expect(saves()[0].entries.find((item) => item.id === 'alpha')?.label).toBe('Alpha saved');
    await waitFor(() => expect(live()).toContain('Saved'));
    expect(of('run_quick_command')).toHaveLength(0);
  });

  it('Ctrl+Enter saves first, then runs exactly the saved command id, shows Output and announces "Run started"', async () => {
    await open();
    await editAlpha();
    await dirtyLabel('Alpha runs');
    await press('Enter', { ctrlKey: true });
    await waitFor(() => expect(of('run_quick_command')).toHaveLength(1));
    expect(of('run_quick_command')[0]).toEqual({ request: { id: 'alpha' } });
    expect(saves()).toHaveLength(1);
    expect(saves()[0].entries.find((item) => item.id === 'alpha')?.label).toBe('Alpha runs');
    expect(calls.findIndex((call) => call.command === 'save_quick_commands_settings')).toBeLessThan(calls.findIndex((call) => call.command === 'run_quick_command'));
    expect(await screen.findByRole('tab', { name: 'Output', selected: true })).toBeTruthy();
    await waitFor(() => expect(live()).toContain('Run started'));
  });

  it('Ctrl+Enter with an invalid draft neither saves nor runs and keeps the errors visible', async () => {
    await open();
    await editAlpha();
    const user = userEvent.setup();
    await user.clear(labelField());
    await press('Enter', { ctrlKey: true });
    expect(await screen.findByRole('alert')).toBeTruthy();
    expect(screen.getByRole('alert').textContent).toContain('Label is required.');
    expect(saves()).toHaveLength(0);
    expect(of('run_quick_command')).toHaveLength(0);
    expect(screen.getByRole('tab', { name: 'Edit', selected: true })).toBeTruthy();
  });

  it('a failed save on Ctrl+Enter does not run', async () => {
    overrides.save_quick_commands_settings = () => { throw new Error('disk full'); };
    await open();
    await editAlpha();
    await dirtyLabel('Alpha doomed');
    await press('Enter', { ctrlKey: true });
    await waitFor(() => expect(screen.getByRole('alert').textContent).toContain('disk full'));
    expect(of('run_quick_command')).toHaveLength(0);
  });

  it('the shortcuts are advertised with aria-keyshortcuts', async () => {
    await open();
    await editAlpha();
    const keys = [...document.querySelectorAll('[aria-keyshortcuts]')].map((node) => node.getAttribute('aria-keyshortcuts')).join(' ');
    expect(keys).toMatch(/Control\+S|Ctrl\+S/);
    expect(keys).toMatch(/Control\+Enter|Ctrl\+Enter/);
  });
});

describe('Escape in the editor', () => {
  it('a clean editor closes to Output, focuses the command row and does not hide the panel', async () => {
    await open();
    await editAlpha();
    const proceeded = await press('Escape');
    expect(proceeded).toBe(false);
    expect(await screen.findByRole('tab', { name: 'Output', selected: true })).toBeTruthy();
    await waitFor(() => expect(document.activeElement).toBe(rowButton('alpha')));
    expect(hides()).toBe(0);
  });

  it('a dirty editor asks first: alertdialog, aria-modal, Keep editing has initial focus, nothing is hidden or saved', async () => {
    await open();
    await editAlpha();
    await dirtyLabel();
    const proceeded = await press('Escape');
    expect(proceeded).toBe(false);
    const dialog = await screen.findByRole('alertdialog');
    expect(dialog.getAttribute('aria-modal')).toBe('true');
    expect(dialog.getAttribute('aria-labelledby') || dialog.getAttribute('aria-label')).toBeTruthy();
    expect(within(dialog).getAllByRole('button').map((button) => button.textContent?.trim())).toEqual(['Keep editing', 'Discard', 'Save and switch']);
    await waitFor(() => expect(document.activeElement).toBe(within(dialog).getByRole('button', { name: 'Keep editing' })));
    expect(hides()).toBe(0);
    expect(saves()).toHaveLength(0);
  });

  it('Escape inside the dialog is Keep editing: dialog closes, the draft survives, focus returns to the field', async () => {
    await open();
    await editAlpha();
    await dirtyLabel('Alpha keep');
    await press('Escape');
    await screen.findByRole('alertdialog');
    const proceeded = await press('Escape');
    expect(proceeded).toBe(false);
    await waitFor(() => expect(screen.queryByRole('alertdialog')).toBeNull());
    expect(labelField().value).toBe('Alpha keep');
    await waitFor(() => expect(document.activeElement).toBe(labelField()));
    expect(hides()).toBe(0);
  });

  it('Discard throws the draft away without saving, closes to Output and focuses the row', async () => {
    const user = userEvent.setup();
    await open();
    await editAlpha();
    await dirtyLabel('Alpha thrown away');
    await press('Escape');
    await user.click(within(await screen.findByRole('alertdialog')).getByRole('button', { name: 'Discard' }));
    expect(screen.queryByRole('alertdialog')).toBeNull();
    expect(saves()).toHaveLength(0);
    expect(await screen.findByRole('tab', { name: 'Output', selected: true })).toBeTruthy();
    await waitFor(() => expect(document.activeElement).toBe(rowButton('alpha')));
    await user.click(screen.getByRole('tab', { name: 'Edit' }));
    expect(labelField().value).toBe('Alpha');
  });

  it('the dialog backdrop is a child of the whole panel, so it dims and blocks the list as well as the editor', async () => {
    await open();
    await editAlpha();
    await dirtyLabel();
    await press('Escape');
    const dialog = await screen.findByRole('alertdialog');
    const backdrop = dialog.parentElement!;
    const panel = document.getElementById('command-panel')!;
    expect(panel.contains(backdrop)).toBe(true);
    expect(document.querySelector('.command-editor')!.contains(backdrop)).toBe(false);
    expect(document.querySelector('.command-list')!.contains(backdrop)).toBe(false);
  });

  it('Tab cycles inside the dialog', async () => {
    await open();
    await editAlpha();
    await dirtyLabel();
    await press('Escape');
    const dialog = await screen.findByRole('alertdialog');
    const buttons = within(dialog).getAllByRole('button');
    await waitFor(() => expect(document.activeElement).toBe(buttons[0]));
    await press('Tab');
    expect(document.activeElement).toBe(buttons[1]);
    await press('Tab');
    expect(document.activeElement).toBe(buttons[2]);
    await press('Tab');
    expect(document.activeElement).toBe(buttons[0]);
    await press('Tab', { shiftKey: true });
    expect(document.activeElement).toBe(buttons[2]);
  });
});

describe('switching command with unsaved changes', () => {
  async function dirtyThenClickBeta() {
    const user = userEvent.setup();
    await open();
    await editAlpha();
    await dirtyLabel('Alpha renamed');
    await user.click(rowButton('beta'));
    return { user, dialog: await screen.findByRole('alertdialog') };
  }

  it('clicking another row opens the dialog instead of switching', async () => {
    await dirtyThenClickBeta();
    expect(selectedId()).toBe('alpha');
    expect(labelField().value).toBe('Alpha renamed');
  });

  it('Space on another row is guarded the same way', async () => {
    await open();
    await editAlpha();
    await dirtyLabel('Alpha renamed');
    rowButton('beta').focus();
    await press(' ');
    expect(await screen.findByRole('alertdialog')).toBeTruthy();
    expect(selectedId()).toBe('alpha');
  });

  it('Keep editing stays on the same command with the draft intact', async () => {
    const { user, dialog } = await dirtyThenClickBeta();
    await user.click(within(dialog).getByRole('button', { name: 'Keep editing' }));
    expect(screen.queryByRole('alertdialog')).toBeNull();
    expect(selectedId()).toBe('alpha');
    expect(labelField().value).toBe('Alpha renamed');
    expect(saves()).toHaveLength(0);
  });

  it('Discard switches to the other command and drops the draft', async () => {
    const { user, dialog } = await dirtyThenClickBeta();
    await user.click(within(dialog).getByRole('button', { name: 'Discard' }));
    await waitFor(() => expect(selectedId()).toBe('beta'));
    expect(saves()).toHaveLength(0);
    expect(rowButton('alpha').textContent).toBe('Alpha');
  });

  it('Save and switch saves the draft, then selects the other command', async () => {
    const { user, dialog } = await dirtyThenClickBeta();
    await user.click(within(dialog).getByRole('button', { name: 'Save and switch' }));
    await waitFor(() => expect(saves()).toHaveLength(1));
    expect(saves()[0].entries.map((item) => [item.id, item.label])).toEqual([['alpha', 'Alpha renamed'], ['beta', 'Beta'], ['gamma', 'Gamma']]);
    await waitFor(() => expect(selectedId()).toBe('beta'));
    expect(screen.queryByRole('alertdialog')).toBeNull();
    expect(of('run_quick_command')).toHaveLength(0);
  });

  it('Save and switch with an invalid draft does not switch and shows the errors', async () => {
    const user = userEvent.setup();
    await open();
    await editAlpha();
    await user.clear(labelField());
    await user.click(rowButton('beta'));
    await user.click(within(await screen.findByRole('alertdialog')).getByRole('button', { name: 'Save and switch' }));
    expect(saves()).toHaveLength(0);
    expect(selectedId()).toBe('alpha');
    expect(await screen.findByRole('alert')).toBeTruthy();
  });

  it('a clean editor switches without a dialog', async () => {
    const user = userEvent.setup();
    await open();
    await editAlpha();
    await user.click(rowButton('beta'));
    expect(screen.queryByRole('alertdialog')).toBeNull();
    expect(selectedId()).toBe('beta');
  });
});

describe('list: Enter runs, F2 renames', () => {
  it('Enter on a row runs that command (id only) and does not just select it', async () => {
    await open();
    rowButton('beta').focus();
    const proceeded = await press('Enter');
    expect(proceeded).toBe(false);
    await waitFor(() => expect(of('run_quick_command')).toEqual([{ request: { id: 'beta' } }]));
    expect(screen.queryByRole('textbox', { name: 'Label' })).toBeNull();
  });

  it('F2 turns the label into a focused, prefilled rename box without opening the editor', async () => {
    await open();
    rowButton('alpha').focus();
    const proceeded = await press('F2');
    expect(proceeded).toBe(false);
    const box = await within(rowItem('alpha')).findByRole<HTMLInputElement>('textbox', { name: /rename/i });
    expect(box.value).toBe('Alpha');
    await waitFor(() => expect(document.activeElement).toBe(box));
    expect(screen.queryByRole('tab', { name: 'Edit', selected: true })).toBeNull();
  });

  it('Enter saves a label-only change, leaves every other field alone and focuses the row', async () => {
    entries = [entry('alpha', 'Alpha', { cwd: 'C:\\work', args: ['--flag'] }), entry('beta', 'Beta')];
    const user = userEvent.setup();
    await open();
    rowButton('alpha').focus();
    await press('F2');
    const box = await within(rowItem('alpha')).findByRole<HTMLInputElement>('textbox', { name: /rename/i });
    await user.clear(box);
    await user.type(box, 'Alpha two');
    const proceeded = await press('Enter');
    expect(proceeded).toBe(false);
    await waitFor(() => expect(saves()).toHaveLength(1));
    expect(saves()[0].entries[0]).toEqual({ ...entries[0], label: 'Alpha two' });
    expect(saves()[0].entries).toHaveLength(2);
    await waitFor(() => expect(within(rowItem('alpha')).queryByRole('textbox')).toBeNull());
    expect(rowButton('alpha').textContent).toBe('Alpha two');
    await waitFor(() => expect(document.activeElement).toBe(rowButton('alpha')));
    expect(of('run_quick_command')).toHaveLength(0);
  });

  it('Escape cancels the rename: no save, old label, focus on the row, panel stays open', async () => {
    const user = userEvent.setup();
    await open();
    rowButton('alpha').focus();
    await press('F2');
    const box = await within(rowItem('alpha')).findByRole<HTMLInputElement>('textbox', { name: /rename/i });
    await user.clear(box);
    await user.type(box, 'Nope');
    const proceeded = await press('Escape');
    expect(proceeded).toBe(false);
    await waitFor(() => expect(within(rowItem('alpha')).queryByRole('textbox')).toBeNull());
    expect(saves()).toHaveLength(0);
    expect(rowButton('alpha').textContent).toBe('Alpha');
    await waitFor(() => expect(document.activeElement).toBe(rowButton('alpha')));
    expect(hides()).toBe(0);
  });

  it('an empty label is not saved: the rename stays open', async () => {
    const user = userEvent.setup();
    await open();
    rowButton('alpha').focus();
    await press('F2');
    const box = await within(rowItem('alpha')).findByRole<HTMLInputElement>('textbox', { name: /rename/i });
    await user.clear(box);
    await press('Enter');
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(saves()).toHaveLength(0);
    expect(within(rowItem('alpha')).queryByRole('textbox', { name: /rename/i })).toBeTruthy();
  });

  it('a failed rename save restores the old label and reports the error', async () => {
    overrides.save_quick_commands_settings = () => { throw new Error('read-only disk'); };
    const user = userEvent.setup();
    await open();
    rowButton('alpha').focus();
    await press('F2');
    const box = await within(rowItem('alpha')).findByRole<HTMLInputElement>('textbox', { name: /rename/i });
    await user.clear(box);
    await user.type(box, 'Broken');
    await press('Enter');
    expect(await screen.findByText(/read-only disk/)).toBeTruthy();
    await waitFor(() => expect(rowButton('alpha').textContent).toBe('Alpha'));
  });

  it('Alt+Arrow reordering still works on the row', async () => {
    await open();
    rowButton('alpha').focus();
    await press('ArrowDown', { altKey: true });
    const order = [...document.querySelectorAll('[data-command-id]')].map((node) => node.getAttribute('data-command-id'));
    expect(order).toEqual(['beta', 'alpha', 'gamma']);
  });
});

describe('+ New', () => {
  it('adds an "Untitled command" row, opens Edit and puts focus in Label; nothing is saved yet', async () => {
    const user = userEvent.setup();
    await open();
    await user.click(screen.getByRole('button', { name: 'Create command' }));
    expect(screen.getByRole('tab', { name: 'Edit', selected: true })).toBeTruthy();
    await waitFor(() => expect(document.activeElement).toBe(labelField()));
    expect(within(document.querySelector<HTMLElement>('.command-list')!).getByText('Untitled command')).toBeTruthy();
    expect(document.querySelectorAll('[data-command-id]')).toHaveLength(4);
    expect(saves()).toHaveLength(0);
  });

  it('Cancel removes the untitled row, leaves the editor and focuses the + button', async () => {
    const user = userEvent.setup();
    await open();
    await user.click(screen.getByRole('button', { name: 'Create command' }));
    await user.click(screen.getByRole('button', { name: 'Cancel command editing' }));
    expect(within(document.querySelector<HTMLElement>('.command-list')!).queryByText('Untitled command')).toBeNull();
    expect(document.querySelectorAll('[data-command-id]')).toHaveLength(3);
    expect(screen.queryByRole('tab', { name: 'Edit', selected: true })).toBeNull();
    await waitFor(() => expect(document.activeElement).toBe(screen.getByRole('button', { name: 'Create command' })));
    expect(saves()).toHaveLength(0);
  });

  it('Escape on an untouched new command behaves like Cancel; once typed in it asks first', async () => {
    const user = userEvent.setup();
    await open();
    await user.click(screen.getByRole('button', { name: 'Create command' }));
    await press('Escape');
    expect(within(document.querySelector<HTMLElement>('.command-list')!).queryByText('Untitled command')).toBeNull();
    await user.click(screen.getByRole('button', { name: 'Create command' }));
    await user.type(labelField(), 'Fresh');
    await press('Escape');
    expect(await screen.findByRole('alertdialog')).toBeTruthy();
    expect(hides()).toBe(0);
  });

  it('switching away from a typed-in new command asks first; Discard removes it', async () => {
    const user = userEvent.setup();
    await open();
    await user.click(screen.getByRole('button', { name: 'Create command' }));
    await user.type(labelField(), 'Fresh');
    await user.click(rowButton('beta'));
    await user.click(within(await screen.findByRole('alertdialog')).getByRole('button', { name: 'Discard' }));
    await waitFor(() => expect(selectedId()).toBe('beta'));
    expect(document.querySelectorAll('[data-command-id]')).toHaveLength(3);
    expect(saves()).toHaveLength(0);
  });
});

describe('Escape layering: rename, dialog, editor, panel', () => {
  it('walks outward one layer per press and only the last press hides the panel', async () => {
    await open();
    await editAlpha();
    await dirtyLabel('Alpha layered');
    // Layer 1: dirty editor -> dialog.
    await press('Escape');
    await screen.findByRole('alertdialog');
    expect(hides()).toBe(0);
    // Layer 2: dialog -> back to the editor.
    await press('Escape');
    await waitFor(() => expect(screen.queryByRole('alertdialog')).toBeNull());
    expect(hides()).toBe(0);
    // Save so the editor is clean, then: editor -> Output.
    await press('s', { ctrlKey: true });
    await waitFor(() => expect(saves()).toHaveLength(1));
    await press('Escape');
    expect(await screen.findByRole('tab', { name: 'Output', selected: true })).toBeTruthy();
    expect(hides()).toBe(0);
    // Layer 4: nothing left -> panel closes, exactly once.
    const proceeded = await press('Escape');
    expect(proceeded).toBe(false);
    await waitFor(() => expect(hides()).toBe(1));
  });

  it('rename is the innermost layer: Escape ends it while an editor is open and leaves the editor alone', async () => {
    await open();
    await editAlpha();
    rowButton('beta').focus();
    await press('F2');
    await within(rowItem('beta')).findByRole('textbox', { name: /rename/i });
    await press('Escape');
    await waitFor(() => expect(within(rowItem('beta')).queryByRole('textbox')).toBeNull());
    expect(screen.getByRole('tab', { name: 'Edit', selected: true })).toBeTruthy();
    expect(hides()).toBe(0);
  });

  it('Escape on an idle panel hides it once', async () => {
    await open();
    rowButton('alpha').focus();
    const proceeded = await press('Escape');
    expect(proceeded).toBe(false);
    await waitFor(() => expect(hides()).toBe(1));
  });

  it('the delete confirmation still consumes Escape before the panel', async () => {
    const user = userEvent.setup();
    await open();
    await user.click(screen.getByRole('button', { name: 'Delete Beta' }));
    await screen.findByRole('alertdialog', { name: 'Confirm Delete' });
    await user.keyboard('{Escape}');
    expect(screen.queryByRole('alertdialog')).toBeNull();
    expect(hides()).toBe(0);
  });
});

describe('live region', () => {
  it('is a single polite, atomic status region that announces Saved and Run started', async () => {
    await open();
    await editAlpha();
    await dirtyLabel('Alpha announced');
    await press('s', { ctrlKey: true });
    await waitFor(() => expect(live()).toContain('Saved'));
    await press('Enter', { ctrlKey: true });
    await waitFor(() => expect(live()).toContain('Run started'));
    const regions = [...document.querySelectorAll('[aria-live="polite"]')];
    expect(regions.length).toBeGreaterThan(0);
    expect(regions.every((region) => region.getAttribute('aria-atomic') === 'true')).toBe(true);
  });
});

describe('narrow-layout row actions', () => {
  it('a More actions menu button offers Rename, Duplicate and Delete for the selected command; Delete asks first', async () => {
    const user = userEvent.setup();
    await open();
    await user.click(rowButton('beta'));
    const more = screen.getByRole('button', { name: /more actions/i });
    await user.click(more);
    const menu = await screen.findByRole('menu');
    expect(within(menu).getByRole('menuitem', { name: /^rename/i })).toBeTruthy();
    expect(within(menu).getByRole('menuitem', { name: /duplicate/i })).toBeTruthy();
    await user.click(within(menu).getByRole('menuitem', { name: /^delete/i }));
    const dialog = await screen.findByRole('alertdialog', { name: 'Confirm Delete' });
    expect(dialog.textContent).toContain('Beta');
    expect(saves()).toHaveLength(0);
    await user.keyboard('{Escape}');
    expect(screen.queryByRole('alertdialog')).toBeNull();
    expect(saves()).toHaveLength(0);
  });

  it('Rename from the More actions menu starts the inline rename for that command', async () => {
    const user = userEvent.setup();
    await open();
    await user.click(rowButton('beta'));
    await user.click(screen.getByRole('button', { name: /more actions/i }));
    await user.click(within(await screen.findByRole('menu')).getByRole('menuitem', { name: /^rename/i }));
    const box = await screen.findByRole<HTMLInputElement>('textbox', { name: /rename/i });
    expect(box.value).toBe('Beta');
  });
});

describe('Output polish', () => {
  it('the transcript starts at its first entry: no blank first line or leading whitespace node', async () => {
    runs = [run('beta', 'b1', { transcript: [line({ body: 'first sentinel' }), line({ body: 'second sentinel', sequence: 2 })] })];
    await open();
    await fireEvent.click(rowButton('beta'));
    const output = document.getElementById('command-panel-output')!;
    await within(output).findByText('first sentinel');
    const shell = output.querySelector<HTMLElement>('.command-transcript-shell')!;
    // Svelte anchors are comment nodes and render nothing; any other first node must be an entry element.
    const first = [...shell.childNodes].find((node) => node.nodeType !== 8)!;
    expect(first.nodeType, 'first rendered child must be an element, not a whitespace text node').toBe(1);
    expect(/^\s/.test(shell.textContent!)).toBe(false);
    expect(/^\s/.test((first as HTMLElement).textContent ?? '')).toBe(false);
  });
});

describe('review regressions', () => {
  const block = (id: string, label: string, commands = ['echo one']) => entry(id, label, { mode: 'commandBlock', targetPath: '', commands });
  const commandsField = () => screen.getByRole<HTMLTextAreaElement>('textbox', { name: 'Commands (one per line)' });
  const deferSave = () => {
    let resolve!: () => void;
    overrides.save_quick_commands_settings = (args: any) => new Promise((done) => { resolve = () => done(args.quickCommands); });
    return () => resolve();
  };

  it('the row button is named by the command label itself and keeps its shortcut hints', async () => {
    await open();
    const row = screen.getByRole('button', { name: /^Alpha$/ });
    expect(row).toBe(rowButton('alpha'));
    expect(screen.queryByRole('button', { name: 'Edit Alpha' })).toBeNull();
    const hints = row.getAttribute('aria-keyshortcuts') ?? '';
    for (const key of ['Enter', 'F2', 'Control+E']) expect(hints).toContain(key);
  });

  it('F2 rename while the editor is dirty updates the Label field and a later save keeps both the rename and the edit', async () => {
    entries = [block('alpha', 'Alpha'), block('beta', 'Beta')];
    const user = userEvent.setup();
    await open();
    await editAlpha();
    await fireEvent.input(commandsField(), { target: { value: 'echo one\necho two' } });
    rowButton('alpha').focus();
    await press('F2');
    const box = await within(rowItem('alpha')).findByRole<HTMLInputElement>('textbox', { name: /rename/i });
    await user.clear(box);
    await user.type(box, 'Alpha2');
    await press('Enter');
    await waitFor(() => expect(labelField().value).toBe('Alpha2'));
    expect(commandsField().value).toBe('echo one\necho two');
    await press('s', { ctrlKey: true });
    await waitFor(() => expect(saves().length).toBeGreaterThan(0));
    const last = saves()[saves().length - 1].entries.find((item) => item.id === 'alpha')!;
    expect(last.label).toBe('Alpha2');
    expect(last.commands).toEqual(['echo one', 'echo two']);
    await waitFor(() => expect(rowButton('alpha').textContent).toBe('Alpha2'));
  });

  describe('reorder with an Untitled draft open', () => {
    const order = () => (saves().at(-1)?.entries ?? []).map((item) => item.id);
    async function withDraft() {
      await open();
      await fireEvent.click(screen.getByRole('button', { name: 'Create command' }));
      await waitFor(() => expect(document.querySelector('[data-draft="true"]')).toBeTruthy());
    }

    it('Alt+ArrowDown and Alt+End save the right order and never include or target the draft', async () => {
      await withDraft();
      rowButton('alpha').focus();
      await press('ArrowDown', { altKey: true });
      await waitFor(() => expect(saves()).toHaveLength(1));
      expect(order()).toEqual(['beta', 'alpha', 'gamma']);
      await waitFor(() => expect(document.querySelector('.command-order-live-region')?.textContent ?? live()).toBeTruthy());
      await new Promise((done) => setTimeout(done, 50));
      rowButton('alpha').focus();
      await press('End', { altKey: true });
      await waitFor(() => expect(saves()).toHaveLength(2));
      expect(order()).toEqual(['beta', 'gamma', 'alpha']);
      expect(document.querySelector('[data-draft="true"]')).toBeTruthy();
      expect(saves().every((save) => save.entries.length === 3)).toBe(true);
    });

    it('a pointer drag past the last saved row drops there, the draft is never the drop target', async () => {
      (globalThis as any).PointerEvent ??= class extends MouseEvent {
        pointerId: number;
        constructor(type: string, init: any = {}) { super(type, init); this.pointerId = init.pointerId ?? 1; }
      };
      await withDraft();
      [...document.querySelectorAll<HTMLElement>('.command-list li[data-command-id]')].forEach((li, index) => {
        li.getBoundingClientRect = () => ({ top: index * 40, height: 30, bottom: index * 40 + 30, left: 0, right: 100, width: 100, x: 0, y: index * 40, toJSON() {} } as DOMRect);
      });
      const alpha = rowItem('alpha');
      await fireEvent(alpha, new PointerEvent('pointerdown', { bubbles: true, cancelable: true, pointerId: 1, button: 0, clientX: 10, clientY: 10 }));
      await fireEvent(alpha, new PointerEvent('pointermove', { bubbles: true, cancelable: true, pointerId: 1, clientX: 10, clientY: 100 }));
      const target = document.querySelector('[data-drop-target="true"]');
      expect(target?.getAttribute('data-command-id'), 'drop target is the last saved row').toBe('gamma');
      expect(target?.hasAttribute('data-draft')).toBe(false);
      await fireEvent(alpha, new PointerEvent('pointerup', { bubbles: true, cancelable: true, pointerId: 1, clientX: 10, clientY: 100 }));
      await waitFor(() => expect(saves()).toHaveLength(1));
      expect(order()).toEqual(['beta', 'gamma', 'alpha']);
    });
  });

  describe('Save and switch while the save is pending', () => {
    async function pending() {
      entries = [block('alpha', 'Alpha'), block('beta', 'Beta')];
      const user = userEvent.setup();
      await open();
      await editAlpha();
      await fireEvent.input(commandsField(), { target: { value: 'echo first' } });
      await user.click(rowButton('beta'));
      const dialog = await screen.findByRole('alertdialog');
      const resolve = deferSave();
      await user.click(within(dialog).getByRole('button', { name: 'Save and switch' }));
      await waitFor(() => expect(saves()).toHaveLength(1));
      return { user, resolve };
    }

    it('an edit typed while the save is pending is kept and the panel does not switch to Beta', async () => {
      const { resolve } = await pending();
      await fireEvent.input(commandsField(), { target: { value: 'echo first\necho newer' } });
      resolve();
      await new Promise((done) => setTimeout(done, 50));
      await waitFor(() => expect(commandsField().value).toBe('echo first\necho newer'));
      expect(selectedId()).toBe('alpha');
      expect(selectedId()).not.toBe('beta');
    });

    it('while the save is pending focus stays inside the dialog and Escape is handled without hiding the panel', async () => {
      const { resolve } = await pending();
      const dialog = screen.getByRole('alertdialog');
      expect(dialog.contains(document.activeElement), 'focus must stay in the dialog, not on body').toBe(true);
      const proceeded = await press('Escape');
      expect(proceeded).toBe(false);
      expect(hides()).toBe(0);
      resolve();
    });
  });

  describe('Enter on a row while commands run', () => {
    it('another command active (no launch in flight): Enter starts this one, runs are concurrent', async () => {
      runs = [run('alpha', 'live', { running: true, exitCode: null, processId: 91 })];
      await open();
      await screen.findByRole('button', { name: 'Stop Alpha' });
      rowButton('beta').focus();
      await press('Enter');
      await waitFor(() => expect(of('run_quick_command')).toEqual([{ request: { id: 'beta' } }]));
      expect(live()).not.toContain('Another command is running');
    });

    it('a launch in flight: Enter on another row announces "Another command is running" and does not run', async () => {
      let finish!: (value: unknown) => void;
      overrides.run_quick_command = () => new Promise((resolve) => { finish = resolve; });
      const user = userEvent.setup();
      await open();
      await user.click(screen.getByRole('button', { name: 'Run Alpha' }));
      await waitFor(() => expect(of('run_quick_command')).toHaveLength(1));
      rowButton('beta').focus();
      await press('Enter');
      await waitFor(() => expect(live()).toContain('Another command is running'));
      expect(of('run_quick_command')).toHaveLength(1);
      expect(selectedId()).not.toBe('beta');
      finish({ runId: 'new-run', processId: 77 });
    });

    it('Enter on the row whose command is already active announces "{label} is already running" and does not run again', async () => {
      runs = [run('alpha', 'live', { running: true, exitCode: null, processId: 91 })];
      await open();
      await screen.findByRole('button', { name: 'Stop Alpha' });
      rowButton('alpha').focus();
      await press('Enter');
      await waitFor(() => expect(live()).toContain('Alpha is already running'));
      expect(of('run_quick_command')).toHaveLength(0);
    });
  });
});
