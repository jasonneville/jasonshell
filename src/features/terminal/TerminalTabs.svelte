<script lang="ts">
  import MaterialSymbolIcon from '../../components/icons/MaterialSymbolIcon.svelte';
  import type { StackTerminalSession } from '../../lib/persistentTerminal';
  import IconButton from '../../ui/IconButton.svelte';
  import TerminalHeaderIcon from './TerminalHeaderIcon.svelte';
  import TerminalHeaderMenu from './TerminalHeaderMenu.svelte';
  import { headerTriggerKeydown } from './terminalHeaderMenus';
  import type { TerminalActionId } from './terminalActions';
  import type { TerminalPanelController } from './TerminalPanelController.svelte';

  let { controller }: { controller: TerminalPanelController } = $props();

  const ui = $derived(controller.ui);
  let sessionTrigger = $state<HTMLButtonElement | null>(null);
  let splitTrigger = $state<HTMLButtonElement | null>(null);
  // A pane can briefly run before the backend lists its session as a tab; name it, not "No session".
  const emptyTitle = $derived.by(() => {
    const runtime = controller.activeRuntime;
    if (runtime) return controller.displayTitle(runtime.session) || 'Terminal';
    if (controller.panelNotice?.lifecycle === 'failed') return 'Terminal failed';
    return controller.panelNotice ? 'Terminal stopped' : 'No session';
  });

  /** Closes the menu, runs the choice, and hands focus to the terminal it acted on. */
  function choose(run: () => unknown) {
    ui.closeHeaderMenu();
    void run();
    controller.focusTerminal();
  }
  const run = (id: TerminalActionId) => choose(() => controller.runAction(id));

  // Shift+F10 / the menu key on a tab opens that session's menu with focus on its first item.
  function onTabKeydown(event: KeyboardEvent, session: StackTerminalSession) {
    if (!(event.key === 'ContextMenu' || (event.key === 'F10' && event.shiftKey))) return;
    event.preventDefault();
    if (session.sessionId !== controller.store.activeTabSessionId) controller.activateTab(session);
    ui.openHeaderMenu('session', true);
  }

  function onTabContextMenu(event: MouseEvent, session: StackTerminalSession) {
    event.preventDefault();
    if (session.sessionId !== controller.store.activeTabSessionId) controller.activateTab(session);
    if (ui.headerMenu !== 'session') ui.openHeaderMenu('session');
  }
</script>

{#snippet item(label: string, onclick: () => void, options: { disabled?: boolean; danger?: boolean; shortcut?: string } = {})}
  <button type="button" role="menuitem" class={[options.danger && 'danger']} disabled={options.disabled} {onclick}>
    <span class="terminal-menu-label">{label}</span>
    {#if options.shortcut}<kbd class="terminal-menu-shortcut">{options.shortcut}</kbd>{/if}
  </button>
{/snippet}

{#snippet sessionOptions(title: string, sessionId: string | null)}
  <button
    bind:this={sessionTrigger}
    type="button"
    class="terminal-tab-caret terminal-menu-trigger"
    aria-label={`Session options for ${title}`}
    aria-haspopup="menu"
    aria-expanded={ui.headerMenu === 'session'}
    title="Session options"
    onclick={() => ui.toggleHeaderMenu('session')}
    onkeydown={(event) => headerTriggerKeydown(event, ui, 'session')}
    oncontextmenu={(event) => event.preventDefault()}
  ><TerminalHeaderIcon name="expand_more" small /></button>
  {#if ui.headerMenu === 'session'}
    <TerminalHeaderMenu {ui} menu="session" trigger={sessionTrigger} label={`Session · ${title}`}>
      <strong class="terminal-menu-heading">Session · {title}</strong>
      {@render item('Rename session', () => run('renameSession'), { disabled: !controller.actionEnabled('renameSession') })}
      {@render item('Restart terminal', () => run('restartTerminal'), { danger: true, disabled: !controller.actionEnabled('restartTerminal') })}
      {@render item('Stop terminal', () => run('stopTerminal'), { danger: true, disabled: !controller.actionEnabled('stopTerminal') })}
      <div class="terminal-menu-separator" role="separator"></div>
      {@render item('Close tab', () => choose(() => sessionId && controller.closeTabInBackground(sessionId)), { disabled: !sessionId })}
    </TerminalHeaderMenu>
  {/if}
{/snippet}

<div class="terminal-session-tabs" role="tablist" aria-label="Terminal sessions">
  {#each controller.store.visibleTabs as terminalSession, index (terminalSession.sessionId)}
    {@const displayTitle = controller.displayTitle(terminalSession) || `Session ${index + 1}`}
    {@const active = terminalSession.sessionId === controller.store.activeTabSessionId}
    <div class="terminal-tab-shell" class:active role="presentation">
      <button
        type="button"
        class="terminal-tab-button"
        role="tab"
        aria-selected={active}
        aria-label={`Switch to terminal session ${displayTitle}`}
        onclick={() => controller.activateTab(terminalSession)}
        onkeydown={(event) => onTabKeydown(event, terminalSession)}
        oncontextmenu={(event) => onTabContextMenu(event, terminalSession)}
        title={displayTitle}
      >
        <span>{displayTitle}</span>
      </button>
      {#if active}{@render sessionOptions(displayTitle, terminalSession.sessionId)}{/if}
      <small class="terminal-tab-status" aria-hidden="true">{terminalSession.running ? '●' : '○'}</small>
      <button
        type="button"
        class="terminal-tab-close"
        aria-label={`Close terminal session ${displayTitle}`}
        title="Close terminal tab"
        onclick={(event) => {
          event.stopPropagation();
          controller.closeTabInBackground(terminalSession.sessionId);
        }}
      ><MaterialSymbolIcon name="close" /></button>
    </div>
  {:else}
    <!-- No tab (stopped, failed or not started): keep the session menu so Restart stays one step away. -->
    <div class="terminal-tab-shell terminal-tab-shell--empty" role="presentation">
      <span class="terminal-tab-placeholder">{emptyTitle}</span>
      {@render sessionOptions(emptyTitle, null)}
    </div>
  {/each}
  <div class="terminal-new-split" role="presentation">
    <IconButton
      class="terminal-tab-new"
      label="New terminal tab"
      disabled={!controller.actionEnabled('newSession')}
      onclick={() => void controller.runAction('newSession')}
    ><TerminalHeaderIcon name="add" /></IconButton>
    <IconButton
      bind:element={splitTrigger}
      class="terminal-split-caret terminal-menu-trigger"
      label="New tab or split"
      aria-haspopup="menu"
      aria-expanded={ui.headerMenu === 'split'}
      onclick={() => ui.toggleHeaderMenu('split')}
      onkeydown={(event) => headerTriggerKeydown(event, ui, 'split')}
    ><TerminalHeaderIcon name="expand_more" small /></IconButton>
    {#if ui.headerMenu === 'split'}
      <TerminalHeaderMenu {ui} menu="split" trigger={splitTrigger} label="New tab or split">
        {@render item('New tab', () => run('newSession'), { disabled: !controller.actionEnabled('newSession') })}
        <div class="terminal-menu-separator" role="separator"></div>
        {@render item('Split pane right', () => run('splitVertical'), { shortcut: controller.shortcutFor('splitVertical') })}
        {@render item('Split pane down', () => run('splitHorizontal'), { shortcut: controller.shortcutFor('splitHorizontal') })}
        {@render item('Close pane', () => run('closePane'), { danger: true, disabled: !controller.actionEnabled('closePane'), shortcut: controller.shortcutFor('closePane') })}
      </TerminalHeaderMenu>
    {/if}
  </div>
</div>
