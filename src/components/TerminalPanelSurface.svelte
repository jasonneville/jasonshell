<script lang="ts">
  import './TerminalPanelSurface.css';
  import '@xterm/xterm/css/xterm.css';
  import { onMount } from 'svelte';
  import { TerminalPanelController } from '../features/terminal/TerminalPanelController.svelte';
  import TerminalAutocomplete from '../features/terminal/TerminalAutocomplete.svelte';
  import TerminalContextMenu from '../features/terminal/TerminalContextMenu.svelte';
  import TerminalNotice from '../features/terminal/TerminalNotice.svelte';
  import TerminalPaneTree from '../features/terminal/TerminalPaneTree.svelte';
  import TerminalQuickSelect from '../features/terminal/TerminalQuickSelect.svelte';
  import TerminalSearchBar from '../features/terminal/TerminalSearchBar.svelte';
  import TerminalTabs from '../features/terminal/TerminalTabs.svelte';
  import TerminalToolbar from '../features/terminal/TerminalToolbar.svelte';
  import IconButton from '../ui/IconButton.svelte';

  // Composition only: the controller owns the sessions, panes and actions; the views read it.
  const controller = new TerminalPanelController();
  onMount(() => controller.mount());

  // Attached rather than an oncontextmenu attribute: the header is a landmark, not an interactive element.
  function suppressNativeMenu(header: HTMLElement) {
    const prevent = (event: Event) => event.preventDefault();
    header.addEventListener('contextmenu', prevent);
    return () => header.removeEventListener('contextmenu', prevent);
  }
</script>

<div class="terminal-panel" role="dialog" aria-label="Persistent terminal">
  <!-- No native WebView menu anywhere in the header: tabs open the session menu, everything else has none. -->
  <header class="terminal-panel-header" {@attach suppressNativeMenu}>
    <TerminalTabs {controller} />
    <TerminalToolbar {controller} />
    <span class="terminal-panel-header-divider" aria-hidden="true"></span>
    <IconButton label="Close terminal" icon="close" class="terminal-panel-close-button" onclick={() => controller.hidePanel()} />
  </header>
  <section class="terminal-panel-body">
    <div class="terminal-pane-tree" data-split-orientation={controller.store.splitOrientation}>
      {#if controller.store.tree}
        <TerminalPaneTree {controller} node={controller.store.tree} />
      {:else if controller.panelNotice}
        <TerminalNotice lifecycle={controller.panelNotice.lifecycle} status={controller.panelNotice.status} />
      {/if}
    </div>
    <TerminalAutocomplete {controller} />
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
