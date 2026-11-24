<script lang="ts">
  import type { TerminalPanelController } from './TerminalPanelController.svelte';

  let { controller }: { controller: TerminalPanelController } = $props();
</script>

<div class="terminal-quick-select" role="listbox" tabindex="-1" aria-label="Quick Select targets" onpointerdown={(event) => event.stopPropagation()}>
  {#each controller.ui.quickSelectTargets as target (target.label + target.target)}
    <button type="button" aria-label={`Open Quick Select target ${target.text}`} onclick={() => void controller.commands.openQuickSelectTarget(target)}><kbd>{target.label}</kbd>{target.text}</button>
  {:else}
    <span>No targets</span>
  {/each}
</div>
