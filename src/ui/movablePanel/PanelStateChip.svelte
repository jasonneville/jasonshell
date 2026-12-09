<script lang="ts">
  import './movablePanel.css';
  import type { MovablePanelController } from './MovablePanelController.svelte';

  interface Props {
    controller: MovablePanelController;
  }
  let { controller }: Props = $props();
</script>

<span class={['chip', 'state', { flash: controller.chip.flash }]}>{#if controller.chip.icon}<svg viewBox="0 0 10 10" aria-hidden="true"><path d="M1.5 1.5h5.5l1.5 1.5v5.5h-7z M3 1.5v2.5h3.5V1.5" /></svg>{/if}{controller.chip.label}</span>
