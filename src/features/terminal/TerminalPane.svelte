<script lang="ts">
  import { untrack } from 'svelte';
  import MaterialSymbolIcon from '../../components/icons/MaterialSymbolIcon.svelte';
  import TerminalNotice from './TerminalNotice.svelte';
  import { reportTerminalError } from './terminalErrors';
  import type { TerminalPanelController } from './TerminalPanelController.svelte';
  import type { TerminalPaneModel } from './terminalPaneTree';

  let { controller, pane }: { controller: TerminalPanelController; pane: TerminalPaneModel } = $props();

  const runtime = $derived(controller.registry.forPane(pane));
  const title = $derived(controller.registry.paneTitle(pane));
  const notice = $derived(controller.registry.noticeFor(pane));
  const closeShortcut = $derived(controller.shortcutFor('closePane'));
  let host = $state<HTMLDivElement | null>(null);

  // The xterm view lives in `host`; the runtime attaches to it once both exist and lets go on teardown.
  $effect(() => {
    const node = host;
    const current = runtime;
    if (!node || !current) return;
    untrack(() => current.attachHost(node));
    return () => current.detachHost(node);
  });

  // A keyboard close removes the focused X with its pane (and the tree re-renders the survivors), so focus is
  // handed back to the active terminal once this pane is gone rather than falling to the document body.
  let refocusOnClose = false;
  $effect(() => () => {
    if (refocusOnClose) controller.focusTerminal();
  });

  /** Same work and error report as `controller.closePane`, but awaited so a close that fails or does nothing
   *  drops the pending refocus instead of leaving it to steal focus on some later unmount. */
  function closeFromButton(hadFocus: boolean) {
    const paneId = pane.paneId;
    refocusOnClose = hadFocus;
    controller.operations.closePane(paneId).then(
      () => {
        if (controller.store.panes.some((candidate) => candidate.paneId === paneId)) refocusOnClose = false;
      },
      (error) => {
        refocusOnClose = false;
        reportTerminalError('Closing the terminal pane failed', error);
      }
    );
  }

  // Ctrl+wheel zoom must be able to cancel the scroll, which needs a non-passive listener.
  const onWheel = (event: WheelEvent) => controller.handleWheelZoom(event);
  function zoomWheel(node: HTMLElement) {
    node.addEventListener('wheel', onWheel, { capture: true, passive: false });
    return { destroy: () => node.removeEventListener('wheel', onWheel, { capture: true }) };
  }
</script>

<section class="terminal-pane" class:focused={pane.focused} data-pane-id={pane.paneId} aria-label={`Terminal pane ${title}`}>
  <div class="terminal-pane-chrome">
    <span title={title}>{title}</span>
    <!-- Mouse presses keep focus in the terminal; keyboard users still reach the button with Tab. -->
    <button
      type="button"
      class="terminal-pane-close"
      aria-label={`Close terminal pane ${title}`}
      title={closeShortcut ? `Close pane (${closeShortcut})` : 'Close pane'}
      onmousedown={(event) => event.preventDefault()}
      onclick={(event) => {
        event.stopPropagation();
        closeFromButton(document.activeElement === event.currentTarget);
      }}
    ><MaterialSymbolIcon name="close" /></button>
  </div>
  <!-- svelte-ignore a11y_no_noninteractive_element_interactions: xterm owns terminal interaction semantics; these handlers only narrow selection, zoom and the context menu. -->
  <div
    bind:this={host}
    use:zoomWheel
    class="terminal-panel-output"
    role="log"
    aria-label="Terminal output"
    data-pane-id={pane.paneId}
    onmousedowncapture={(event) => controller.onPaneMouseDown(pane, event)}
    oncontextmenu={(event) => {
      controller.activatePane(pane.paneId);
      controller.openContextMenu(event);
    }}
  ></div>
  {#if notice}
    <TerminalNotice lifecycle={notice.lifecycle} status={notice.status} />
  {/if}
</section>
