<script lang="ts">
  import './TerminalPanelSurface.css';
  import '@xterm/xterm/css/xterm.css';
  import { onMount } from 'svelte';
  import { TerminalPanelController } from '../features/terminal/TerminalPanelController.svelte';
  import TerminalContextMenu from '../features/terminal/TerminalContextMenu.svelte';
  import TerminalNotice from '../features/terminal/TerminalNotice.svelte';
  import TerminalPaneTree from '../features/terminal/TerminalPaneTree.svelte';
  import TerminalQuickSelect from '../features/terminal/TerminalQuickSelect.svelte';
  import TerminalSearchBar from '../features/terminal/TerminalSearchBar.svelte';
  import TerminalTabs from '../features/terminal/TerminalTabs.svelte';
  import TerminalToolbar from '../features/terminal/TerminalToolbar.svelte';

  // Composition only: the controller owns the sessions, panes and actions; the views read it.
  const controller = new TerminalPanelController();
  onMount(() => controller.mount());
</script>

<div class="terminal-panel" role="dialog" aria-label="Persistent terminal">
  <header class="terminal-panel-header">
    <TerminalTabs {controller} />
    <TerminalToolbar {controller} />
  </header>
  <section class="terminal-panel-body">
    <div class="terminal-pane-tree" data-split-orientation={controller.store.splitOrientation}>
      {#if controller.store.tree}
        <TerminalPaneTree {controller} node={controller.store.tree} />
      {:else if controller.panelNotice}
        <TerminalNotice lifecycle={controller.panelNotice.lifecycle} status={controller.panelNotice.status} />
      {/if}
    </div>
    {#if controller.ui.searchOpen}
      <TerminalSearchBar {controller} />
    {/if}
    {#if controller.ui.quickSelectOpen}
      <TerminalQuickSelect {controller} />
    {/if}
    {#if controller.ui.contextMenu}
      <TerminalContextMenu {controller} x={controller.ui.contextMenu.x} y={controller.ui.contextMenu.y} />
    {/if}
  </section>
</div>
