// Phase 5 of the Quick Commands redesign: the pre-run input form over Output, remembered values, the focusInputs
// notification target, the `inputs` transcript line and the failure banner actions
// (docs/plans/quick-commands-console-input-editor.md section 6/7; mockup states "form", "secret", "failed").
// Real mounted CommandPanelSurface; Phase 2 IPC (`run_quick_command` with `inputs`, `get_quick_command_input_memory`)
// is mocked. Written RED before the implementation.
import { fireEvent, screen, waitFor, within } from '@testing-library/svelte';
import userEvent from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { renderRunPreview } from '../../src/lib/quickCommandInputs';
import {
  commandsField, editEntry, entry, h, hides, installHarness, labelField, line, live, of, open, press, publishEntry, rowButton, run, saves, selectedId
} from '../support/commandPanelInputsHarness';

installHarness(() => [entry('alpha', 'Alpha'), publishEntry(), entry('beta', 'Beta', { mode: 'commandBlock', targetPath: '', commands: ['echo {note}'], inputs: [{ kind: 'text', name: 'note', label: 'Note', required: false }] })]);

const u = () => userEvent.setup();
const form = (name = 'Run Publish release') => screen.findByRole('dialog', { name });
const tag = () => screen.getByLabelText<HTMLInputElement>(/^Release tag/);
const title = () => screen.getByLabelText<HTMLInputElement>(/^Release title/);
const token = () => screen.getByLabelText<HTMLInputElement>(/^GitHub token/);
const runButton = (dialog: HTMLElement) => within(dialog).getByRole('button', { name: 'Run' });
const SECRET = 'hunter2-plain';
async function openForm() {
  await open();
  rowButton('publish').focus();
  await fireEvent.click(rowButton('publish'));
  rowButton('publish').focus();
  await press('Enter');
  return form();
}
const runPayloads = () => of('run_quick_command');
const focusables = (root: HTMLElement) => [...root.querySelectorAll<HTMLElement>('input:not([disabled]), button:not([disabled]), textarea, select, [tabindex]:not([tabindex="-1"])')].filter((node) => !node.hidden);

describe('opening the form', () => {
  it('Enter on a row with declared inputs opens the form named "Run <label>" and does not run', async () => {
    const dialog = await openForm();
    expect(dialog).toBeTruthy();
    expect(runPayloads()).toHaveLength(0);
    expect(document.getElementById('command-panel-output')!.contains(dialog)).toBe(true);
    await waitFor(() => expect(live()).toMatch(/form opened/i));
  });

  it('the row Run button opens the same form', async () => {
    await open();
    await user_click(screen.getByRole('button', { name: 'Run Publish release' }));
    expect(await form()).toBeTruthy();
    expect(runPayloads()).toHaveLength(0);
  });

  it('Ctrl+Enter in the editor saves first, then opens the form instead of running', async () => {
    await open();
    await editEntry('publish');
    await u().type(labelField(), '!');
    await press('Enter', { ctrlKey: true });
    const dialog = await form('Run Publish release!');
    expect(saves()).toHaveLength(1);
    expect(runPayloads()).toHaveLength(0);
    expect(screen.getByRole('tab', { name: 'Output', selected: true })).toBeTruthy();
    expect(dialog).toBeTruthy();
  });

  it('the editor Save and run button opens the form too', async () => {
    await open();
    await editEntry('publish');
    await u().click(screen.getByRole('button', { name: 'Save and run' }));
    expect(await form()).toBeTruthy();
    expect(runPayloads()).toHaveLength(0);
  });

  it('a command without inputs still runs immediately with the id only, and no form opens', async () => {
    await open();
    rowButton('alpha').focus();
    await press('Enter');
    await waitFor(() => expect(runPayloads()).toHaveLength(1));
    expect(runPayloads()[0]).toEqual({ request: { id: 'alpha' } });
    expect(screen.queryByRole('dialog', { name: /^Run / })).toBeNull();
    expect(of('get_quick_command_input_memory')).toHaveLength(0);
  });

  it('a command whose optional inputs are all empty still opens the form (the user decides)', async () => {
    await open();
    rowButton('beta').focus();
    await press('Enter');
    expect(await form('Run Beta')).toBeTruthy();
    expect(runPayloads()).toHaveLength(0);
  });
});
async function user_click(node: Element) { await u().click(node); }

describe('fields, counters and secrets', () => {
  it('renders one field per declared input in declared order, with labels and a required mark', async () => {
    const dialog = await openForm();
    const fields = [...dialog.querySelectorAll<HTMLElement>('input')].filter((node) => node.getAttribute('type') !== 'hidden');
    expect(fields.map((node) => node.getAttribute('data-input-name'))).toEqual(['tag', 'title', 'token']);
    expect(tag().getAttribute('aria-required')).toBe('true');
    expect(title().getAttribute('aria-required')).not.toBe('true');
    expect(tag().type).toBe('text');
  });

  it('every field has a n/maxLength counter that follows typing, and enforces maxlength', async () => {
    const dialog = await openForm();
    await u().type(tag(), 'v0.42.1');
    expect(dialog.textContent).toContain('7/64');
    expect(dialog.textContent).toContain('10/128');
    expect(dialog.textContent).toContain('0/256');
    expect(tag().getAttribute('maxlength')).toBe('64');
    expect(token().getAttribute('maxlength')).toBe('256');
  });

  it('a text input without maxLength counts against the 1024 default', async () => {
    await open();
    rowButton('beta').focus();
    await press('Enter');
    const dialog = await form('Run Beta');
    expect(dialog.textContent).toContain('0/1024');
  });

  it('a secret field is a password input with a show/hide IconButton using aria-pressed that never stores the value in the DOM text', async () => {
    const dialog = await openForm();
    expect(token().type).toBe('password');
    const toggle = within(dialog).getByRole('button', { name: 'Show GitHub token' });
    expect(toggle.getAttribute('aria-pressed')).toBe('false');
    await u().type(token(), SECRET);
    await u().click(toggle);
    expect(toggle.getAttribute('aria-pressed')).toBe('true');
    expect(token().type).toBe('text');
    expect(token().value).toBe(SECRET);
    await u().click(toggle);
    expect(token().type).toBe('password');
    expect(toggle.getAttribute('aria-pressed')).toBe('false');
    expect(dialog.textContent).not.toContain(SECRET);
    expect(within(dialog).queryByRole('button', { name: /show (release tag|release title)/i })).toBeNull();
  });

  it('Will run shows the env block with the secret masked and the rewritten command, equal to renderRunPreview', async () => {
    const dialog = await openForm();
    await u().type(tag(), 'v0.42.1');
    await u().type(token(), SECRET);
    const preview = within(dialog).getByRole('region', { name: 'Will run' });
    const expected = renderRunPreview(publishEntry() as never, { tag: 'v0.42.1', title: 'JasonShell', token: SECRET });
    const rows = [...preview.querySelectorAll<HTMLElement>('[data-preview-env] [data-env-name]')];
    expect(rows.map((row) => row.getAttribute('data-env-name'))).toEqual(expected.env.map((item) => item.name));
    expect(rows.find((row) => row.getAttribute('data-env-name') === 'JS_INPUT_TAG')!.textContent).toContain('v0.42.1');
    expect(rows.find((row) => row.getAttribute('data-env-name') === 'GH_TOKEN')!.textContent).toContain('••••');
    expect([...preview.querySelectorAll('[data-run-line]')].map((node) => node.textContent?.trim())).toEqual(expected.commands);
    expect(document.body.textContent).not.toContain(SECRET);
  });
});

describe('prefill', () => {
  it('asks Rust for the command\'s remembered values with { request: { id } }', async () => {
    await openForm();
    expect(of('get_quick_command_input_memory')).toEqual([{ request: { id: 'publish' } }]);
  });

  it('remembered text values win over defaults; unremembered inputs fall back to their default', async () => {
    h.memory.publish = [{ name: 'tag', value: 'v0.42.0' }, { name: 'title', value: 'Remembered title' }];
    await openForm();
    await waitFor(() => expect(tag().value).toBe('v0.42.0'));
    expect(title().value).toBe('Remembered title');
  });

  it('defaults fill in when nothing is remembered, and the secret is empty', async () => {
    await openForm();
    expect(tag().value).toBe('');
    expect(title().value).toBe('JasonShell');
    expect(token().value).toBe('');
  });

  it('a secret is never prefilled even if the memory reply names it, and unknown names are ignored', async () => {
    h.memory.publish = [{ name: 'token', value: 'leaked-secret' }, { name: 'ghost', value: 'boo' }, { name: 'tag', value: 'v1' }];
    await openForm();
    await waitFor(() => expect(tag().value).toBe('v1'));
    expect(token().value).toBe('');
    expect(document.body.textContent).not.toContain('leaked-secret');
    expect(document.querySelector('[data-input-name="ghost"]')).toBeNull();
  });

  it('a failing memory read still opens the form with defaults', async () => {
    h.overrides.get_quick_command_input_memory = () => { throw new Error('memory unavailable'); };
    await openForm();
    expect(title().value).toBe('JasonShell');
    expect(tag().value).toBe('');
  });
});

describe('focus and trap', () => {
  it('focus goes to the first empty required field', async () => {
    await openForm();
    await waitFor(() => expect(document.activeElement).toBe(tag()));
  });

  it('with the tag remembered the first empty required field is the token', async () => {
    h.memory.publish = [{ name: 'tag', value: 'v1' }];
    await openForm();
    await waitFor(() => expect(document.activeElement).toBe(token()));
  });

  it('when every required field is filled focus goes to the first field', async () => {
    h.entries = [publishEntry({ inputs: [{ kind: 'text', name: 'tag', label: 'Release tag', required: false }, { kind: 'text', name: 'title', label: 'Release title', required: false, default: 'x' }] })];
    await openForm();
    await waitFor(() => expect(document.activeElement).toBe(tag()));
  });

  it('Tab and Shift+Tab wrap inside the form and never reach the list or the tabs', async () => {
    const dialog = await openForm();
    await waitFor(() => expect(document.activeElement).toBe(tag()));
    const stops = focusables(dialog);
    expect(stops.length).toBeGreaterThanOrEqual(5);
    for (let index = 0; index < stops.length + 2; index += 1) {
      await u().tab();
      expect(dialog.contains(document.activeElement)).toBe(true);
    }
    (stops[0] as HTMLElement).focus();
    await u().tab({ shift: true });
    expect(document.activeElement).toBe(stops.at(-1));
    await u().tab();
    expect(document.activeElement).toBe(stops[0]);
  });

  it('the form is trapped for assistive tech too: it is a dialog and the live region announces it', async () => {
    const dialog = await openForm();
    expect(dialog.getAttribute('role')).toBe('dialog');
    expect(dialog.getAttribute('aria-modal')).toBe('true');
    expect(runButton(dialog).getAttribute('aria-keyshortcuts')).toMatch(/Control\+Enter|Ctrl\+Enter/);
  });
});

describe('submitting', () => {
  async function fill() {
    await waitFor(() => expect(document.activeElement).toBe(tag()));
    await u().type(tag(), 'v0.42.1');
    await u().type(title(), ' 0.42.1');
    await u().type(token(), SECRET);
  }
  const PAYLOAD = { request: { id: 'publish', inputs: [{ name: 'tag', value: 'v0.42.1' }, { name: 'title', value: 'JasonShell 0.42.1' }, { name: 'token', value: SECRET }] } };

  it('Ctrl+Enter sends run_quick_command with the id and every declared input in declared order, closes the form and announces Run started', async () => {
    await openForm();
    await fill();
    const proceeded = await press('Enter', { ctrlKey: true });
    expect(proceeded).toBe(false);
    await waitFor(() => expect(runPayloads()).toHaveLength(1));
    expect(runPayloads()[0]).toEqual(PAYLOAD);
    await waitFor(() => expect(screen.queryByRole('dialog', { name: /^Run / })).toBeNull());
    await waitFor(() => expect(live()).toMatch(/run started/i));
    expect(screen.getByRole('tab', { name: 'Output', selected: true })).toBeTruthy();
  });

  it('the Run button submits the same payload exactly once even when clicked twice quickly', async () => {
    const dialog = await openForm();
    await fill();
    let release: (value: unknown) => void = () => {};
    h.overrides.run_quick_command = () => new Promise((resolve) => { release = resolve; });
    const button = runButton(dialog);
    await u().click(button);
    await u().click(button);
    release({ runId: 'new-run', processId: 77 });
    await waitFor(() => expect(runPayloads()).toHaveLength(1));
    expect(runPayloads()[0]).toEqual(PAYLOAD);
  });

  it('empty optional values are still sent (as empty strings) so Rust sees every declared input', async () => {
    await open();
    rowButton('beta').focus();
    await press('Enter');
    await form('Run Beta');
    await press('Enter', { ctrlKey: true });
    await waitFor(() => expect(runPayloads()).toHaveLength(1));
    expect(runPayloads()[0]).toEqual({ request: { id: 'beta', inputs: [{ name: 'note', value: '' }] } });
  });

  it('the secret value appears in exactly one IPC call: run_quick_command', async () => {
    await openForm();
    await fill();
    await press('Enter', { ctrlKey: true });
    await waitFor(() => expect(runPayloads()).toHaveLength(1));
    expect(h.calls.filter((call) => JSON.stringify(call.args ?? null).includes(SECRET)).map((call) => call.command)).toEqual(['run_quick_command']);
  });

  it('reopening after a submit shows the secret empty', async () => {
    await openForm();
    await fill();
    await press('Enter', { ctrlKey: true });
    await waitFor(() => expect(runPayloads()).toHaveLength(1));
    await waitFor(() => expect(screen.queryByRole('dialog', { name: /^Run / })).toBeNull());
    h.runs = [];
    await fireEvent.click(rowButton('publish'));
    rowButton('publish').focus();
    await press('Enter');
    await form();
    expect(token().value).toBe('');
    expect(token().type).toBe('password');
    expect(document.body.textContent).not.toContain(SECRET);
  });

  it('a rejected run keeps the form open with an alert and the text values, but the secret is cleared', async () => {
    h.overrides.run_quick_command = () => { throw new Error('spawn failed'); };
    await openForm();
    await fill();
    await press('Enter', { ctrlKey: true });
    await waitFor(() => expect(screen.getAllByRole('alert').map((node) => node.textContent).join(' ')).toContain('spawn failed'));
    expect(screen.getByRole('dialog', { name: 'Run Publish release' })).toBeTruthy();
    expect(tag().value).toBe('v0.42.1');
    expect(token().value).toBe('');
  });
});

describe('client validation mirrors the rules', () => {
  it('Run with an empty required field is blocked: inline error tied by aria-describedby, aria-invalid, focus on the first bad field', async () => {
    const dialog = await openForm();
    await u().type(token(), SECRET);
    await u().click(runButton(dialog));
    expect(runPayloads()).toHaveLength(0);
    await waitFor(() => expect(document.activeElement).toBe(tag()));
    expect(tag().getAttribute('aria-invalid')).toBe('true');
    const message = document.getElementById(tag().getAttribute('aria-describedby')!.split(/\s+/u).find((id) => /required/i.test(document.getElementById(id)?.textContent ?? ''))!)!;
    expect(message.textContent).toMatch(/release tag.*required|required/i);
    expect(screen.getByRole('dialog', { name: 'Run Publish release' })).toBeTruthy();
  });

  it('Ctrl+Enter is blocked the same way, and typing clears the error and then runs', async () => {
    await openForm();
    await press('Enter', { ctrlKey: true });
    expect(runPayloads()).toHaveLength(0);
    await u().type(tag(), 'v1');
    await u().type(token(), SECRET);
    await waitFor(() => expect(tag().getAttribute('aria-invalid')).not.toBe('true'));
    await press('Enter', { ctrlKey: true });
    await waitFor(() => expect(runPayloads()).toHaveLength(1));
  });

  it('a whitespace-only required value counts as empty', async () => {
    const dialog = await openForm();
    await u().type(tag(), '   ');
    await u().type(token(), SECRET);
    await u().click(runButton(dialog));
    expect(runPayloads()).toHaveLength(0);
    expect(tag().getAttribute('aria-invalid')).toBe('true');
  });

  it('a remembered value longer than maxLength never reaches run_quick_command untruncated', async () => {
    h.memory.publish = [{ name: 'tag', value: 'x'.repeat(70) }];
    const dialog = await openForm();
    await waitFor(() => expect(tag().value.length).toBeGreaterThan(0));
    await u().type(token(), SECRET);
    await u().click(runButton(dialog));
    await new Promise((resolve) => setTimeout(resolve, 50));
    for (const payload of runPayloads()) expect((payload.request.inputs as { name: string; value: string }[]).find((item) => item.name === 'tag')!.value.length).toBeLessThanOrEqual(64);
    if (runPayloads().length === 0) expect(tag().getAttribute('aria-invalid')).toBe('true');
  });

  it('line breaks cannot be submitted in a text value (single-line fields)', async () => {
    await openForm();
    expect(tag().tagName).toBe('INPUT');
    await fireEvent.input(tag(), { target: { value: 'a\nb' } });
    await u().type(token(), SECRET);
    await press('Enter', { ctrlKey: true });
    await new Promise((resolve) => setTimeout(resolve, 50));
    for (const payload of runPayloads()) expect(JSON.stringify(payload)).not.toMatch(/\\n|\\r/u);
  });

  it.each([
    ['ESC', '\u001b'],
    ['tab', '\t'],
    ['U+0085', '\u0085']
  ])('a %s control character in a text value is refused client-side like Rust, with the field marked invalid', async (_name, control) => {
    await openForm();
    await fireEvent.input(tag(), { target: { value: `a${control}b` } });
    await u().type(token(), SECRET);
    await press('Enter', { ctrlKey: true });
    await new Promise((resolve) => setTimeout(resolve, 50));
    expect(runPayloads()).toHaveLength(0);
    expect(tag().getAttribute('aria-invalid')).toBe('true');
    expect(screen.getByRole('dialog', { name: 'Run Publish release' })).toBeTruthy();
  });

  it('a control character in a secret is refused too, and the error never shows the value', async () => {
    const dialog = await openForm();
    await u().type(tag(), 'v1');
    await fireEvent.input(token(), { target: { value: `${SECRET}\u001bx` } });
    await u().click(runButton(dialog));
    await new Promise((resolve) => setTimeout(resolve, 50));
    expect(runPayloads()).toHaveLength(0);
    expect(token().getAttribute('aria-invalid')).toBe('true');
    expect(document.body.textContent).not.toContain(SECRET);
  });
});

describe('cancelling', () => {
  it('Escape cancels without running or hiding the panel and returns focus to the command row', async () => {
    await openForm();
    const proceeded = await press('Escape');
    expect(proceeded).toBe(false);
    await waitFor(() => expect(screen.queryByRole('dialog', { name: /^Run / })).toBeNull());
    expect(runPayloads()).toHaveLength(0);
    expect(hides()).toBe(0);
    await waitFor(() => expect(document.activeElement).toBe(rowButton('publish')));
  });

  it('the Cancel button does the same', async () => {
    const dialog = await openForm();
    await u().click(within(dialog).getByRole('button', { name: 'Cancel' }));
    await waitFor(() => expect(screen.queryByRole('dialog', { name: /^Run / })).toBeNull());
    await waitFor(() => expect(document.activeElement).toBe(rowButton('publish')));
    expect(hides()).toBe(0);
  });

  it('cancelling clears the secret: reopening shows it empty and the text values refilled from memory/defaults', async () => {
    await openForm();
    await u().type(token(), SECRET);
    await u().type(tag(), 'typed');
    await press('Escape');
    await waitFor(() => expect(screen.queryByRole('dialog', { name: /^Run / })).toBeNull());
    rowButton('publish').focus();
    await press('Enter');
    await form();
    expect(token().value).toBe('');
    expect(document.body.textContent).not.toContain(SECRET);
  });

  it('opened from the editor, Escape returns to Edit with focus on Save and run', async () => {
    await open();
    await editEntry('publish');
    await u().click(screen.getByRole('button', { name: 'Save and run' }));
    await form();
    await press('Escape');
    await waitFor(() => expect(screen.queryByRole('dialog', { name: /^Run / })).toBeNull());
    expect(screen.getByRole('tab', { name: 'Edit', selected: true })).toBeTruthy();
    expect(document.activeElement).toBe(screen.getByRole('button', { name: 'Save and run' }));
    expect(runPayloads()).toHaveLength(0);
    expect(hides()).toBe(0);
  });

  it('Escape layering: with the form open one Escape closes only the form; the next one hides the idle panel', async () => {
    await openForm();
    await press('Escape');
    await waitFor(() => expect(screen.queryByRole('dialog', { name: /^Run / })).toBeNull());
    expect(hides()).toBe(0);
    await press('Escape');
    await waitFor(() => expect(hides()).toBe(1));
  });
});

describe('focusInputs notification target', () => {
  const targetOnce = (target: { commandId: string; runId: string; focusInputs?: boolean }) => {
    let next: typeof target | null = target;
    h.overrides.take_quick_command_notification_target = () => { const value = next; next = null; return value; };
  };

  it('{commandId, runId:"", focusInputs:true} selects the command, shows Output and opens the form with focus inside', async () => {
    targetOnce({ commandId: 'publish', runId: '', focusInputs: true });
    await open();
    const dialog = await form();
    expect(selectedId()).toBe('publish');
    expect(screen.getByRole('tab', { name: 'Output', selected: true })).toBeTruthy();
    await waitFor(() => expect(dialog.contains(document.activeElement)).toBe(true));
    await waitFor(() => expect(document.activeElement).toBe(tag()));
    expect(runPayloads()).toHaveLength(0);
  });

  it('without focusInputs it only reveals the command', async () => {
    targetOnce({ commandId: 'publish', runId: '' });
    await open();
    await waitFor(() => expect(selectedId()).toBe('publish'));
    expect(screen.queryByRole('dialog', { name: /^Run / })).toBeNull();
  });

  it('focusInputs for a command with no declared inputs reveals it without a form', async () => {
    targetOnce({ commandId: 'alpha', runId: '', focusInputs: true });
    await open();
    await waitFor(() => expect(selectedId()).toBe('alpha'));
    expect(screen.queryByRole('dialog', { name: /^Run / })).toBeNull();
    expect(runPayloads()).toHaveLength(0);
  });

  it('a dirty editor blocks focusInputs the same way it blocks reveal: no form, an error explains', async () => {
    await open();
    await editEntry('alpha');
    await u().type(labelField(), 'x');
    targetOnce({ commandId: 'publish', runId: '', focusInputs: true });
    await waitFor(() => expect(h.listeners.has('command-panel:notification-target')).toBe(true));
    h.listeners.get('command-panel:notification-target')!({ payload: null });
    await waitFor(() => expect(of('take_quick_command_notification_target').length).toBeGreaterThan(1));
    await new Promise((resolve) => setTimeout(resolve, 50));
    expect(screen.queryByRole('dialog', { name: 'Run Publish release' })).toBeNull();
    expect(labelField().value).toBe('Alphax');
  });
});

describe('inputs transcript line', () => {
  const inputsRun = (extra: Record<string, unknown> = {}) => run('publish', 'r1', {
    transcript: [line({ kind: 'inputs', body: 'JS_INPUT_TAG=v1\nGH_TOKEN=[secret]', sequence: 1 }), line({ kind: 'stdout', body: 'released', sequence: 2 })], ...extra
  });

  it('renders as an inert styled line, never as a prompt', async () => {
    h.runs = [inputsRun()];
    await open();
    await fireEvent.click(rowButton('publish'));
    const output = document.getElementById('command-panel-output')!;
    const node = await waitFor(() => { const found = output.querySelector<HTMLElement>('[data-kind="inputs"]'); expect(found).toBeTruthy(); return found!; });
    expect(node.textContent).toContain('JS_INPUT_TAG=v1');
    expect(node.textContent).toContain('GH_TOKEN=[secret]');
    expect(node.querySelector('input, textarea, button')).toBeNull();
    expect(node.getAttribute('role')).not.toBe('button');
    const stdout = output.querySelector<HTMLElement>('[data-kind="stdout"]')!;
    expect(node.className).not.toBe(stdout.className);
    expect(screen.queryByRole('region', { name: 'Backend input required' })).toBeNull();
  });

  it('is also shown in History', async () => {
    h.runs = [inputsRun()];
    await open();
    await fireEvent.click(rowButton('publish'));
    await u().click(screen.getByRole('tab', { name: 'History' }));
    const history = document.getElementById('command-panel-history')!;
    expect((await within(history).findAllByText(/GH_TOKEN=\[secret\]/)).length).toBeGreaterThan(0);
  });
});

describe('failure banner', () => {
  const failed = (extra: Record<string, unknown> = {}) => run('publish', 'rf', { exitCode: 1, transcript: [line({ kind: 'inputs', body: 'JS_INPUT_TAG=v0.42.0\nGH_TOKEN=[secret]', sequence: 1 }), line({ kind: 'stderr', body: 'tag_name already exists', sequence: 2 })], ...extra });

  it('a failed run of a command with inputs shows a role=alert banner with both actions; a successful run does not', async () => {
    h.runs = [failed()];
    await open();
    await fireEvent.click(rowButton('publish'));
    const banner = await waitFor(() => { const node = document.querySelector<HTMLElement>('#command-panel-output [data-run-failure]'); expect(node).toBeTruthy(); return node!; });
    expect(banner.getAttribute('role')).toBe('alert');
    expect(banner.textContent).toMatch(/exit(ed)? 1/i);
    expect(within(banner).getByRole('button', { name: 'Run again with new values' })).toBeTruthy();
    expect(within(banner).getByRole('button', { name: 'Edit command' })).toBeTruthy();
  });

  it('is absent after a successful run and for a failed command that declares no inputs', async () => {
    h.runs = [run('publish', 'ok', { exitCode: 0 }), run('alpha', 'af', { exitCode: 2 })];
    await open();
    await fireEvent.click(rowButton('publish'));
    expect(document.querySelector('#command-panel-output [data-run-failure]')).toBeNull();
    await fireEvent.click(rowButton('alpha'));
    await waitFor(() => expect(selectedId()).toBe('alpha'));
    expect(document.querySelector('#command-panel-output [data-run-failure]')).toBeNull();
  });

  it('Run again with new values reopens the form with defaults/memory and an empty secret', async () => {
    h.runs = [failed()];
    h.memory.publish = [{ name: 'tag', value: 'v0.42.0' }];
    await open();
    await fireEvent.click(rowButton('publish'));
    await u().click(await screen.findByRole('button', { name: 'Run again with new values' }));
    await form();
    expect(token().value).toBe('');
    await waitFor(() => expect(tag().value).toBe('v0.42.0'));
    await waitFor(() => expect(document.activeElement).toBe(token()));
  });

  it('in the same session it refills the LAST submitted text values (not the stored memory) and leaves the secret empty', async () => {
    h.memory.publish = [{ name: 'tag', value: 'old-memory' }];
    await openForm();
    await waitFor(() => expect(tag().value).toBe('old-memory'));
    await u().clear(tag());
    await u().type(tag(), 'v9');
    await u().type(token(), SECRET);
    await press('Enter', { ctrlKey: true });
    await waitFor(() => expect(runPayloads()).toHaveLength(1));
    h.runs = [run('publish', 'new-run', { exitCode: 1, transcript: [line({ kind: 'stderr', body: 'boom', sequence: 1 })] })];
    h.feed.publish('quick-command-history', h.runs);
    await u().click(await screen.findByRole('button', { name: 'Run again with new values' }));
    await form();
    await waitFor(() => expect(tag().value).toBe('v9'));
    expect(token().value).toBe('');
    expect(document.body.textContent).not.toContain(SECRET);
  });

  it('Edit command opens the Edit tab with focus in the Commands field', async () => {
    h.runs = [failed()];
    await open();
    await fireEvent.click(rowButton('publish'));
    await u().click(await screen.findByRole('button', { name: 'Edit command' }));
    expect(screen.getByRole('tab', { name: 'Edit', selected: true })).toBeTruthy();
    await waitFor(() => expect(document.activeElement).toBe(commandsField()));
    expect(labelField().value).toBe('Publish release');
  });
});
