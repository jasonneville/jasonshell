<script lang="ts">
  import { AssetIcon, Button, EmptyState, IconButton, Input, Select } from '../../ui';
  import { QUICK_COMMAND_MODES, type QuickCommandMode } from '../../lib/quickCommands';
  import { derivedEnvName, renderRunPreview } from '../../lib/quickCommandInputs';
  import CommandLinesField from './CommandLinesField.svelte';
  import InputsEditor from './InputsEditor.svelte';
  import RunPreview from './RunPreview.svelte';
  import ValidationSummary from './ValidationSummary.svelte';
  import { entryFromEditor } from './commandEditor';
  import { EDITOR_FIELD_IDS, issuesByField } from './inputsEditor';
  import type { CommandPanelController } from './commandPanelController.svelte';

  let { panel }: { panel: CommandPanelController } = $props();

  const modeLabels: Record<QuickCommandMode, string> = { direct: 'Program', commandBlock: 'Command block' };
  const modeOptions = QUICK_COMMAND_MODES.map((mode) => ({ value: mode, label: modeLabels[mode] }));
  const saveIconUrl = new URL('../../assets/icons/save_24dp_E3E3E3_FILL0_wght400_GRAD0_opsz24.svg', import.meta.url).href;
  const cancelIconUrl = new URL('../../assets/icons/cancel_presentation_24dp_E3E3E3_FILL0_wght400_GRAD0_opsz24.svg', import.meta.url).href;
  const busy = $derived(panel.editorSaving || Boolean(panel.history.runningId));

  const shownByField = $derived(issuesByField(panel.inputs.shownIssues));
  const field = (id: string) => ({ invalid: shownByField.has(id), describedBy: shownByField.has(id) ? `${id}-issues` : undefined });
  const labelState = $derived(field(EDITOR_FIELD_IDS.label));
  const programState = $derived(field(EDITOR_FIELD_IDS.program));
  const linesState = $derived(field(EDITOR_FIELD_IDS.lines));

  // The placeholder picker offers declared text inputs only (each name once).
  const pickerOptions = $derived([...new Map(panel.editor.inputs
    .filter((draft) => draft.kind === 'text' && /^[a-z_][a-z0-9_]*$/u.test(draft.name.trim()))
    .map((draft) => [draft.name.trim(), { name: draft.name.trim(), label: draft.label.trim() }])).values()]);

  // "Will run" follows the unsaved draft: defaults fill text values, and every secret shows as masked.
  const previewEntry = $derived(entryFromEditor(panel.editor, panel.editor.id ?? 'new'));
  const preview = $derived(renderRunPreview(previewEntry, Object.fromEntries((previewEntry.inputs ?? []).filter((input) => input.kind === 'secret').map((input) => [input.name, 'x']))));
  const askedLabel = (envName: string) => {
    const input = previewEntry.inputs?.find((item) => item.kind === 'text' && derivedEnvName(item.name) === envName);
    return input ? input.label || input.name : 'value';
  };

  const text = (event: Event) => (event.currentTarget as HTMLInputElement | HTMLTextAreaElement).value;
</script>

{#snippet issues(id: string)}
  {#if shownByField.has(id)}<p class="command-field-issue" id={`${id}-issues`}>{shownByField.get(id)!.map((issue) => issue.message).join(' ')}</p>{/if}
{/snippet}

<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<div id="command-panel-edit" class="command-pane command-edit-pane" role="tabpanel" aria-labelledby="command-tab-edit" onfocusin={panel.trackEditorFocus}>
  {#if !panel.editorOpen}
    <EmptyState class="command-list-state" title="Select a command to edit it." />
  {:else}
    <div class="command-edit-heading">
      <h2>{panel.editor.id ? panel.selectedSavedCommand?.label ?? panel.editor.label : 'New command'}</h2>
      {#if panel.editorDirty}<span class="command-dirty-chip">Unsaved</span>{/if}
    </div>
    {#if panel.inputs.shownIssues.length}
      <ValidationSummary bind:element={panel.inputs.summaryElement} alert={panel.inputs.summaryIsAlert} issues={panel.inputs.shownIssues} onfocusfield={panel.inputs.focusIssueField} onfix={panel.inputs.applyQuickFix} />
    {/if}
    {#if panel.formErrors.length}
      <ul class="command-form-errors" role="alert">{#each panel.formErrors as error (error)}<li>{error}</li>{/each}</ul>
    {/if}
    <Input label="Label" id={EDITOR_FIELD_IDS.label} bind:element={panel.labelInputElement} value={panel.editor.label} maxlength={96} spellcheck="false" placeholder="e.g. Build shell" aria-invalid={labelState.invalid ? 'true' : undefined} aria-describedby={labelState.describedBy} oninput={(event) => panel.updateEditor({ label: text(event) })} />
    {@render issues(EDITOR_FIELD_IDS.label)}
    <Select native label="Mode" value={panel.editor.mode} options={modeOptions} onchange={(mode) => panel.updateEditor({ mode: mode as QuickCommandMode })} />
    {#if panel.editor.mode === 'direct'}
      <Input label="Program" id={EDITOR_FIELD_IDS.program} value={panel.editor.targetPath} spellcheck="false" placeholder="git.exe" aria-invalid={programState.invalid ? 'true' : undefined} aria-describedby={programState.describedBy} oninput={(event) => panel.updateEditor({ targetPath: text(event) })} />
      {@render issues(EDITOR_FIELD_IDS.program)}
    {/if}
    <Input label="Working directory" value={panel.editor.cwd} spellcheck="false" placeholder="Optional absolute path" oninput={(event) => panel.updateEditor({ cwd: text(event) })} />
    <label>
      <span>Artifact location</span>
      <div class="command-artifact-input-shell">
        <Input value={panel.editor.artifactLocation} spellcheck="false" placeholder="Optional absolute Windows path" oninput={(event) => panel.updateEditor({ artifactLocation: text(event) })} />
        <IconButton label="Pick artifact folder" icon="folder" class="command-icon-button command-artifact-picker-button" disabled={panel.artifacts.pickerBusy} onclick={() => void panel.artifacts.pickLocation()} />
      </div>
    </label>
    {#if panel.editor.mode === 'direct'}
      <CommandLinesField id={EDITOR_FIELD_IDS.lines} label="Arguments (one per line)" rows={5} value={panel.editor.argsText} options={pickerOptions} invalid={linesState.invalid} describedBy={linesState.describedBy} onchange={(argsText) => panel.updateEditor({ argsText })} />
    {:else}
      <CommandLinesField id={EDITOR_FIELD_IDS.lines} label="Commands (one per line)" rows={8} value={panel.editor.commandsText} placeholder={'cd C:\\dev\\my-app\npython app.py'} options={pickerOptions} invalid={linesState.invalid} describedBy={linesState.describedBy} onchange={(commandsText) => panel.updateEditor({ commandsText })} />
    {/if}
    {@render issues(EDITOR_FIELD_IDS.lines)}
    {#if panel.editor.inputs.length}
      <p class="command-lines-hint">Type <code>{'{'}</code> to insert a text input; it reaches the command as <code>{'${env:JS_INPUT_NAME}'}</code>. <code>{'{{'}</code> is a literal brace.</p>
    {/if}
    <InputsEditor {panel} />
    <RunPreview {preview} program={panel.editor.mode === 'direct' ? panel.editor.targetPath.trim() : ''} emptyText={askedLabel} />
    <div class="command-editor-actions">
      <span class="command-editor-keys" aria-hidden="true">Ctrl+S saves · Ctrl+Enter saves and runs · Esc closes</span>
      <IconButton label="Cancel command editing" variant="secondary" class="command-editor-icon-button" disabled={busy} onclick={panel.cancelEditing}><AssetIcon class="command-cancel-icon" src={cancelIconUrl} /></IconButton>
      <Button variant="secondary" class="command-editor-icon-button" aria-label="Save command" aria-keyshortcuts="Control+S" tooltip="Save command (Ctrl+S)" disabled={busy} onclick={() => void panel.saveEntry()}><AssetIcon class="command-save-icon" src={saveIconUrl} />{panel.editorSaving ? 'Saving…' : ''}</Button>
      <Button variant="primary" class="command-save-run-button" aria-keyshortcuts="Control+Enter" tooltip="Ctrl+Enter" disabled={busy} onclick={() => void panel.saveEntry({ andRun: true })}><svg viewBox="0 0 16 16" aria-hidden="true"><path d="M4 2.5v11L13 8 4 2.5Z" /></svg>Save and run</Button>
    </div>
  {/if}
</div>
