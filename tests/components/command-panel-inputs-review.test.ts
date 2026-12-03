// Regression tests for the Phase 4-6 review findings of the Quick Commands redesign (docs/plans/quick-commands-console-
// input-editor.md section 6): cancel while submitting, prompts versus inline rename, quick-fix focus and secret fixes,
// panel hiding clearing secrets, validation-summary announcing, assorted LOWs, and the dirty-draft run guard.
// Real mounted CommandPanelSurface; only Tauri is mocked. Written RED before the fixes.
import { fireEvent, screen, waitFor, within } from '@testing-library/svelte';
import userEvent from '@testing-library/user-event';
import { afterEach, describe, expect, it } from 'vitest';
import {
  commandsField, editEntry, entry, h, inputRows, installHarness, labelField, line, live, of, open, press, publishEntry, rowButton, rowField, run, saves, type InputDef
} from '../support/commandPanelInputsHarness';

installHarness(() => [
  entry('alpha', 'Alpha', { mode: 'commandBlock', targetPath: '', commands: ['echo hi'] }),
  publishEntry(),
  entry('beta', 'Beta', { mode: 'commandBlock', targetPath: '', commands: ['echo beta'] })
]);

const u = () => userEvent.setup();
const SECRET = 'hunter2-plain';
const setCommands = (value: string) => fireEvent.input(commandsField(), { target: { value } });
const saveButton = () => screen.getByRole('button', { name: 'Save command' });
const form = () => screen.findByRole('dialog', { name: 'Run Publish release' });
const tag = () => screen.getByLabelText<HTMLInputElement>(/^Release tag/);
const token = () => screen.getByLabelText<HTMLInputElement>(/^GitHub token/);
const asking = (extra: Record<string, unknown> = {}, id = 'beta') => run(id, 'live', {
  running: true, exitCode: null, processId: 91,
  transcript: [line({ kind: 'password', requestId: 'req-1', prompt: 'Deploy token for staging:', secret: true, pending: true, maxLength: 128, ...extra })]
});
const publishInputs = (): InputDef[] => publishEntry().inputs!;
async function openForm(via: 'enter' | 'button' = 'enter') {
  await open();
  await fireEvent.click(rowButton('publish'));
  if (via === 'enter') { rowButton('publish').focus(); await press('Enter'); } else await u().click(screen.getByRole('button', { name: 'Run Publish release' }));
  return form();
}
function setVisibility(state: 'hidden' | 'visible') {
  Object.defineProperty(document, 'visibilityState', { value: state, configurable: true });
  Object.defineProperty(document, 'hidden', { value: state === 'hidden', configurable: true });
  document.dispatchEvent(new Event('visibilitychange'));
}
afterEach(() => setVisibility('visible'));

describe('1. cancel while submitting', () => {
  async function submitDeferred() {
    let reject: (error: Error) => void = () => {};
    h.overrides.run_quick_command = () => new Promise((_resolve, fail) => { reject = fail; });
    const dialog = await openForm();
    await u().type(tag(), 'v1');
    await u().type(token(), SECRET);
    await press('Enter', { ctrlKey: true });
    await waitFor(() => expect(of('run_quick_command')).toHaveLength(1));
    return { dialog, reject: (message: string) => reject(new Error(message)) };
  }

  it('the form is busy and Escape is ignored while the run is being submitted', async () => {
    const { dialog } = await submitDeferred();
    expect(dialog.getAttribute('aria-busy')).toBe('true');
    const proceeded = await press('Escape');
    expect(proceeded).toBe(false);
    expect(screen.getByRole('dialog', { name: 'Run Publish release' })).toBeTruthy();
    expect(of('hide_command_panel')).toHaveLength(0);
  });

  it('the Cancel button does nothing while submitting', async () => {
    await submitDeferred();
    await fireEvent.click(screen.getByRole('button', { name: /^Cancel/ }));
    expect(screen.getByRole('dialog', { name: 'Run Publish release' })).toBeTruthy();
  });

  it('a rejection after the ignored Escape shows the error inside the form, which stays open', async () => {
    const { reject } = await submitDeferred();
    await press('Escape');
    reject('spawn exploded');
    const dialog = screen.getByRole('dialog', { name: 'Run Publish release' });
    await waitFor(() => expect(within(dialog).getByText(/spawn exploded/)).toBeTruthy());
    expect(dialog.getAttribute('aria-busy')).not.toBe('true');
    await press('Escape');
    await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Run Publish release' })).toBeNull());
  });
});

describe('2. a prompt arriving during an inline rename', () => {
  async function promptArrives() {
    h.runs = [asking()];
    h.feed.publish('quick-command-history', h.runs);
    await screen.findByRole('region', { name: 'Backend input required' });
    await new Promise((resolve) => setTimeout(resolve, 100));
  }

  it('row rename keeps focus and its draft, is not committed, and the prompt is announced', async () => {
    await open();
    rowButton('alpha').focus();
    await press('F2');
    const box = await screen.findByRole<HTMLInputElement>('textbox', { name: /rename/i });
    await u().type(box, '!');
    await promptArrives();
    expect(document.activeElement).toBe(box);
    expect(box.value).toBe('Alpha!');
    expect(saves()).toHaveLength(0);
    expect(live()).toContain('Deploy token for staging');
  });

  it('a rename started from the More actions menu is protected the same way', async () => {
    const user = u();
    await open();
    await user.click(rowButton('alpha'));
    await user.click(screen.getByRole('button', { name: /more actions/i }));
    await user.click(within(await screen.findByRole('menu')).getByRole('menuitem', { name: /^rename/i }));
    const box = await screen.findByRole<HTMLInputElement>('textbox', { name: /rename/i });
    await user.type(box, '?');
    await promptArrives();
    expect(document.activeElement).toBe(box);
    expect(box.value).toBe('Alpha?');
    expect(saves()).toHaveLength(0);
    expect(live()).toContain('Deploy token for staging');
  });
});

describe('3. focus after a quick fix', () => {
  it('Replace with {closest} that resolves the last issue leaves focus in Commands, not on body', async () => {
    h.entries = [publishEntry({ commands: ['echo {tag}'] })];
    await open();
    await editEntry('publish');
    await setCommands('echo {tgs}');
    await u().click(saveButton());
    await screen.findByRole('alert');
    await u().click(screen.getByRole('button', { name: 'Replace with {tag}' }));
    await waitFor(() => expect(screen.queryByRole('alert')).toBeNull());
    expect(document.activeElement).toBe(commandsField());
  });
});

describe('4. secret placeholder quick fix', () => {
  it('block mode: `echo ${token}` becomes `echo ${env:GH_TOKEN}` with no doubled dollar', async () => {
    h.entries = [publishEntry({ commands: ['echo {tag}'] })];
    await open();
    await editEntry('publish');
    await setCommands('echo ${token}');
    await u().click(saveButton());
    await screen.findByRole('alert');
    await u().click(screen.getByRole('button', { name: 'Use ${env:GH_TOKEN}' }));
    expect(commandsField().value).toBe('echo ${env:GH_TOKEN}');
    expect(commandsField().value).not.toContain('$$');
  });

  describe('direct mode (arguments are not shell-expanded)', () => {
    const directEntry = () => entry('direct', 'Direct', { targetPath: 'git.exe', args: ['{tag}'], inputs: [{ kind: 'text', name: 'tag', label: 'Tag', required: false }, { kind: 'secret', name: 'token', label: 'Token', required: false, env: 'GH_TOKEN' }] });
    const argsField = () => screen.getByRole<HTMLTextAreaElement>('textbox', { name: /^Arguments/ });

    it('offers "Remove {token}" instead of "Use ${env:…}", and the issue says the secret reaches the program as GH_TOKEN', async () => {
      h.entries = [directEntry()];
      await open();
      await editEntry('direct');
      await fireEvent.input(argsField(), { target: { value: 'x-{token}' } });
      await u().click(saveButton());
      const box = await screen.findByRole('alert');
      expect(screen.queryByRole('button', { name: /^Use \$\{env:/ })).toBeNull();
      expect(box.textContent).toMatch(/GH_TOKEN/);
      expect(box.textContent).toMatch(/environment|env var/i);
      await u().click(screen.getByRole('button', { name: 'Remove {token}' }));
      expect(argsField().value).toBe('x-');
      await waitFor(() => expect(screen.queryByRole('alert')).toBeNull());
    });
  });
});

describe('5. hiding the panel clears secrets', () => {
  it('the run form clears typed secrets and the reveal state but keeps text values', async () => {
    await openForm();
    await u().type(tag(), 'keep-me');
    await u().type(token(), SECRET);
    await u().click(screen.getByRole('button', { name: 'Show GitHub token' }));
    expect(token().type).toBe('text');
    setVisibility('hidden');
    await waitFor(() => expect(token().value).toBe(''));
    expect(token().type).toBe('password');
    expect(screen.getByRole('button', { name: 'Show GitHub token' }).getAttribute('aria-pressed')).toBe('false');
    expect(tag().value).toBe('keep-me');
    expect(document.body.textContent).not.toContain(SECRET);
  });

  it('a revealed secret in the backend prompt bar is cleared and re-masked', async () => {
    h.runs = [asking()];
    await open();
    const bar = await screen.findByRole('region', { name: 'Backend input required' });
    const field = () => bar.querySelector<HTMLInputElement>('input')!;
    await u().type(field(), SECRET);
    await u().click(within(bar).getByRole('button', { name: 'Show secret input' }));
    expect(field().type).toBe('text');
    setVisibility('hidden');
    await waitFor(() => expect(field().value).toBe(''));
    expect(field().type).toBe('password');
    expect(within(bar).getByRole('button', { name: 'Show secret input' }).getAttribute('aria-pressed')).toBe('false');
  });
});

describe('6. validation summary announcing', () => {
  it('only a refused save is an assertive alert; later edits update the list without re-triggering it', async () => {
    h.entries = [publishEntry({ commands: ['echo {tag}'] })];
    await open();
    await editEntry('publish');
    await setCommands('echo {tgs}');
    expect(screen.queryByRole('alert')).toBeNull();
    await u().click(saveButton());
    const box = await screen.findByRole('alert');
    expect(box.textContent).toContain("unknown placeholder '{tgs}'");
    await setCommands('echo {tgs} {other}');
    await waitFor(() => expect(document.querySelector('[data-validation-summary]')!.textContent).toContain("'{other}'"));
    const summary = document.querySelector<HTMLElement>('[data-validation-summary]')!;
    expect(summary.getAttribute('role')).not.toBe('alert');
    expect(summary.getAttribute('aria-live')).not.toBe('assertive');
    expect(screen.queryByRole('alert')).toBeNull();
    await u().click(saveButton());
    expect(await screen.findByRole('alert')).toBeTruthy();
  });
});

describe('7. LOW findings', () => {
  it('a duplicate-env issue on a text row links to that row\'s Name field, which gets aria-invalid', async () => {
    const user = u();
    h.entries = [publishEntry({ commands: ['echo {tag}'], inputs: [
      { kind: 'secret', name: 'pw', label: 'Pw', required: false, env: 'OTHER_ENV' },
      { kind: 'text', name: 'tag', label: 'Tag', required: false }
    ] })];
    await open();
    await editEntry('publish');
    await user.clear(rowField(1, 'env var name'));
    await user.type(rowField(1, 'env var name'), 'JS_INPUT_TAG');
    await user.click(saveButton());
    const box = await screen.findByRole('alert');
    expect(box.textContent).toMatch(/duplicate env/i);
    await user.click(within(box).getAllByRole('link').find((item) => /duplicate env/i.test(item.textContent ?? ''))!);
    expect(document.activeElement).toBe(rowField(2, 'name'));
    expect(rowField(2, 'name').getAttribute('aria-invalid')).toBe('true');
  });

  it('after a rejected run focus moves to the first empty required field', async () => {
    h.overrides.run_quick_command = () => { throw new Error('nope'); };
    await openForm();
    await u().type(tag(), 'v1');
    await u().type(token(), SECRET);
    await press('Enter', { ctrlKey: true });
    await waitFor(() => expect(screen.getByRole('dialog', { name: 'Run Publish release' }).textContent).toContain('nope'));
    await waitFor(() => expect(document.activeElement).toBe(token()));
  });

  it('Cancel after opening from the header "Run selected command" button returns focus to that button', async () => {
    await open();
    await fireEvent.click(rowButton('publish'));
    const header = screen.getByRole('button', { name: 'Run selected command' });
    await u().click(header);
    await form();
    await press('Escape');
    await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Run Publish release' })).toBeNull());
    expect(document.activeElement).toBe(header);
  });

  describe('placeholder picker', () => {
    const open_ = async () => { h.entries = [publishEntry({ commands: ['echo hi'] })]; await open(); await editEntry('publish'); };

    it('the Commands textarea exposes aria-expanded false when closed and true when the picker is open', async () => {
      await open_();
      expect(commandsField().getAttribute('aria-expanded')).toBe('false');
      await u().click(commandsField());
      await u().type(commandsField(), ' {{');
      await screen.findByRole('listbox', { name: /insert input/i });
      expect(commandsField().getAttribute('aria-expanded')).toBe('true');
      await press('Escape');
      await waitFor(() => expect(commandsField().getAttribute('aria-expanded')).toBe('false'));
    });

    it('Enter during IME composition does not choose an option', async () => {
      await open_();
      await u().click(commandsField());
      await u().type(commandsField(), ' {{');
      await screen.findByRole('listbox', { name: /insert input/i });
      await fireEvent.keyDown(commandsField(), { key: 'Enter', isComposing: true });
      await fireEvent.keyDown(commandsField(), { key: 'Enter', keyCode: 229 });
      expect(commandsField().value).toBe('echo hi {');
      expect(screen.getByRole('listbox', { name: /insert input/i })).toBeTruthy();
    });

    it('choosing when a } already follows the caret leaves no stray }', async () => {
      await open_();
      await setCommands('echo hi }');
      commandsField().focus();
      commandsField().setSelectionRange(8, 8);
      await u().keyboard('{{');
      expect(commandsField().value).toBe('echo hi {}');
      const list = await screen.findByRole('listbox', { name: /insert input/i });
      await u().click(within(list).getAllByRole('option')[0]);
      expect(commandsField().value).toBe('echo hi {tag}');
    });
  });

  describe('16-input limit', () => {
    const sixteen = (): InputDef[] => Array.from({ length: 16 }, (_unused, index) => ({ kind: 'text', name: `in${index}`, label: `In ${index}`, required: false }) as InputDef);

    it('"Declare {x}" is refused with an announcement when 16 inputs already exist', async () => {
      h.entries = [entry('alpha', 'Alpha', { mode: 'commandBlock', targetPath: '', commands: ['echo {in0}'], inputs: sixteen() })];
      await open();
      await editEntry('alpha');
      await setCommands('echo {in0} {extra}');
      await u().click(saveButton());
      await screen.findByRole('alert');
      await fireEvent.click(screen.getByRole('button', { name: 'Declare {extra}' }));
      expect(inputRows()).toHaveLength(16);
      await waitFor(() => expect(live()).toMatch(/16|maximum|limit/i));
    });

    it('"Declare as an input" is refused with an announcement when 16 inputs already exist', async () => {
      h.entries = [entry('alpha', 'Alpha', { mode: 'commandBlock', targetPath: '', commands: ['echo {in0}'], inputs: sixteen() })];
      h.runs = [asking({}, 'alpha')];
      await open();
      await fireEvent.click(rowButton('alpha'));
      const bar = await screen.findByRole('region', { name: 'Backend input required' });
      await u().click(within(bar).getByRole('button', { name: 'Declare as an input' }));
      await waitFor(() => expect(live()).toMatch(/16|maximum|limit/i));
      await u().click(screen.getByRole('tab', { name: 'Edit' }));
      expect(inputRows()).toHaveLength(16);
    });
  });

  it('"Declare as an input" keeps the request\'s maxLength, even 4096', async () => {
    h.runs = [asking({ maxLength: 4096 }, 'alpha')];
    await open();
    await fireEvent.click(rowButton('alpha'));
    await u().click(within(await screen.findByRole('region', { name: 'Backend input required' })).getByRole('button', { name: 'Declare as an input' }));
    expect(rowField(1, 'max length').value).toBe('4096');
  });

  it('form fields use the input\'s maxLength, defaulting to 1024 for text and secret alike', async () => {
    h.entries = [publishEntry({ inputs: [
      { kind: 'text', name: 'tag', label: 'Release tag', required: false },
      { kind: 'secret', name: 'token', label: 'GitHub token', required: false, env: 'GH_TOKEN' },
      { kind: 'text', name: 'title', label: 'Release title', required: false, maxLength: 128 }
    ] })];
    const dialog = await openForm();
    expect(tag().getAttribute('maxlength')).toBe('1024');
    expect(token().getAttribute('maxlength')).toBe('1024');
    expect(screen.getByLabelText(/^Release title/).getAttribute('maxlength')).toBe('128');
    expect(dialog.textContent).toContain('0/1024');
    void publishInputs;
  });
});

describe('8. dirty draft and running another command with inputs', () => {
  async function dirtyThenRunPublish() {
    await open();
    await editEntry('alpha');
    await u().type(labelField(), ' edited');
    await u().click(screen.getByRole('button', { name: 'Run Publish release' }));
    return screen.findByRole('alertdialog');
  }

  it('shows the unsaved dialog instead of opening the form', async () => {
    const dialog = await dirtyThenRunPublish();
    expect(within(dialog).getAllByRole('button').map((button) => button.textContent?.trim())).toEqual(['Keep editing', 'Discard', 'Save and switch']);
    expect(screen.queryByRole('dialog', { name: 'Run Publish release' })).toBeNull();
    expect(of('run_quick_command')).toHaveLength(0);
  });

  it('Keep editing stays on the draft with no form and no save', async () => {
    const dialog = await dirtyThenRunPublish();
    await u().click(within(dialog).getByRole('button', { name: 'Keep editing' }));
    await waitFor(() => expect(screen.queryByRole('alertdialog')).toBeNull());
    expect(labelField().value).toBe('Alpha edited');
    expect(screen.queryByRole('dialog', { name: 'Run Publish release' })).toBeNull();
    expect(saves()).toHaveLength(0);
  });

  it('Discard throws the draft away and opens the form for the target command', async () => {
    const dialog = await dirtyThenRunPublish();
    await u().click(within(dialog).getByRole('button', { name: 'Discard' }));
    expect(await form()).toBeTruthy();
    expect(saves()).toHaveLength(0);
    expect(of('run_quick_command')).toHaveLength(0);
    await waitFor(() => expect(document.activeElement).toBe(tag()));
  });

  it('Save and switch saves the draft, then opens the form for the target command', async () => {
    const dialog = await dirtyThenRunPublish();
    await u().click(within(dialog).getByRole('button', { name: 'Save and switch' }));
    expect(await form()).toBeTruthy();
    expect(saves()).toHaveLength(1);
    expect(saves()[0].entries.find((item) => item.id === 'alpha')!.label).toBe('Alpha edited');
    expect(of('run_quick_command')).toHaveLength(0);
  });
});
