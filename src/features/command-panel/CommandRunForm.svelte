<script lang="ts">
  import { Button, IconButton, InlineStatus, Input } from '../../ui';
  import { derivedEnvName, renderRunPreview } from '../../lib/quickCommandInputs';
  import RunPreview from './RunPreview.svelte';
  import type { CommandPanelController } from './commandPanelController.svelte';
  import { inputMaxLength, runFormFieldId } from './commandRunFormController.svelte';

  let { panel }: { panel: CommandPanelController } = $props();
  // svelte-ignore state_referenced_locally
  const { runForm } = panel;

  const entry = $derived(runForm.current!.entry);
  const inputs = $derived(entry.inputs ?? []);
  // Secret values only decide whether their variable is listed; the preview never carries them.
  const preview = $derived(renderRunPreview(entry, runForm.values));
  const program = $derived(entry.mode === 'direct' ? entry.targetPath : '');
  const emptyText = (envName: string) => (inputs.find((input) => derivedEnvName(input.name) === envName)?.label ?? 'value') + ', empty';
</script>

<!-- Modal over Output: focus is trapped here until Run or Cancel; Esc cancels and Ctrl+Enter runs. -->
<div class="command-run-form-layer">
  <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
  <div
    bind:this={runForm.dialogElement}
    class="command-run-form"
    role="dialog"
    aria-modal="true"
    aria-labelledby="command-run-form-title"
    aria-describedby="command-run-form-note"
    aria-busy={runForm.submitting ? 'true' : undefined}
    tabindex="-1"
    onkeydown={runForm.handleKeydown}
  >
    <h3 id="command-run-form-title" class="command-run-form-title"><svg viewBox="0 0 16 16" aria-hidden="true"><path d="M4 2.5v11L13 8 4 2.5Z" /></svg>Run {entry.label}</h3>
    {#if runForm.submitError}
      <InlineStatus tone="error">Could not start the run: {runForm.submitError}</InlineStatus>
    {/if}
    <div class="command-run-form-fields">
      {#each inputs as input (input.name)}
        {@const id = runFormFieldId(input.name)}
        {@const error = runForm.errors[input.name]}
        {@const secret = input.kind === 'secret'}
        {@const shown = secret && runForm.revealed.has(input.name)}
        <div class="command-run-field" data-kind={input.kind}>
          <label for={id}>{input.label}{#if input.required}<span class="command-run-required" aria-hidden="true"> *</span>{/if}</label>
          <div class="command-run-field-control">
            <Input
              {id}
              type={secret && !shown ? 'password' : 'text'}
              value={runForm.values[input.name] ?? ''}
              maxlength={inputMaxLength(input)}
              autocomplete="off"
              spellcheck="false"
              data-input-name={input.name}
              aria-required={input.required ? 'true' : undefined}
              aria-invalid={error ? 'true' : undefined}
              aria-describedby={[error ? `${id}-error` : '', `${id}-count`].filter(Boolean).join(' ')}
              oninput={(event) => runForm.setValue(input, event.currentTarget.value)}
            />
            {#if secret}
              <IconButton
                label={`Show ${input.label}`}
                tooltip={shown ? `Hide ${input.label}` : `Show ${input.label}`}
                size="sm"
                class="command-icon-button command-reveal-button"
                aria-pressed={shown}
                onclick={() => runForm.toggleReveal(input.name)}
              >{#if shown}<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M2.1 1.4 1.4 2.1l2.2 2.2A8.4 8.4 0 0 0 1 8c1.3 2.9 4 4.5 7 4.5 1.2 0 2.4-.3 3.4-.8l2.5 2.5.7-.7L2.1 1.4ZM8 11a3 3 0 0 1-2.6-4.5l1 1a1.6 1.6 0 0 0 2.1 2.1l1 1A3 3 0 0 1 8 11Zm0-7.5c3 0 5.7 1.6 7 4.5a8.6 8.6 0 0 1-2 2.8l-2-2a3 3 0 0 0-3.8-3.8L5.8 3.6A7.6 7.6 0 0 1 8 3.5Z" /></svg>{:else}<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M8 3.5c3 0 5.7 1.6 7 4.5-1.3 2.9-4 4.5-7 4.5S2.3 10.9 1 8c1.3-2.9 4-4.5 7-4.5ZM8 5a3 3 0 1 0 0 6 3 3 0 0 0 0-6Zm0 1.5a1.5 1.5 0 1 1 0 3 1.5 1.5 0 0 1 0-3Z" /></svg>{/if}</IconButton>
            {/if}
          </div>
          <div class="command-run-field-meta">
            {#if error}<p class="command-field-issue" id={`${id}-error`}>{error}</p>{/if}
            <span class="command-run-count" id={`${id}-count`}>{runForm.counter(input)}</span>
          </div>
        </div>
      {/each}
    </div>
    <RunPreview {preview} {program} {emptyText} />
    <div class="command-run-form-footer">
      <p id="command-run-form-note" class="command-run-form-note">Values reach the process as environment variables. Secrets are for this run only and never saved.</p>
      <div class="command-run-form-actions">
        <Button size="sm" variant="secondary" aria-keyshortcuts="Escape" aria-disabled={runForm.submitting ? 'true' : undefined} onclick={runForm.cancel}>Cancel<kbd aria-hidden="true">Esc</kbd></Button>
        <Button size="sm" variant="primary" class="command-run-form-submit" aria-keyshortcuts="Control+Enter" busy={runForm.submitting} onclick={() => void runForm.submit()}><svg viewBox="0 0 16 16" aria-hidden="true"><path d="M4 2.5v11L13 8 4 2.5Z" /></svg>Run<kbd aria-hidden="true">Ctrl+Enter</kbd></Button>
      </div>
    </div>
  </div>
</div>
