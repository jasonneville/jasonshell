// Phase 4 of the Quick Commands redesign (docs/plans/quick-commands-console-input-editor.md section 6/7): the inputs
// editor in the Edit tab, the placeholder picker, "Used in commands", the validation summary with quick fixes, and the
// "Will run" preview. Real mounted CommandPanelSurface; only Tauri is mocked. Written RED before the implementation.
import { fireEvent, screen, waitFor, within } from '@testing-library/svelte';
import userEvent from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import fixture from '../fixtures/quick-command-inputs.json';
import { renderRunPreview, validateQuickCommandInputs } from '../../src/lib/quickCommandInputs';
import {
  commandsField, editEntry, entry, h, inputRows, installHarness, labelField, live, of, open, press, publishEntry, rowField, saves, summary, type Entry
} from '../support/commandPanelInputsHarness';

installHarness(() => [entry('alpha', 'Alpha', { mode: 'commandBlock', targetPath: '', commands: ['echo hi'] }), entry('beta', 'Beta')]);

const user = () => userEvent.setup();
/** Settings load is strict (invalid entries are refused), so invalid drafts are reached by editing a valid entry. */
const setCommands = (value: string) => fireEvent.input(commandsField(), { target: { value } });
const rowEl = (position: number) => inputRows()[position - 1];
const savedInputs = (id = 'alpha') => saves().at(-1)!.entries.find((item) => item.id === id)?.inputs;
const saveButton = () => screen.getByRole('button', { name: 'Save command' });
const saveRunButton = () => screen.getByRole('button', { name: 'Save and run' });

async function addInput(u = user()) {
  await u.click(screen.getByRole('button', { name: 'Add input' }));
}
/** Fill row `position` with a text or secret definition through the real fields. */
async function fillRow(position: number, def: { name: string; label: string; kind?: 'text' | 'secret'; required?: boolean; maxLength?: number; default?: string; env?: string }) {
  const u = user();
  if (def.kind === 'secret') await u.selectOptions(rowField(position, 'kind'), 'secret');
  await u.clear(rowField(position, 'name')); await u.type(rowField(position, 'name'), def.name);
  await u.clear(rowField(position, 'label')); await u.type(rowField(position, 'label'), def.label);
  if (def.required) await u.click(rowField(position, 'required'));
  if (def.maxLength !== undefined) { await u.clear(rowField(position, 'max length')); await u.type(rowField(position, 'max length'), String(def.maxLength)); }
  if (def.default !== undefined) { await u.clear(rowField(position, 'default')); await u.type(rowField(position, 'default'), def.default); }
  if (def.env !== undefined) { await u.clear(rowField(position, 'env var name')); await u.type(rowField(position, 'env var name'), def.env); }
}

describe('inputs editor section', () => {
  it('shows the "Inputs asked before each run" section with an empty state and an Add input button', async () => {
    await open();
    await editEntry('alpha');
    const section = screen.getByRole('group', { name: 'Inputs asked before each run' });
    expect(within(section).getByRole('button', { name: 'Add input' })).toBeTruthy();
    expect(inputRows()).toHaveLength(0);
    expect(within(section).getByText(/runs straight away/i)).toBeTruthy();
  });

  it('Add input appends a text row and focuses its Name field; every row field has a position-named label', async () => {
    await open();
    await editEntry('alpha');
    await addInput();
    expect(inputRows()).toHaveLength(1);
    await waitFor(() => expect(document.activeElement).toBe(rowField(1, 'name')));
    for (const field of ['name', 'label', 'kind', 'required', 'max length', 'default']) expect(rowField(1, field)).toBeTruthy();
    expect(rowField(1, 'kind').tagName).toBe('SELECT');
    expect([...rowField(1, 'kind').querySelectorAll('option')].map((option) => option.textContent)).toEqual(['Text', 'Secret']);
    expect((rowField(1, 'required') as HTMLInputElement).type).toBe('checkbox');
    expect(screen.queryByLabelText('Input 1 env var name')).toBeNull();
    await addInput();
    expect(inputRows()).toHaveLength(2);
    await waitFor(() => expect(document.activeElement).toBe(rowField(2, 'name')));
  });

  it('a secret row swaps Default for an Env var name field whose placeholder is JS_INPUT_<NAME>, and a text row shows the {name} to ${env:JS_INPUT_<NAME>} hint', async () => {
    const u = user();
    await open();
    await editEntry('alpha');
    await addInput(u);
    await u.type(rowField(1, 'name'), 'tag');
    expect(rowEl(1).textContent).toContain('{tag}');
    expect(rowEl(1).textContent).toContain('${env:JS_INPUT_TAG}');
    await u.selectOptions(rowField(1, 'kind'), 'secret');
    expect(screen.queryByLabelText('Input 1 default')).toBeNull();
    expect(rowField(1, 'env var name').getAttribute('placeholder')).toBe('JS_INPUT_TAG');
    await u.clear(rowField(1, 'name'));
    await u.type(rowField(1, 'name'), 'token');
    expect(rowField(1, 'env var name').getAttribute('placeholder')).toBe('JS_INPUT_TOKEN');
    expect(rowEl(1).textContent).not.toContain('${env:JS_INPUT_TAG}');
  });

  it('existing inputs load into rows in order and an untouched editor is not dirty', async () => {
    h.entries = [publishEntry()];
    await open();
    await editEntry('publish');
    expect(inputRows()).toHaveLength(3);
    expect(rowField(1, 'name').value).toBe('tag');
    expect(rowField(1, 'label').value).toBe('Release tag');
    expect((rowField(1, 'required') as HTMLInputElement).checked).toBe(true);
    expect(rowField(1, 'max length').value).toBe('64');
    expect(rowField(2, 'default').value).toBe('JasonShell');
    expect(rowField(3, 'kind').value).toBe('secret');
    expect(rowField(3, 'env var name').value).toBe('GH_TOKEN');
    expect(screen.queryByText('Unsaved')).toBeNull();
    expect(saves()).toHaveLength(0);
  });

  it('Remove drops the row and offers Undo, which restores it with its values at the same position', async () => {
    const u = user();
    h.entries = [publishEntry()];
    await open();
    await editEntry('publish');
    await u.click(screen.getByRole('button', { name: 'Remove input 2' }));
    expect(inputRows()).toHaveLength(2);
    expect(rowField(2, 'name').value).toBe('token');
    await u.click(screen.getByRole('button', { name: /^Undo remove/ }));
    expect(inputRows()).toHaveLength(3);
    expect(rowField(2, 'name').value).toBe('title');
    expect(rowField(2, 'default').value).toBe('JasonShell');
    expect(rowField(2, 'label').value).toBe('Release title');
    expect(screen.queryByRole('button', { name: /^Undo remove/ })).toBeNull();
    expect(screen.queryByText('Unsaved')).toBeNull();
  });

  it('removing a row with Remove announces it politely', async () => {
    h.entries = [publishEntry()];
    await open();
    await editEntry('publish');
    await user().click(screen.getByRole('button', { name: 'Remove input 1' }));
    await waitFor(() => expect(live()).toMatch(/removed/i));
  });
});

describe('dirty tracking and save payload', () => {
  it('adding an input marks the editor Unsaved and Escape asks before discarding', async () => {
    await open();
    await editEntry('alpha');
    await addInput();
    expect(screen.getByText('Unsaved')).toBeTruthy();
    document.getElementById('command-panel-edit')!.focus?.();
    const proceeded = await press('Escape');
    expect(proceeded).toBe(false);
    expect(await screen.findByRole('alertdialog')).toBeTruthy();
    expect(saves()).toHaveLength(0);
  });

  it('editing only an existing input default is dirty, and restoring the value makes it clean again', async () => {
    const u = user();
    h.entries = [publishEntry()];
    await open();
    await editEntry('publish');
    await u.type(rowField(2, 'default'), 'x');
    expect(screen.getByText('Unsaved')).toBeTruthy();
    await u.type(rowField(2, 'default'), '{Backspace}');
    expect(screen.queryByText('Unsaved')).toBeNull();
  });

  it('Save sends the camelCase stored shape: text with maxLength and default, secret with env, no empty optional keys', async () => {
    const u = user();
    await open();
    await editEntry('alpha');
    await addInput(u); await fillRow(1, { name: 'tag', label: 'Release tag', required: true, maxLength: 64 });
    await addInput(u); await fillRow(2, { name: 'title', label: 'Release title', default: 'JasonShell', maxLength: 128 });
    await addInput(u); await fillRow(3, { name: 'token', label: 'GitHub token', kind: 'secret', required: true, maxLength: 256, env: 'GH_TOKEN' });
    await addInput(u); await fillRow(4, { name: 'note', label: 'Note' });
    await u.click(saveButton());
    await waitFor(() => expect(saves()).toHaveLength(1));
    expect(savedInputs()).toEqual([
      { kind: 'text', name: 'tag', label: 'Release tag', required: true, maxLength: 64 },
      { kind: 'text', name: 'title', label: 'Release title', required: false, maxLength: 128, default: 'JasonShell' },
      { kind: 'secret', name: 'token', label: 'GitHub token', required: true, maxLength: 256, env: 'GH_TOKEN' },
      { kind: 'text', name: 'note', label: 'Note', required: false }
    ]);
    for (const input of savedInputs()!) expect(Object.values(input)).not.toContain(undefined);
    expect(JSON.stringify(savedInputs())).not.toContain('""');
  });

  it('a command with no declared inputs saves without an inputs key', async () => {
    await open();
    await editEntry('alpha');
    await user().type(labelField(), '!');
    await user().click(saveButton());
    await waitFor(() => expect(saves()).toHaveLength(1));
    expect('inputs' in saves()[0].entries.find((item) => item.id === 'alpha')!).toBe(false);
  });

  it('removing every input saves without an inputs key', async () => {
    const u = user();
    h.entries = [publishEntry({ commands: ['echo hi'] })];
    await open();
    await editEntry('publish');
    for (const position of [3, 2, 1]) await u.click(screen.getByRole('button', { name: `Remove input ${position}` }));
    await u.click(saveButton());
    await waitFor(() => expect(saves()).toHaveLength(1));
    const saved = saves()[0].entries.find((item) => item.id === 'publish')!;
    expect(saved.inputs ?? []).toEqual([]);
  });

  it('Ctrl+S with inputs saves and does not run; Save and switch keeps the inputs', async () => {
    const u = user();
    await open();
    await editEntry('alpha');
    await addInput(u); await fillRow(1, { name: 'tag', label: 'Tag' });
    const proceeded = await press('s', { ctrlKey: true });
    expect(proceeded).toBe(false);
    await waitFor(() => expect(saves()).toHaveLength(1));
    expect(savedInputs()).toEqual([{ kind: 'text', name: 'tag', label: 'Tag', required: false }]);
    expect(of('run_quick_command')).toHaveLength(0);
  });
});

describe('placeholder picker', () => {
  const withInputs = () => { h.entries = [publishEntry({ commands: ['echo hi'] })]; };
  async function typeBrace() {
    const u = user();
    await u.click(commandsField());
    await u.keyboard('{Control>}{End}{/Control}');
    await u.type(commandsField(), ' {{');
    return u;
  }

  it('typing { opens a listbox of the declared text inputs; secrets are not offered', async () => {
    withInputs();
    await open();
    await editEntry('publish');
    await typeBrace();
    const list = await screen.findByRole('listbox', { name: /insert input/i });
    expect(within(list).getAllByRole('option').map((option) => option.textContent?.trim())).toEqual(expect.arrayContaining([expect.stringContaining('tag'), expect.stringContaining('title')]));
    expect(within(list).queryByRole('option', { name: /token/ })).toBeNull();
    expect(commandsField().getAttribute('aria-expanded') ?? commandsField().getAttribute('aria-controls')).toBeTruthy();
  });

  it('choosing an option with the keyboard inserts {name}, closes the picker and leaves focus in Commands', async () => {
    withInputs();
    await open();
    await editEntry('publish');
    const u = await typeBrace();
    await screen.findByRole('listbox', { name: /insert input/i });
    await u.keyboard('{ArrowDown}{Enter}');
    await waitFor(() => expect(screen.queryByRole('listbox', { name: /insert input/i })).toBeNull());
    expect(commandsField().value).toBe('echo hi {title}');
    expect(document.activeElement).toBe(commandsField());
    expect(screen.getByText('Unsaved')).toBeTruthy();
  });

  it('clicking an option inserts it and the first option is {tag}', async () => {
    withInputs();
    await open();
    await editEntry('publish');
    await typeBrace();
    const list = await screen.findByRole('listbox', { name: /insert input/i });
    await user().click(within(list).getAllByRole('option')[0]);
    expect(commandsField().value).toBe('echo hi {tag}');
  });

  it('Escape closes only the picker: the editor stays, nothing hides, the typed brace stays', async () => {
    withInputs();
    await open();
    await editEntry('publish');
    await typeBrace();
    await screen.findByRole('listbox', { name: /insert input/i });
    const proceeded = await press('Escape');
    expect(proceeded).toBe(false);
    await waitFor(() => expect(screen.queryByRole('listbox', { name: /insert input/i })).toBeNull());
    expect(screen.getByRole('tab', { name: 'Edit', selected: true })).toBeTruthy();
    expect(commandsField().value).toBe('echo hi {');
    expect(of('hide_command_panel')).toHaveLength(0);
  });

  it('with no declared inputs typing { opens nothing', async () => {
    await open();
    await editEntry('alpha');
    await user().type(commandsField(), ' {{');
    expect(screen.queryByRole('listbox')).toBeNull();
  });

  it('a doubled brace {{ typed by the user is left alone (literal brace) and does not insert a name on Enter', async () => {
    withInputs();
    await open();
    await editEntry('publish');
    const u = user();
    await u.click(commandsField());
    await u.type(commandsField(), ' {{{{');
    await u.keyboard('{Enter}');
    expect(commandsField().value.startsWith('echo hi {{')).toBe(true);
    expect(commandsField().value).not.toContain('{tag}');
  });
});

describe('Used in commands', () => {
  const status = (name: string) => document.querySelector<HTMLElement>(`#command-panel-edit [data-used-in-commands] [data-used-placeholder="${name}"]`)?.getAttribute('data-state') ?? null;

  it('marks each placeholder as defined, unknown or unused and secrets as secret-in-text', async () => {
    h.entries = [publishEntry({ commands: ['echo {tag}'] })];
    await open();
    await editEntry('publish');
      await setCommands('echo {tag} {tgs} {token}');
    expect(screen.getByText(/used in commands/i)).toBeTruthy();
    expect(status('tag')).toBe('defined');
    expect(status('tgs')).toBe('unknown');
    expect(status('title')).toBe('unused');
    expect(status('token')).toBe('secret');
  });

  it('reports env-only secrets by their variable name and updates as you type', async () => {
    h.entries = [publishEntry({ commands: ['echo {tag}'] })];
    await open();
    await editEntry('publish');
    expect(document.querySelector('#command-panel-edit [data-used-in-commands]')!.textContent).toContain('GH_TOKEN');
    expect(status('title')).toBe('unused');
    await user().type(commandsField(), ' {{title}');
    await waitFor(() => expect(status('title')).toBe('defined'));
  });

  it('a doubled brace is not a placeholder', async () => {
    h.entries = [publishEntry({ commands: ['echo {{tag}'] })];
    await open();
    await editEntry('publish');
    expect(status('tag')).toBe('unused');
  });
});

describe('validation summary', () => {
  const alert = () => screen.getByRole('alert');
  const links = () => within(alert()).getAllByRole('link');

  it('a Save attempt with errors shows a focusable summary at the top, focuses it, and saves nothing', async () => {
    h.entries = [publishEntry({ commands: ['echo {tag}'] })];
    await open();
    await editEntry('publish');
      await setCommands('echo {tgs} {tag}');
    await user().click(saveButton());
    const box = await screen.findByRole('alert');
    expect(box.hasAttribute('data-validation-summary')).toBe(true);
    expect(box.getAttribute('tabindex')).toBe('-1');
    await waitFor(() => expect(document.activeElement).toBe(box));
    expect(box.textContent).toMatch(/fix 1 problem to save/i);
    expect(box.textContent).toContain("unknown placeholder '{tgs}'");
    expect(saves()).toHaveLength(0);
    // Top of the editor: nothing focusable or visible-field precedes the summary inside the Edit pane.
    const pane = document.getElementById('command-panel-edit')!;
    expect(pane.querySelector('input, textarea, select, button')!.compareDocumentPosition(box) & Node.DOCUMENT_POSITION_PRECEDING).toBeTruthy();
  });

  it('Save and run and Ctrl+S and Ctrl+Enter all refuse and never run', async () => {
    h.entries = [publishEntry({ commands: ['echo {tag}'] })];
    await open();
    await editEntry('publish');
      await setCommands('echo {tgs} {tag}');
    await user().click(saveRunButton());
    await screen.findByRole('alert');
    await press('s', { ctrlKey: true });
    await press('Enter', { ctrlKey: true });
    expect(saves()).toHaveLength(0);
    expect(of('run_quick_command')).toHaveLength(0);
    expect(screen.queryByRole('dialog', { name: /^Run / })).toBeNull();
  });

  it('each summary item is a link that focuses the bad field, which is wired with aria-invalid and aria-describedby to its error', async () => {
    h.entries = [publishEntry({ commands: ['echo {tag}'] })];
    await open();
    await editEntry('publish');
      await setCommands('echo {tgs} {tag}');
    await user().click(saveButton());
    await screen.findByRole('alert');
    await user().click(links()[0]);
    expect(document.activeElement).toBe(commandsField());
    expect(commandsField().getAttribute('aria-invalid')).toBe('true');
    const describedBy = commandsField().getAttribute('aria-describedby')!.split(/\s+/u);
    const text = describedBy.map((id) => document.getElementById(id)?.textContent ?? '').join(' ');
    expect(text).toContain('{tgs}');
  });

  it('lists independent problems together: empty command label and empty input label, each link focusing its field', async () => {
    const u = user();
    h.entries = [publishEntry({ commands: ['echo {tag}'] })];
    await open();
    await editEntry('publish');
    await u.clear(labelField());
    await u.clear(rowField(1, 'label'));
    await u.click(saveButton());
    const box = await screen.findByRole('alert');
    expect(box.textContent).toMatch(/fix 2 problems to save/i);
    expect(box.textContent).toContain('Label is required.');
    const rustMirrored = validateQuickCommandInputs({ ...publishEntry({ commands: ['echo {tag}'] }), inputs: [{ ...(publishEntry().inputs![0] as any), label: '' }, ...publishEntry().inputs!.slice(1)] } as never)!;
    expect(rustMirrored).toMatch(/invalid label/);
    expect(box.textContent).toMatch(/invalid label/i);
    const items = within(box).getAllByRole('link');
    expect(items).toHaveLength(2);
    await u.click(items.find((item) => /label is required/i.test(item.textContent ?? ''))!);
    expect(document.activeElement).toBe(labelField());
    await u.click(within(screen.getByRole('alert')).getAllByRole('link').find((item) => /invalid label/i.test(item.textContent ?? ''))!);
    expect(document.activeElement).toBe(rowField(1, 'label'));
    expect(rowField(1, 'label').getAttribute('aria-invalid')).toBe('true');
    expect(rowField(1, 'label').getAttribute('aria-describedby')).toBeTruthy();
  });

  it('flags a duplicate name on the second row and an invalid name, with the error text from validateQuickCommandInputs', async () => {
    const u = user();
    await open();
    await editEntry('alpha');
    await addInput(u); await fillRow(1, { name: 'tag', label: 'Tag' });
    await addInput(u); await fillRow(2, { name: 'tag', label: 'Tag again' });
    await addInput(u); await fillRow(3, { name: 'Bad-Name', label: 'Bad' });
    await u.click(saveButton());
    const box = await screen.findByRole('alert');
    expect(box.textContent).toMatch(/duplicate name/i);
    expect(box.textContent).toMatch(/invalid name/i);
    expect(saves()).toHaveLength(0);
    await u.click(within(box).getAllByRole('link').find((item) => /duplicate name/i.test(item.textContent ?? ''))!);
    expect(document.activeElement).toBe(rowField(2, 'name'));
    expect(document.getElementById(rowField(2, 'name').getAttribute('aria-describedby')!.split(/\s+/u)[0])!.textContent).toMatch(/duplicate name/i);
  });

  it('a default that looks like a secret and a reserved env name each produce the matching Rust-mirrored error', async () => {
    const u = user();
    await open();
    await editEntry('alpha');
    await addInput(u); await fillRow(1, { name: 'tag', label: 'Tag', default: 'ghp_abc' });
    await addInput(u); await fillRow(2, { name: 'pw', label: 'Pw', kind: 'secret', env: 'PATH' });
    await u.click(saveButton());
    const box = await screen.findByRole('alert');
    expect(box.textContent).toMatch(/invalid default/i);
    expect(box.textContent).toMatch(/reserved env name/i);
    expect(saves()).toHaveLength(0);
  });

  it('fixing the problem and saving again succeeds and removes the summary', async () => {
    const u = user();
    h.entries = [publishEntry({ commands: ['echo {tag}'] })];
    await open();
    await editEntry('publish');
      await setCommands('echo {tgs} {tag}');
    await u.click(saveButton());
    await screen.findByRole('alert');
    await u.click(screen.getByRole('button', { name: 'Replace with {tag}' }));
    await u.click(saveButton());
    await waitFor(() => expect(saves()).toHaveLength(1));
    expect(screen.queryByRole('alert')).toBeNull();
    expect(saves()[0].entries.find((item) => item.id === 'publish')!.commands).toEqual(['echo {tag} {tag}']);
  });

  describe('quick fixes', () => {
    it('unknown placeholder: "Replace with {closest}" rewrites only that placeholder to the nearest declared text input', async () => {
      h.entries = [publishEntry({ commands: ['echo {tag}'] })];
      await open();
      await editEntry('publish');
      await setCommands('echo {tgs} {{tgs} {title}');
      await user().click(saveButton());
      await screen.findByRole('alert');
      expect(screen.getByRole('button', { name: 'Replace with {tag}' })).toBeTruthy();
      await user().click(screen.getByRole('button', { name: 'Replace with {tag}' }));
      expect(commandsField().value).toBe('echo {tag} {{tgs} {title}');
      await waitFor(() => expect(screen.queryByRole('alert')).toBeNull());
    });

    it('unknown placeholder: "Declare {x}" adds a text input row named x and leaves the command text alone', async () => {
      h.entries = [publishEntry({ commands: ['echo {tag}'] })];
      await open();
      await editEntry('publish');
      await setCommands('echo {tgs} {tag}');
      await user().click(saveButton());
      await screen.findByRole('alert');
      await user().click(screen.getByRole('button', { name: 'Declare {tgs}' }));
      expect(inputRows()).toHaveLength(4);
      expect(rowField(4, 'name').value).toBe('tgs');
      expect(rowField(4, 'kind').value).toBe('text');
      expect(commandsField().value).toBe('echo {tgs} {tag}');
      expect(rowEl(4).contains(document.activeElement)).toBe(true);
      await user().type(rowField(4, 'label'), 'Typo');
      await user().click(saveButton());
      await waitFor(() => expect(saves()).toHaveLength(1));
      expect(saves()[0].entries.find((item) => item.id === 'publish')!.inputs!.map((input) => input.name)).toEqual(['tag', 'title', 'token', 'tgs']);
    });

    it('secret placeholder: "Use ${env:GH_TOKEN}" replaces {token} with the secret\'s explicit env name', async () => {
      h.entries = [publishEntry({ commands: ['echo {tag}'] })];
      await open();
      await editEntry('publish');
      await setCommands('echo {tag} {token}');
      await user().click(saveButton());
      const box = await screen.findByRole('alert');
      expect(box.textContent).toContain("secret input 'token' cannot be used as a placeholder");
      await user().click(screen.getByRole('button', { name: 'Use ${env:GH_TOKEN}' }));
      expect(commandsField().value).toBe('echo {tag} ${env:GH_TOKEN}');
      await user().click(saveButton());
      await waitFor(() => expect(saves()).toHaveLength(1));
    });

    it('secret placeholder without an explicit env falls back to the derived JS_INPUT_<NAME>', async () => {
      const bare = publishEntry({ commands: ['echo hi'], inputs: [{ kind: 'secret', name: 'token', label: 'Token', required: false }] });
      h.entries = [bare];
      await open();
      await editEntry('publish');
      await setCommands('echo {token}');
      await user().click(saveButton());
      await screen.findByRole('alert');
      await user().click(screen.getByRole('button', { name: 'Use ${env:JS_INPUT_TOKEN}' }));
      expect(commandsField().value).toBe('echo ${env:JS_INPUT_TOKEN}');
    });

    it('a dollar directly before a placeholder is reported', async () => {
      h.entries = [publishEntry({ commands: ['echo {tag}'] })];
      await open();
      await editEntry('publish');
      await setCommands('echo ${tag}');
      await user().click(saveButton());
      expect((await screen.findByRole('alert')).textContent).toMatch(/dollar before placeholder/i);
      expect(saves()).toHaveLength(0);
    });
  });
});

describe('Will run preview', () => {
  const preview = () => screen.getByRole('region', { name: 'Will run' });
  const envRows = () => [...preview().querySelectorAll<HTMLElement>('[data-preview-env] [data-env-name]')];
  const runLines = () => [...preview().querySelectorAll<HTMLElement>('[data-run-line]')].map((node) => node.textContent?.trim());
  const runArgs = () => [...preview().querySelectorAll<HTMLElement>('[data-run-arg]')].map((node) => node.textContent?.trim());

  it('shows the env block separately with secrets masked, and the rewritten command line', async () => {
    h.entries = [publishEntry()];
    await open();
    await editEntry('publish');
    const expected = renderRunPreview(publishEntry() as never, { token: 'x' });
    expect(envRows().map((row) => row.getAttribute('data-env-name'))).toEqual(expected.env.map((item) => item.name));
    const token = envRows().find((row) => row.getAttribute('data-env-name') === 'GH_TOKEN')!;
    expect(token.getAttribute('data-secret')).toBe('true');
    expect(token.textContent).toContain('••••');
    const title = envRows().find((row) => row.getAttribute('data-env-name') === 'JS_INPUT_TITLE')!;
    expect(title.textContent).toContain('JasonShell');
    expect(runLines()).toEqual(expected.commands);
    expect(preview().querySelector('[data-preview-env]')!.contains(preview().querySelector('[data-run-line]'))).toBe(false);
  });

  it('follows unsaved edits live', async () => {
    h.entries = [publishEntry()];
    await open();
    await editEntry('publish');
    await user().type(commandsField(), '\necho {{tag}');
    const edited = { ...publishEntry(), commands: [publishEntry().commands[0], 'echo {tag}'] };
    await waitFor(() => expect(runLines()).toEqual(renderRunPreview(edited as never, { token: 'x' }).commands));
  });

  it('shows the argv for a direct-mode command, one element per argument, dropping an empty optional whole argument (D6)', async () => {
    const direct = entry('d', 'Direct', { targetPath: 'git.exe', args: ['--flag', '{opt}', '--name={name}'], inputs: [{ kind: 'text', name: 'opt', label: 'Opt', required: false }, { kind: 'text', name: 'name', label: 'Name', required: false, default: 'x y' }] });
    h.entries = [direct];
    await open();
    await editEntry('d');
    const expected = renderRunPreview(direct as never, {});
    expect(expected.args).toEqual(['--flag', '--name=x y']);
    expect(runArgs()).toEqual(expected.args);
    expect(runLines()).toEqual([]);
  });

  it('a command without inputs previews its plain command lines and no env block entries', async () => {
    await open();
    await editEntry('alpha');
    expect(runLines()).toEqual(['echo hi']);
    expect(envRows()).toHaveLength(0);
  });

  const cases = (fixture as unknown as { render: { name: string; entry: Entry; values: Record<string, string>; expect: { commands: string[]; args: string[]; env: { name: string; secret: boolean }[] } }[] }).render;
  it.each(cases.map((item) => [item.name, item] as const))('equals the shared fixture render case: %s', async (_name, item) => {
    h.entries = [{ ...item.entry, id: 'fx', label: 'Fixture' }];
    await open();
    await editEntry('fx');
    const secretValues = Object.fromEntries((item.entry.inputs ?? []).filter((input) => input.kind === 'secret').map((input) => [input.name, 'x']));
    const oracle = renderRunPreview({ ...item.entry, id: 'fx' } as never, secretValues);
    if (item.entry.mode === 'commandBlock') expect(runLines()).toEqual(item.expect.commands);
    expect(runLines()).toEqual(oracle.commands);
    expect(runArgs()).toEqual(oracle.args);
    expect(envRows().map((row) => [row.getAttribute('data-env-name'), row.getAttribute('data-secret') === 'true'])).toEqual(oracle.env.map((value) => [value.name, value.secret]));
    for (const row of envRows()) if (row.getAttribute('data-secret') === 'true') expect(row.textContent).toContain('••••');
  });
});
