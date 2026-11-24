<script lang="ts">
  import { Button } from '../../ui';
  import type { CommandPanelController } from './commandPanelController.svelte';

  let { panel }: { panel: CommandPanelController } = $props();
  // svelte-ignore state_referenced_locally
  const { history } = panel;
</script>

{#if history.pendingRequest}
  {@const pending = history.pendingRequest}
  <section class="command-input-panel" aria-label="Backend input required">
    <div class="command-input-meta">
      <div><p>{pending.kind}</p><strong>{pending.prompt || 'Input required'}</strong></div>
      <span>{pending.secret ? 'Password' : 'Input'}</span>
    </div>
    <label class="command-input-field">
      <span>{pending.secret ? 'Secret input' : 'Input'}</span>
      {#if pending.secret}
        <input type="password" value={history.pendingDraft} disabled={history.pendingBusy} maxlength={history.pendingMaxLength} oninput={(event) => history.setPendingDraft(event.currentTarget.value)} onkeydown={history.handlePendingKeydown} />
      {:else}
        <textarea rows="3" value={history.pendingDraft} disabled={history.pendingBusy} maxlength={history.pendingMaxLength} oninput={(event) => history.setPendingDraft(event.currentTarget.value)} onkeydown={history.handlePendingKeydown}></textarea>
      {/if}
    </label>
    <div class="command-editor-actions">
      <Button variant="primary" aria-label="Submit input" disabled={history.pendingBusy} onclick={() => void history.submitPendingInput()}>Send</Button>
      <Button aria-label="Clear draft" disabled={history.pendingBusy} onclick={history.clearPendingDraft}>Clear draft</Button>
    </div>
  </section>
{/if}
