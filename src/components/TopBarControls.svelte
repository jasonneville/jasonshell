<script lang="ts">
  import type { ControlOrderController } from '../features/top-bar/topBarControlOrder.svelte';
  import type { PanelsController } from '../features/top-bar/topBarPanels.svelte';
  import { trackRef, type TopBarRefs } from '../features/top-bar/topBarRefs';
  import type { SnipController } from '../features/top-bar/topBarSnip.svelte';
  import MaterialSymbolIcon from './icons/MaterialSymbolIcon.svelte';
  import MeltActionButton from './melt/MeltActionButton.svelte';
  import TopBarMicControl from './TopBarMicControl.svelte';

  import type { SpeechHotkeyActivation as Activation } from '../ipc/events.js';
  type MicHandle = { toggleSpeech(activation?: Activation): Promise<void> };

  let {
    order,
    panels,
    snip,
    refs,
    mic = $bindable(null)
  }: {
    order: ControlOrderController;
    panels: PanelsController;
    snip: SnipController;
    refs: TopBarRefs;
    mic?: MicHandle | null;
  } = $props();

  const drag = $derived(order.drag);
  const toggle = (kind: Parameters<PanelsController['toggle']>[0]) => (event: MouseEvent) =>
    void panels.toggle(kind, event.currentTarget);
</script>

<div class="top-bar-controls" {@attach trackRef(refs, 'controls')}>
  {#each order.order as id (id)}
    <!-- svelte-ignore a11y_no_static_element_interactions -->
    <div
      class:dragging={drag.id === id && drag.started}
      class="top-bar-control-item"
      data-top-bar-control={id}
      style={order.styleFor(id)}
      onpointerdown={(event) => order.start(id, event)}
      onpointermove={order.move}
      onpointerup={order.finish}
      onpointercancel={order.cancel}
      onlostpointercapture={order.handleLostCapture}
      onclickcapture={(event) => order.handleClickCapture(id, event)}
      onkeydown={(event) => order.handleKeydown(id, event)}
      ondragstart={(event) => event.preventDefault()}
    >
      {#if id === 'terminal'}
        <div class="terminal-control" {@attach trackRef(refs, 'terminal')}>
          <MeltActionButton class={`terminal-button${panels.terminalCompletionPending ? ' terminal-complete' : ''}`} ariaLabel="Open persistent terminal" ariaHaspopup="dialog" ariaExpanded={panels.terminalOpen} ariaControls="terminal-panel" tooltip="Terminal" onClick={toggle('terminal')}>
            <MaterialSymbolIcon name="terminal" />
          </MeltActionButton>
        </div>
      {:else if id === 'command'}
        <div class="command-control" {@attach trackRef(refs, 'command')}>
          <MeltActionButton class="command-button" ariaLabel="Open quick commands" ariaHaspopup="dialog" ariaExpanded={panels.commandOpen} ariaControls="command-panel" tooltip="Quick commands" onClick={toggle('command')}>
            <MaterialSymbolIcon name="code_blocks" />
          </MeltActionButton>
        </div>
      {:else if id === 'tray'}
        <div
          class="tray-control"
          {@attach trackRef(refs, 'tray')}
          onpointerenter={(event) => { panels.prewarm('tray'); panels.hoverEnterTray(event.currentTarget); }}
          onpointerleave={() => panels.hoverLeaveTray()}
        >
          <MeltActionButton class="tray-button" ariaLabel="Open notification area icons" ariaHaspopup="dialog" ariaExpanded={panels.trayOpen} ariaControls="tray-panel" tooltip="Notification area icons" onFocus={() => panels.prewarm('tray')} onClick={toggle('tray')}>
            <span class="tray-arrow" aria-hidden="true">▾</span>
          </MeltActionButton>
        </div>
      {:else if id === 'mic'}
        <TopBarMicControl bind:this={mic} />
      {:else if id === 'processes'}
        <div class="processes-control" {@attach trackRef(refs, 'processes')}>
          <MeltActionButton
            class="process-manager-button"
            ariaLabel="Open process manager"
            tooltip="Process Manager"
            onPointerDown={(event) => panels.handleProcessManagerPointerDown(event, () => order.drag.started)}
            onPointerUp={panels.handleProcessManagerPointerUp}
            onPointerCancel={() => panels.cancelProcessManagerPress()}
            onClick={panels.handleProcessManagerClick}
          >
            <MaterialSymbolIcon name="monitor_heart" />
          </MeltActionButton>
        </div>
      {:else if id === 'sound'}
        <div class="sound-control" {@attach trackRef(refs, 'sound')}>
          <MeltActionButton class="sound-button" ariaLabel="Open sound controls" ariaHaspopup="dialog" ariaExpanded={panels.audioOpen} ariaControls="audio-panel" tooltip="Sound controls" onPointerEnter={() => panels.prewarm('audio')} onFocus={() => panels.prewarm('audio')} onClick={toggle('audio')}>
            <MaterialSymbolIcon name="speaker" />
          </MeltActionButton>
        </div>
      {:else if id === 'snip'}
        <MeltActionButton class="sound-button snip-button" ariaLabel="Capture screen region" tooltip="Capture screen region" disabled={snip.startPending} onClick={(event) => {
          if (!order.isClickSuppressed('snip', event)) void snip.requestSnip();
        }}>
          <MaterialSymbolIcon name="crop" />
        </MeltActionButton>
      {/if}
    </div>
  {/each}
</div>
