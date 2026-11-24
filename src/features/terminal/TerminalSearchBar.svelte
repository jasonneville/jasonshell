<script lang="ts">
  import TerminalSearchCloseButton from '../../components/TerminalSearchCloseButton.svelte';
  import type { TerminalPanelController } from './TerminalPanelController.svelte';

  let { controller }: { controller: TerminalPanelController } = $props();

  const ui = $derived(controller.ui);
  let input = $state<HTMLInputElement | null>(null);

  // Mounting, and every later "open search" request (Ctrl+F while open), moves focus to the input.
  $effect(() => {
    void ui.searchFocusRequest;
    input?.focus();
  });
</script>

<form
  class="terminal-search"
  onpointerdown={(event) => event.stopPropagation()}
  onsubmit={(event) => {
    event.preventDefault();
    controller.searchNext();
  }}
>
  <input bind:this={input} class="terminal-search-input" bind:value={controller.ui.searchQuery} placeholder="Search" aria-label="Search terminal" />
  <button type="submit" aria-label="Find next terminal search match">Next</button>
  <button type="button" aria-label="Find previous terminal search match" onclick={() => controller.searchPrevious()}>Prev</button>
  <TerminalSearchCloseButton onClose={() => controller.closeSearch()} />
</form>
