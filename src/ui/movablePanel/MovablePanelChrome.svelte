<script lang="ts">
  import './movablePanel.css';
  import type { MovablePanelController, ResizeDir } from './MovablePanelController.svelte';

  interface Props {
    controller: MovablePanelController;
  }
  let { controller }: Props = $props();

  const DIRS: readonly ResizeDir[] = ['l', 'r', 'b', 'bl', 'br'];
</script>

<!-- Fixed over the panel window (the window is the panel): rails, readout and the live region. Only the rails take the pointer. -->
<div
  class={['movable-chrome', { moving: controller.moving, 'sym-hover': controller.symHover, 'kbd-focus': controller.kbdFocus }]}
  data-hitx={controller.hit.x ?? undefined}
  data-hitw={controller.hit.w ?? undefined}
  data-hith={controller.hit.h ?? undefined}
  style:--movable-rail-top={`${controller.railTop}px`}
>
  <!-- One line: whitespace between segments would show in the readout. -->
  <div class={['readout', { on: controller.readout.on }]} aria-hidden="true">{#each controller.readout.segments as segment (segment)}{#if segment.t === 'b'}<b>{segment.v}</b>{:else if segment.t === 'em'}<em>{segment.v}</em>{:else}{segment.v}{/if}{/each}</div>
  {#each DIRS as dir (dir)}
    <div class={['h', `h-${dir}`, { active: controller.activeRail === dir }]} data-dir={dir} aria-hidden="true" {...controller.railHandlers(dir)}></div>
  {/each}
  <div class="sr" aria-live="polite" aria-atomic="true">{controller.announcement}</div>
</div>
