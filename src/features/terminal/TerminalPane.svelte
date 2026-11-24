<script lang="ts">
  import { untrack } from 'svelte';
  import TerminalNotice from './TerminalNotice.svelte';
  import type { TerminalPanelController } from './TerminalPanelController.svelte';
  import type { TerminalPaneModel } from './terminalPaneTree';

  let { controller, pane }: { controller: TerminalPanelController; pane: TerminalPaneModel } = $props();

  const runtime = $derived(controller.registry.forPane(pane));
  const title = $derived(controller.registry.paneTitle(pane));
  const notice = $derived(controller.registry.noticeFor(pane));
  let host = $state<HTMLDivElement | null>(null);

  // The xterm view lives in `host`; the runtime attaches to it once both exist and lets go on teardown.
  $effect(() => {
    const node = host;
    const current = runtime;
    if (!node || !current) return;
    untrack(() => current.attachHost(node));
    return () => current.detachHost(node);
  });

  // Ctrl+wheel zoom must be able to cancel the scroll, which needs a non-passive listener.
  const onWheel = (event: WheelEvent) => controller.handleWheelZoom(event);
  function zoomWheel(node: HTMLElement) {
    node.addEventListener('wheel', onWheel, { capture: true, passive: false });
    return { destroy: () => node.removeEventListener('wheel', onWheel, { capture: true }) };
  }
</script>

<section class="terminal-pane" class:focused={pane.focused} data-pane-id={pane.paneId} aria-label={`Terminal pane ${title}`}>
  <div class="terminal-pane-chrome" title={title}>
    <span>{title}</span>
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
