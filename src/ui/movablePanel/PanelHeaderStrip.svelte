<script lang="ts">
  import './movablePanel.css';
  import type { MovablePanelController } from './MovablePanelController.svelte';
  import PanelGrabDots from './PanelGrabDots.svelte';
  import PanelStateChip from './PanelStateChip.svelte';

  interface Props {
    controller: MovablePanelController;
    title: string;
    closeLabel?: string;
    onclose?: () => void;
  }
  let { controller, title, closeLabel = 'Close panel', onclose }: Props = $props();
</script>

<!-- Header for a panel that has none of its own: the whole strip is the move handle. -->
<header class="ph ph-strip" {@attach controller.handle}>
  <PanelGrabDots />
  <span class="pt">{title}</span>
  <span class="sp"></span>
  <PanelStateChip {controller} />
  {#if onclose}
    <button type="button" class="ib close" aria-label={closeLabel} title={closeLabel} onclick={() => onclose?.()}>
      <svg viewBox="0 0 12 12" aria-hidden="true"><path d="M3 3l6 6M9 3l-6 6" /></svg>
    </button>
  {/if}
</header>
