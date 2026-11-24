<script lang="ts">
  import type { GitPanelCore } from './gitPanelCore.svelte';

  let { core }: { core: GitPanelCore } = $props();
</script>

{#if core.operationState !== 'idle'}
  <div class={['stack-git-operation-status', { 'stack-git-operation-status--error': core.operationState === 'error' }]} role={core.errorMessage ? 'alert' : 'status'} aria-live={core.errorMessage ? 'assertive' : 'polite'}>
    <div class="stack-git-operation-status__line">
      {#if core.operationState === 'active'}
        <span class="stack-git-operation-status__spinner" aria-hidden="true"></span>
      {/if}
      <strong>{core.operationLabel}</strong>
    </div>
    {#if core.operationState === 'error'}
      <div class="stack-git-operation-status__message">{core.operationErrorDetail}</div>
    {/if}
    {#if core.operationState === 'success' && core.operationRefreshWarning}
      <div class="stack-git-operation-status__message">{core.operationRefreshWarning}</div>
    {/if}
    {#if core.operationOutput}
      <details class="stack-git-operation-output">
        <summary>Command output</summary>
        <pre>{core.operationOutput}</pre>
      </details>
    {/if}
  </div>
{/if}
