<script lang="ts">
  import TerminalPane from './TerminalPane.svelte';
  import TerminalPaneTree from './TerminalPaneTree.svelte';
  import type { TerminalPanelController } from './TerminalPanelController.svelte';
  import { paneDomKey, type TerminalPaneTreeNode } from './terminalPaneTree';

  let { controller, node }: { controller: TerminalPanelController; node: TerminalPaneTreeNode } = $props();
</script>

{#if node.kind === 'split'}
  {#key node.splitId}
    <div class="terminal-pane-split" data-split-direction={node.direction} data-split-id={node.splitId}>
      <TerminalPaneTree {controller} node={node.first} />
      <TerminalPaneTree {controller} node={node.second} />
    </div>
  {/key}
{:else}
  <!-- A restart keeps the pane id but changes the session: the key remounts the host so xterm rebinds. -->
  {#key paneDomKey(node.pane)}
    <TerminalPane {controller} pane={node.pane} />
  {/key}
{/if}
