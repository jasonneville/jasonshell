<script lang="ts">
  import { Button, IconButton } from '../../ui';
  import type { CommandPanelController } from './commandPanelController.svelte';

  let { panel }: { panel: CommandPanelController } = $props();
  // svelte-ignore state_referenced_locally
  const { history } = panel;

  const count = $derived(Array.from(history.pendingDraft).length);
  const commandLabel = $derived(history.pendingRequest ? history.commandLabelFor(history.pendingRequest.commandId) : '');
  const canDeclare = $derived(Boolean(history.pendingRequest && panel.entries.some((entry) => entry.id === history.pendingRequest!.commandId)));

  // A new prompt takes focus unless the user is typing in the editor (or filling the run form); then it is announced.
  let lastPromptKey = '';
  $effect(() => {
    const pending = history.pendingRequest;
    const key = pending ? `${pending.runId}:${pending.requestId}` : '';
    const field = history.pendingFieldElement;
    if (key === lastPromptKey || (pending && !field)) return;
    lastPromptKey = key;
    if (!pending) return;
    const active = document.activeElement;
    // Typing elsewhere: an editor field, the run form, or an inline rename (row or narrow picker), which a blur would commit.
    const typingElsewhere = Boolean(panel.renamingId) || active instanceof HTMLElement && (
      Boolean(active.closest('.command-run-form, .command-rename'))
      || (Boolean(active.closest('#command-panel-edit')) && active.matches('input, textarea, select, [contenteditable="true"]'))
    );
    panel.announce(`Input requested by ${history.commandLabelFor(pending.commandId)}: ${pending.prompt || 'input required'}`);
    if (!typingElsewhere && field?.isConnected && !panel.navigationRequest && !panel.deletion.deleteConfirmation) field.focus();
  });
</script>

{#if history.pendingRequest}
  {@const pending = history.pendingRequest}
  <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
  <section class="command-input-panel" aria-label="Backend input required" aria-keyshortcuts="Control+Shift+I" onfocusout={history.handlePendingFocusOut}>
    <div class="command-input-meta">
      <div><p>Asked by {commandLabel} while running</p><strong>{pending.prompt || 'Input required'}</strong></div>
      <span>{pending.secret ? 'Secret' : 'Input'}</span>
    </div>
    <div class="command-input-field">
      <label class="command-input-label" for="command-input-value">{pending.secret ? 'Secret input' : 'Input'}</label>
      <div class="command-input-control">
        {#if pending.secret}
          <!-- Revealed is a separate text input, so the secret is a password field everywhere else. -->
          {#if history.pendingRevealed}
            <input id="command-input-value" bind:this={history.pendingFieldElement} type="text" value={history.pendingDraft} disabled={history.pendingBusy} maxlength={history.pendingMaxLength} autocomplete="off" spellcheck="false" aria-keyshortcuts="Control+Shift+I" aria-describedby="command-input-count" oninput={(event) => history.setPendingDraft(event.currentTarget.value)} onkeydown={history.handlePendingKeydown} />
          {:else}
            <input id="command-input-value" bind:this={history.pendingFieldElement} type="password" value={history.pendingDraft} disabled={history.pendingBusy} maxlength={history.pendingMaxLength} autocomplete="off" spellcheck="false" aria-keyshortcuts="Control+Shift+I" aria-describedby="command-input-count" oninput={(event) => history.setPendingDraft(event.currentTarget.value)} onkeydown={history.handlePendingKeydown} />
          {/if}
          <IconButton
            label="Show secret input"
            tooltip={history.pendingRevealed ? 'Hide secret input' : 'Show secret input'}
            size="sm"
            class="command-icon-button command-reveal-button"
            aria-pressed={history.pendingRevealed}
            onclick={history.togglePendingReveal}
          >{#if history.pendingRevealed}<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M2.1 1.4 1.4 2.1l2.2 2.2A8.4 8.4 0 0 0 1 8c1.3 2.9 4 4.5 7 4.5 1.2 0 2.4-.3 3.4-.8l2.5 2.5.7-.7L2.1 1.4ZM8 11a3 3 0 0 1-2.6-4.5l1 1a1.6 1.6 0 0 0 2.1 2.1l1 1A3 3 0 0 1 8 11Zm0-7.5c3 0 5.7 1.6 7 4.5a8.6 8.6 0 0 1-2 2.8l-2-2a3 3 0 0 0-3.8-3.8L5.8 3.6A7.6 7.6 0 0 1 8 3.5Z" /></svg>{:else}<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M8 3.5c3 0 5.7 1.6 7 4.5-1.3 2.9-4 4.5-7 4.5S2.3 10.9 1 8c1.3-2.9 4-4.5 7-4.5ZM8 5a3 3 0 1 0 0 6 3 3 0 0 0 0-6Zm0 1.5a1.5 1.5 0 1 1 0 3 1.5 1.5 0 0 1 0-3Z" /></svg>{/if}</IconButton>
        {:else}
          <textarea id="command-input-value" bind:this={history.pendingFieldElement} rows="3" value={history.pendingDraft} disabled={history.pendingBusy} maxlength={history.pendingMaxLength} aria-keyshortcuts="Control+Shift+I" aria-describedby="command-input-count" oninput={(event) => history.setPendingDraft(event.currentTarget.value)} onkeydown={history.handlePendingKeydown}></textarea>
        {/if}
      </div>
      <span class="command-input-count" id="command-input-count">{count}/{history.pendingMaxLength}</span>
    </div>
    <div class="command-editor-actions">
      {#if canDeclare}
        <Button size="sm" variant="ghost" class="command-input-declare" onclick={panel.inputs.declarePrompt}>Declare as an input</Button>
      {/if}
      <Button variant="primary" aria-label="Submit input" disabled={history.pendingBusy} onclick={() => void history.submitPendingInput()}>Send</Button>
      <Button aria-label="Clear draft" disabled={history.pendingBusy} onclick={history.clearPendingDraft}>Clear draft</Button>
    </div>
  </section>
{/if}
