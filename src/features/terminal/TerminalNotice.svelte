<script lang="ts">
  import type { TerminalLifecycleState } from './TerminalPaneRuntime.svelte';

  let { lifecycle, status }: { lifecycle: TerminalLifecycleState; status: string } = $props();
</script>

<div
  class="terminal-panel-status"
  class:error={lifecycle === 'failed'}
  role={lifecycle === 'failed' ? 'alert' : 'status'}
  aria-live={lifecycle === 'failed' ? 'assertive' : 'polite'}
>
  <strong>{status}</strong>
  {#if lifecycle === 'failed'}
    <span>Restart terminal or check PowerShell startup.</span>
  {/if}
</div>
