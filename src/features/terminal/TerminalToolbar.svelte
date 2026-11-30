<script lang="ts">
  import MaterialSymbolIcon from '../../components/icons/MaterialSymbolIcon.svelte';
  import Button from '../../ui/Button.svelte';
  import IconButton from '../../ui/IconButton.svelte';
  import TerminalHeaderIcon from './TerminalHeaderIcon.svelte';
  import TerminalHeaderMenu from './TerminalHeaderMenu.svelte';
  import { headerTriggerKeydown } from './terminalHeaderMenus';
  import type { TerminalActionId } from './terminalActions';
  import type { TerminalPanelController } from './TerminalPanelController.svelte';
  import { recentTerminalCommands, recentTerminalDirectories } from './terminalHistory';
  import { cdCommandForDirectory } from './terminalInput';

  let { controller }: { controller: TerminalPanelController } = $props();

  const ui = $derived(controller.ui);
  const recentCommands = $derived(recentTerminalCommands(controller.activeRuntime?.commandState));
  const recentDirectories = $derived(recentTerminalDirectories(controller.activeRuntime?.commandState));
  const searchShortcut = $derived(controller.shortcutFor('search'));
  let recentTrigger = $state<HTMLButtonElement | null>(null);
  let cwdTrigger = $state<HTMLButtonElement | null>(null);

  /** Closes the menu, runs the choice, and hands focus to the terminal it acted on. */
  function choose(action: () => unknown) {
    ui.closeHeaderMenu();
    void action();
    controller.focusTerminal();
  }
  const run = (id: TerminalActionId) => choose(() => controller.runAction(id));
  const rerun = (command: string | undefined) => choose(() => controller.commands.rerunCommand(command));
</script>

{#snippet item(label: string, id: TerminalActionId)}
  <button type="button" role="menuitem" disabled={!controller.actionEnabled(id)} onclick={() => run(id)}>
    <span class="terminal-menu-label">{label}</span>
  </button>
{/snippet}

<nav class="terminal-toolbar" aria-label="Terminal actions">
  <IconButton
    icon="search"
    label="Search terminal"
    tooltip=""
    title={searchShortcut ? `Search (${searchShortcut})` : 'Search'}
    disabled={!controller.actionEnabled('search')}
    onclick={() => void controller.runAction('search')}
  />
  <IconButton label="Open terminal Quick Select" tooltip="Quick Select" onclick={() => controller.commands.toggleQuickSelect()}>
    <TerminalHeaderIcon name="ads_click" />
  </IconButton>
  <IconButton
    bind:element={recentTrigger}
    label="Open recent terminal commands"
    aria-haspopup="menu"
    aria-expanded={ui.headerMenu === 'recent'}
    onclick={() => ui.toggleHeaderMenu('recent')}
    onkeydown={(event) => headerTriggerKeydown(event, ui, 'recent')}
  ><TerminalHeaderIcon name="history" /></IconButton>
  {#if ui.headerMenu === 'recent'}
    <TerminalHeaderMenu {ui} menu="recent" trigger={recentTrigger} label="Recent commands" align="end" class="terminal-recent-menu">
      <strong>Recent commands</strong>
      {#each recentCommands as recent (recent.id)}
        <button type="button" role="menuitem" onclick={() => rerun(recent.commandText)}>{recent.commandText}</button>
      {:else}
        <span>No commands yet</span>
      {/each}
      <strong>Recent dirs</strong>
      {#each recentDirectories as dir (dir)}
        <button type="button" role="menuitem" onclick={() => rerun(cdCommandForDirectory(dir))}>{dir}</button>
      {/each}
    </TerminalHeaderMenu>
  {/if}
  <Button
    bind:element={cwdTrigger}
    variant="ghost"
    class="terminal-open-cwd"
    aria-label="Open current directory in"
    aria-haspopup="menu"
    aria-expanded={ui.headerMenu === 'cwd'}
    onclick={() => ui.toggleHeaderMenu('cwd')}
    onkeydown={(event) => headerTriggerKeydown(event, ui, 'cwd')}
  >
    <MaterialSymbolIcon name="folder" />
    <span class="terminal-open-cwd-label">Open cwd in</span>
    <TerminalHeaderIcon name="expand_more" small />
  </Button>
  {#if ui.headerMenu === 'cwd'}
    <TerminalHeaderMenu {ui} menu="cwd" trigger={cwdTrigger} label="Open current directory in" align="end">
      <strong class="terminal-menu-heading" title={controller.activeCwd || undefined}>{controller.activeCwd || 'No current directory'}</strong>
      {@render item('Files', 'openCwdInFiles')}
      {@render item('External terminal', 'openExternalTerminalHere')}
      {@render item('VS Code', 'openInVscode')}
      {@render item('Git workbench', 'openGitWorkbench')}
    </TerminalHeaderMenu>
  {/if}
</nav>
