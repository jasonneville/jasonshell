<script lang="ts">
  import MaterialSymbolIcon from '../../components/icons/MaterialSymbolIcon.svelte';
  import type { TerminalPanelController } from './TerminalPanelController.svelte';

  let { controller }: { controller: TerminalPanelController } = $props();
</script>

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
        title={displayTitle}
      >
        <span>{displayTitle}</span>
      </button>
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
  {/each}
  <button
    type="button"
    class="terminal-tab-new"
    title="New terminal tab"
    aria-label="New terminal tab"
    disabled={!controller.actionEnabled('newSession')}
    onclick={() => void controller.runAction('newSession')}
  >＋</button>
</div>
