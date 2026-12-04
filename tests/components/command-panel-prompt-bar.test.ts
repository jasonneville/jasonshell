// Phase 6 of the Quick Commands redesign: the runtime prompt bar (`CommandInputRequest`) gains show/hide and a counter
// for secrets, Ctrl+Shift+I to jump to a waiting prompt, no focus stealing from the editor, and "Declare as an input"
// (docs/plans/quick-commands-console-input-editor.md section 6/7, mockup state "adhoc"). Written RED before the implementation.
import { fireEvent, screen, waitFor, within } from '@testing-library/svelte';
import userEvent from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { commandsField, editEntry, entry, h, inputRows, installHarness, labelField, line, live, of, open, press, rowButton, rowField, run, saves } from '../support/commandPanelInputsHarness';

installHarness(() => [
  entry('alpha', 'Alpha', { mode: 'commandBlock', targetPath: '', commands: ['pwsh ./deploy.ps1 -Env staging'] }),
  entry('beta', 'Beta', { mode: 'commandBlock', targetPath: '', commands: ['echo beta'] })
]);

const asking = (extra: Record<string, unknown> = {}, id = 'alpha') => run(id, 'live', {
  running: true, exitCode: null, processId: 91,
  transcript: [line({ kind: 'password', requestId: 'req-1', prompt: 'Deploy token for staging:', secret: true, pending: true, maxLength: 128, ...extra })]
});
const region = () => screen.findByRole('region', { name: 'Backend input required' });
const u = () => userEvent.setup();
const SECRET = 'hunter2-plain';
const CTRL_SHIFT_I = { key: 'I', ctrlKey: true, shiftKey: true } as const;
const promptField = (root: HTMLElement) => root.querySelector<HTMLInputElement | HTMLTextAreaElement>('input, textarea')!;

describe('secret prompt: show/hide and counter', () => {
  it('a secret prompt has a show/hide toggle using aria-pressed that reveals and re-hides the typed value', async () => {
    h.runs = [asking()];
    await open();
    const bar = await region();
    const field = promptField(bar);
    expect(field.type).toBe('password');
    const toggle = within(bar).getByRole('button', { name: 'Show secret input' });
    expect(toggle.getAttribute('aria-pressed')).toBe('false');
    await u().type(field, SECRET);
    await u().click(toggle);
    expect(toggle.getAttribute('aria-pressed')).toBe('true');
    expect(promptField(bar).type).toBe('text');
    expect(promptField(bar).value).toBe(SECRET);
    await u().click(toggle);
    expect(promptField(bar).type).toBe('password');
    expect(bar.textContent).not.toContain(SECRET);
  });

  it('revealing resets to hidden when the field loses focus', async () => {
    h.runs = [asking()];
    await open();
    const bar = await region();
    await u().type(promptField(bar), SECRET);
    const toggle = within(bar).getByRole('button', { name: 'Show secret input' });
    await u().click(toggle);
    expect(promptField(bar).type).toBe('text');
    await fireEvent.blur(promptField(bar));
    await fireEvent.focusOut(bar);
    await waitFor(() => expect(within(bar).getByRole('button', { name: 'Show secret input' }).getAttribute('aria-pressed')).toBe('false'));
    expect(promptField(bar).type).toBe('password');
  });

  it('shows an n/maxLength counter from the request and enforces maxlength', async () => {
    h.runs = [asking()];
    await open();
    const bar = await region();
    expect(bar.textContent).toContain('0/128');
    await u().type(promptField(bar), 'abcde');
    expect(bar.textContent).toContain('5/128');
    expect(promptField(bar).getAttribute('maxlength')).toBe('128');
  });

  it('a non-secret prompt has the counter but no show/hide toggle', async () => {
    h.runs = [asking({ kind: 'text', secret: false, prompt: 'Name?', maxLength: 32 })];
    await open();
    const bar = await region();
    expect(within(bar).queryByRole('button', { name: /show secret input/i })).toBeNull();
    await u().type(within(bar).getByRole('textbox'), 'abc');
    expect(bar.textContent).toContain('3/32');
  });

  it('submit still sends one send_quick_command_input with the secret and no other call carries it', async () => {
    h.runs = [asking()];
    await open();
    const bar = await region();
    await u().type(promptField(bar), SECRET);
    h.runs = [run('alpha', 'live', { running: true, exitCode: null, processId: 91, transcript: [line({ kind: 'input-submitted', requestId: 'req-1', secret: true, redacted: true, sequence: 2 })] })];
    await u().click(within(bar).getByRole('button', { name: 'Submit input' }));
    await waitFor(() => expect(of('send_quick_command_input')).toHaveLength(1));
    expect(of('send_quick_command_input')[0].request).toMatchObject({ id: 'alpha', runId: 'live', requestId: 'req-1', value: SECRET, secret: true });
    expect(h.calls.filter((call) => JSON.stringify(call.args ?? null).includes(SECRET))).toHaveLength(1);
  });
});

describe('Ctrl+Shift+I and focus', () => {
  it('Ctrl+Shift+I from the command list focuses the waiting prompt field and is advertised via aria-keyshortcuts', async () => {
    h.runs = [asking()];
    await open();
    const bar = await region();
    rowButton('beta').focus();
    const proceeded = await press(CTRL_SHIFT_I.key, CTRL_SHIFT_I);
    expect(proceeded).toBe(false);
    await waitFor(() => expect(document.activeElement).toBe(promptField(bar)));
    expect(`${bar.getAttribute('aria-keyshortcuts') ?? ''} ${promptField(bar).getAttribute('aria-keyshortcuts') ?? ''}`).toMatch(/Control\+Shift\+I|Ctrl\+Shift\+I/);
  });

  it('Ctrl+Shift+I works from inside the editor and keeps the draft', async () => {
    h.runs = [asking()];
    await open();
    await editEntry('beta');
    await u().type(labelField(), '!');
    const bar = await region();
    await press(CTRL_SHIFT_I.key, CTRL_SHIFT_I);
    await waitFor(() => expect(document.activeElement).toBe(promptField(bar)));
    expect(labelField().value).toBe('Beta!');
  });

  it('with no waiting prompt Ctrl+Shift+I does nothing and does not steal the key', async () => {
    await open();
    rowButton('beta').focus();
    await press(CTRL_SHIFT_I.key, CTRL_SHIFT_I);
    expect(document.activeElement).toBe(rowButton('beta'));
  });

  it('a prompt arriving while focus is outside any editor field moves focus to the prompt', async () => {
    await open();
    rowButton('beta').focus();
    h.runs = [asking()];
    h.feed.publish('quick-command-history', h.runs);
    const bar = await region();
    await waitFor(() => expect(document.activeElement).toBe(promptField(bar)));
  });

  it('a prompt arriving while the user is typing in the editor does not steal focus and is announced politely', async () => {
    await open();
    await editEntry('beta');
    await u().type(labelField(), 'abc');
    expect(document.activeElement).toBe(labelField());
    h.runs = [asking()];
    h.feed.publish('quick-command-history', h.runs);
    const bar = await region();
    await new Promise((resolve) => setTimeout(resolve, 100));
    expect(document.activeElement).toBe(labelField());
    expect(promptField(bar)).not.toBe(document.activeElement);
    await waitFor(() => expect(live()).toContain('Deploy token for staging'));
    expect(labelField().value).toBe('Betaabc');
  });

  it('typing in the Commands textarea is protected the same way', async () => {
    await open();
    await editEntry('beta');
    commandsField().focus();
    h.runs = [asking()];
    h.feed.publish('quick-command-history', h.runs);
    await region();
    await new Promise((resolve) => setTimeout(resolve, 100));
    expect(document.activeElement).toBe(commandsField());
  });
});

describe('Declare as an input', () => {
  it('a secret prompt offers "Declare as an input", which opens Edit with a prefilled secret row slugged from the prompt', async () => {
    h.runs = [asking()];
    await open();
    await fireEvent.click(rowButton('alpha'));
    const bar = await region();
    await u().click(within(bar).getByRole('button', { name: 'Declare as an input' }));
    expect(screen.getByRole('tab', { name: 'Edit', selected: true })).toBeTruthy();
    expect(inputRows()).toHaveLength(1);
    expect(rowField(1, 'kind').value).toBe('secret');
    expect(rowField(1, 'name').value).toBe('deploy_token_for_staging');
    expect(rowField(1, 'label').value).toMatch(/deploy token for staging/i);
    await waitFor(() => expect(document.contains(document.activeElement) && document.querySelector('[data-input-row]')!.contains(document.activeElement)).toBe(true));
  });

  it('a plain prompt becomes a text row; the name is lowercase, underscore separated, at most 32 characters and never starts with a digit', async () => {
    h.runs = [asking({ kind: 'text', secret: false, prompt: '1) Which environment should we deploy to today, staging or production?' })];
    await open();
    await fireEvent.click(rowButton('alpha'));
    await u().click(within(await region()).getByRole('button', { name: 'Declare as an input' }));
    expect(rowField(1, 'kind').value).toBe('text');
    expect(rowField(1, 'name').value).toMatch(/^[a-z_][a-z0-9_]{0,31}$/u);
    expect(rowField(1, 'name').value.length).toBeLessThanOrEqual(32);
  });

  it('never changes the script: the Commands field is untouched, nothing is saved or run, the editor is just Unsaved', async () => {
    h.runs = [asking()];
    await open();
    await fireEvent.click(rowButton('alpha'));
    await u().click(within(await region()).getByRole('button', { name: 'Declare as an input' }));
    expect(commandsField().value).toBe('pwsh ./deploy.ps1 -Env staging');
    expect(saves()).toHaveLength(0);
    expect(of('run_quick_command')).toHaveLength(0);
    expect(screen.getByText('Unsaved')).toBeTruthy();
  });

  it('the live prompt stays answerable after declaring (the run is still waiting)', async () => {
    h.runs = [asking()];
    await open();
    await fireEvent.click(rowButton('alpha'));
    await u().click(within(await region()).getByRole('button', { name: 'Declare as an input' }));
    expect(screen.getByRole('region', { name: 'Backend input required' })).toBeTruthy();
  });

  it('saving the declared row stores a secret input in the camelCase shape with the slugged name', async () => {
    h.runs = [asking()];
    await open();
    await fireEvent.click(rowButton('alpha'));
    await u().click(within(await region()).getByRole('button', { name: 'Declare as an input' }));
    await u().click(screen.getByRole('button', { name: 'Save command' }));
    await waitFor(() => expect(saves()).toHaveLength(1));
    const saved = saves()[0].entries.find((item) => item.id === 'alpha')!;
    expect(saved.commands).toEqual(['pwsh ./deploy.ps1 -Env staging']);
    expect(saved.inputs).toEqual([expect.objectContaining({ kind: 'secret', name: 'deploy_token_for_staging', required: expect.any(Boolean) })]);
    expect(JSON.stringify(saved)).not.toContain('"default"');
  });

  it('declaring when the command already has a clashing name picks a free name instead of a duplicate', async () => {
    h.entries = [entry('alpha', 'Alpha', { mode: 'commandBlock', targetPath: '', commands: ['echo {deploy_token_for_staging}'], inputs: [{ kind: 'text', name: 'deploy_token_for_staging', label: 'Existing', required: false }] })];
    h.runs = [asking()];
    await open();
    await fireEvent.click(rowButton('alpha'));
    await u().click(within(await region()).getByRole('button', { name: 'Declare as an input' }));
    expect(inputRows()).toHaveLength(2);
    expect(rowField(2, 'name').value).not.toBe(rowField(1, 'name').value);
    expect(rowField(2, 'name').value).toMatch(/^deploy_token_for_staging/u);
  });
});
