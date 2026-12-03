<script lang="ts">
  import { Button, Checkbox, IconButton, Input, Select } from '../../ui';
  import { QUICK_COMMAND_INPUTS_MAX, derivedEnvName } from '../../lib/quickCommandInputs';
  import type { CommandPanelController } from './commandPanelController.svelte';
  import type { InputDraft } from './commandEditor';
  import { EDITOR_FIELD_IDS, inputFieldId, issuesByField, placeholderUsage, type InputDraftField } from './inputsEditor';

  let { panel }: { panel: CommandPanelController } = $props();

  const kindOptions = [{ value: 'text', label: 'Text' }, { value: 'secret', label: 'Secret' }];
  const inputs = $derived(panel.editor.inputs);
  const usage = $derived(placeholderUsage(panel.editor));
  const usageWords = { defined: 'defined', unknown: 'unknown', unused: 'unused', secret: 'secret in text' } as const;
  const atMax = $derived(inputs.length >= QUICK_COMMAND_INPUTS_MAX);

  const text = (event: Event) => (event.currentTarget as HTMLInputElement).value;
  const fieldAttrs = (draft: InputDraft, field: InputDraftField) => {
    const state = panel.inputs.inputFieldIssue(draft.key, field);
    return { id: inputFieldId(draft.key, field), 'aria-invalid': state.invalid ? ('true' as const) : undefined, 'aria-describedby': state.describedBy };
  };
  const shownByField = $derived(issuesByField(panel.inputs.shownIssues));
  /** One message element per field (its id is what the field's aria-describedby names). */
  const rowIssues = (draft: InputDraft) => [...shownByField].filter(([fieldId]) => fieldId.startsWith(`command-input-${draft.key}-`));
</script>

<fieldset class="command-inputs">
  <legend>Inputs asked before each run</legend>
  {#if !inputs.length}
    <p class="command-inputs-empty">No inputs: the command runs straight away. Add one to be asked for a value (a tag, a title, a token) before each run.</p>
  {:else}
    <div class="command-inputs-rows">
      {#each inputs as draft, index (draft.key)}
        {@const position = index + 1}
        {@const envName = draft.kind === 'secret' ? draft.env.trim() || derivedEnvName(draft.name.trim() || 'name') : derivedEnvName(draft.name.trim())}
        <div class="command-input-row" data-input-row data-kind={draft.kind}>
          <div class="command-input-row-head">
            <span class="command-input-row-title" aria-hidden="true">Input {position}{draft.name.trim() ? ` · ${draft.name.trim()}` : ''}</span>
            <IconButton id={`command-input-${draft.key}-remove`} size="sm" label={`Remove input ${position}`} icon="delete" class="command-icon-button command-input-remove" onclick={() => panel.inputs.remove(draft.key)} />
          </div>
          <div class="command-input-row-fields">
            <Input size="sm" mono label="Name" aria-label={`Input ${position} name`} {...fieldAttrs(draft, 'name')} value={draft.name} maxlength={32} spellcheck="false" autocomplete="off" placeholder="tag" oninput={(event) => panel.inputs.update(draft.key, { name: text(event) })} />
            <Input size="sm" label="Label" aria-label={`Input ${position} label`} {...fieldAttrs(draft, 'label')} value={draft.label} maxlength={96} spellcheck="false" autocomplete="off" placeholder="Shown in the form" oninput={(event) => panel.inputs.update(draft.key, { label: text(event) })} />
            <Select native label="Kind" aria-label={`Input ${position} kind`} id={inputFieldId(draft.key, 'kind')} value={draft.kind} options={kindOptions} onchange={(kind) => panel.inputs.update(draft.key, { kind: kind as InputDraft['kind'] })} />
            <Checkbox class="command-input-required" aria-label={`Input ${position} required`} id={inputFieldId(draft.key, 'required')} checked={draft.required} onchange={(required) => panel.inputs.update(draft.key, { required })}>Required</Checkbox>
            <Input size="sm" label="Max length" aria-label={`Input ${position} max length`} {...fieldAttrs(draft, 'maxLength')} value={draft.maxLength} inputmode="numeric" maxlength={4} autocomplete="off" placeholder="1024" oninput={(event) => panel.inputs.update(draft.key, { maxLength: text(event) })} />
            {#if draft.kind === 'text'}
              <Input size="sm" label="Default" aria-label={`Input ${position} default`} {...fieldAttrs(draft, 'default')} value={draft.default} spellcheck="false" autocomplete="off" placeholder="Optional" oninput={(event) => panel.inputs.update(draft.key, { default: text(event) })} />
            {:else}
              <Input size="sm" mono label="Env var name" aria-label={`Input ${position} env var name`} {...fieldAttrs(draft, 'env')} value={draft.env} maxlength={64} spellcheck="false" autocomplete="off" placeholder={derivedEnvName(draft.name.trim() || 'name')} oninput={(event) => panel.inputs.update(draft.key, { env: text(event) })} />
            {/if}
          </div>
          <p class="command-input-hint">
            {#if draft.kind === 'text' && draft.name.trim()}
              <code>{`{${draft.name.trim()}}`}</code> becomes <code>{`\${env:${envName}}`}</code> in commands.
            {:else if draft.kind === 'secret'}
              Secret: delivered only as <code>{`\${env:${envName}}`}</code>, never in command text or history.
            {:else}
              Name it to use it as a placeholder.
            {/if}
          </p>
          {#each rowIssues(draft) as [fieldId, issues] (fieldId)}
            <p class="command-field-issue" id={`${fieldId}-issues`}>{issues.map((issue) => issue.message).join(' ')}</p>
          {/each}
        </div>
      {/each}
    </div>
  {/if}
  {#if panel.inputs.undo}
    {@const undo = panel.inputs.undo}
    <div class="command-inputs-undo">
      <span>Removed input {undo.draft.name.trim() || undo.index + 1}.</span>
      <Button size="sm" variant="ghost" aria-label={`Undo remove input ${undo.draft.name.trim() || undo.index + 1}`} onclick={panel.inputs.undoRemove}>Undo</Button>
    </div>
  {/if}
  <div class="command-inputs-footer">
    <Button size="sm" variant="secondary" id={EDITOR_FIELD_IDS.addInput} class="command-input-add" disabled={atMax} aria-describedby={panel.inputs.fieldIssueState(EDITOR_FIELD_IDS.addInput).describedBy} onclick={panel.inputs.add}><svg viewBox="0 0 16 16" aria-hidden="true"><path d="M7.25 3h1.5v4.25H13v1.5H8.75V13h-1.5V8.75H3v-1.5h4.25V3Z" /></svg>Add input</Button>
    {#if atMax}<span class="command-inputs-note">Up to {QUICK_COMMAND_INPUTS_MAX} inputs.</span>{/if}
  </div>
  {#if shownByField.has(EDITOR_FIELD_IDS.addInput)}
    <p class="command-field-issue" id={`${EDITOR_FIELD_IDS.addInput}-issues`}>{shownByField.get(EDITOR_FIELD_IDS.addInput)!.map((issue) => issue.message).join(' ')}</p>
  {/if}
  {#if inputs.length}
    <div class="command-inputs-usage" data-used-in-commands>
      <span class="command-inputs-usage-label">Used in commands:</span>
      {#each usage.uses as use, index (index)}
        <span class="command-usage-chip" data-used-placeholder={use.name} data-state={use.state}>{`{${use.name}}`} {usageWords[use.state]}</span>
      {:else}
        <span class="command-inputs-note">none yet</span>
      {/each}
      {#if usage.envOnly.length}
        <span class="command-inputs-usage-label">Env only:</span>
        {#each usage.envOnly as secret, index (index)}
          <span class="command-usage-chip" data-env-only={secret.name} data-state="env">{secret.name} → {secret.env}</span>
        {/each}
      {/if}
    </div>
  {/if}
</fieldset>
