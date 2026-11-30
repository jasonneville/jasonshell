<script lang="ts">
  import type { TerminalPanelController } from './TerminalPanelController.svelte';
  import { recentTerminalCommands, recentTerminalDirectories } from './terminalHistory';
  import { cdCommandForDirectory } from './terminalInput';

  let { controller }: { controller: TerminalPanelController } = $props();

  const ui = $derived(controller.ui);
  const recentCommands = $derived(recentTerminalCommands(controller.activeRuntime?.commandState));
  const recentDirectories = $derived(recentTerminalDirectories(controller.activeRuntime?.commandState));
  let actionMenuTrigger = $state<HTMLButtonElement | null>(null);
  let recentMenuTrigger = $state<HTMLButtonElement | null>(null);

  // Escape closes only the open dropdown and hands focus back to its trigger.
  function handleMenuEscape(event: KeyboardEvent, menu: 'actions' | 'recent') {
    if (event.key !== 'Escape' || !(menu === 'actions' ? ui.actionMenuOpen : ui.recentMenuOpen)) return;
    event.preventDefault();
    event.stopPropagation();
    const trigger = menu === 'actions' ? actionMenuTrigger : recentMenuTrigger;
    if (menu === 'actions') ui.actionMenuOpen = false;
    else ui.recentMenuOpen = false;
    if (trigger?.isConnected && !trigger.disabled) trigger.focus({ preventScroll: true });
  }

  /** "Label (shortcut)" when the action has a binding, else just the label. */
  const withShortcut = (label: string, id: Parameters<TerminalPanelController['shortcutFor']>[0]) => {
    const shortcut = controller.shortcutFor(id);
    return shortcut ? `${label} (${shortcut})` : label;
  };

  const run = (id: Parameters<TerminalPanelController['runAction']>[0]) => void controller.runAction(id);
</script>

<nav class="terminal-toolbar" aria-label="Terminal actions">
  <button type="button" title="Search" aria-label="Search terminal" disabled={!controller.actionEnabled('search')} onclick={() => run('search')}>⌕</button>
  <button type="button" title={withShortcut('Split pane right', 'splitVertical')} aria-label="Split terminal pane right" onclick={() => run('splitVertical')}>Split right</button>
  <button type="button" title={withShortcut('Split pane down', 'splitHorizontal')} aria-label="Split terminal pane down" onclick={() => run('splitHorizontal')}>Split down</button>
  <button type="button" title="Rename session" aria-label="Rename terminal session" disabled={!controller.actionEnabled('renameSession')} onclick={() => run('renameSession')}>Rename</button>
  <button type="button" title="Quick Select" aria-label="Open terminal Quick Select" onclick={() => controller.commands.toggleQuickSelect()}>QS</button>
  <button bind:this={recentMenuTrigger} type="button" title="Recent commands" aria-label="Open recent terminal commands" onkeydown={(event) => handleMenuEscape(event, 'recent')} onclick={() => ui.toggleRecentMenu()}>⌘</button>
  <button type="button" title="Reveal cwd in Files" aria-label="Reveal current terminal directory in Files" disabled={!controller.actionEnabled('openCwdInFiles')} onclick={() => run('openCwdInFiles')}>Files</button>
  <button type="button" title="Open external terminal here" aria-label="Open external terminal here" disabled={!controller.actionEnabled('openExternalTerminalHere')} onclick={() => run('openExternalTerminalHere')}>Ext</button>
  <button bind:this={actionMenuTrigger} type="button" title="Terminal menu" aria-label="Open terminal actions menu" onkeydown={(event) => handleMenuEscape(event, 'actions')} onclick={() => ui.toggleActionMenu()}>⋯</button>
  {#if ui.actionMenuOpen}
    <div class="terminal-toolbar-menu" role="menu" tabindex="-1" onkeydown={(event) => handleMenuEscape(event, 'actions')} onpointerdown={(event) => event.stopPropagation()}>
      {#each controller.toolbarMenuActions as action (action.id)}
        {@const shortcut = controller.shortcutFor(action.id)}
        <button type="button" role="menuitem" class:danger={action.destructive} disabled={!controller.actionEnabled(action.id)} onclick={() => run(action.id)}>
          <span class="terminal-menu-label">{action.label}</span>
          {#if shortcut}<kbd class="terminal-menu-shortcut">{shortcut}</kbd>{/if}
        </button>
      {/each}
      <button type="button" role="menuitem" disabled={!controller.actionEnabled('openInVscode')} onclick={() => run('openInVscode')}>Open cwd in VS Code</button>
      <button type="button" role="menuitem" disabled={!controller.actionEnabled('openGitWorkbench')} onclick={() => run('openGitWorkbench')}>Run Git status</button>
    </div>
  {/if}
  {#if ui.recentMenuOpen}
    <div class="terminal-toolbar-menu terminal-recent-menu" role="menu" tabindex="-1" onkeydown={(event) => handleMenuEscape(event, 'recent')} onpointerdown={(event) => event.stopPropagation()}>
      <strong>Recent commands</strong>
      {#each recentCommands as recent (recent.id)}
        <button type="button" role="menuitem" onclick={() => void controller.commands.rerunCommand(recent.commandText)}>{recent.commandText}</button>
      {:else}
        <span>No commands yet</span>
      {/each}
      <strong>Recent dirs</strong>
      {#each recentDirectories as dir (dir)}
        <button type="button" role="menuitem" onclick={() => void controller.commands.rerunCommand(cdCommandForDirectory(dir))}>{dir}</button>
      {/each}
    </div>
  {/if}
</nav>
