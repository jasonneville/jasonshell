<script lang="ts">
  import type { PinsController } from '../features/top-bar/topBarPins.svelte';
  import { trackRef, type TopBarRefs } from '../features/top-bar/topBarRefs';
  import MeltActionButton from './melt/MeltActionButton.svelte';

  import type { SnipController } from '../features/top-bar/topBarSnip.svelte';

  let { pins, snip, refs }: { pins: PinsController; snip: SnipController; refs: TopBarRefs } = $props();
  const drag = $derived(pins.drag);
</script>

<div class="rail-wrap">
  {#if pins.showScrollLeft}
    <MeltActionButton class="rail-scroll left" ariaLabel="Scroll pinned folders left" tooltip="Scroll pinned folders left" onClick={pins.scrollLeft}>&lsaquo;</MeltActionButton>
  {/if}
  <div
    class="stack-pins"
    class:stack-pins-hover={pins.railHover}
    role="toolbar"
    tabindex="0"
    {@attach trackRef(refs, 'pinRail')}
    aria-label="Pinned folders"
    aria-orientation="horizontal"
    ondragenter={pins.handleRailDragOver}
    ondragover={pins.handleRailDragOver}
    ondragleave={pins.handleRailDragLeave}
    ondrop={pins.handleRailDrop}
    onwheel={pins.handleWheel}
    onkeydown={pins.handleKeydown}
  >
    {#each pins.stackPins as pin, index (pin.id)}
      <MeltActionButton
        title={pin.path}
        tooltip={pin.path}
        dataPath={pin.path}
        ariaLabel={`Open pinned folder ${pin.name}`}
        ariaHaspopup="dialog"
        class={drag.id === pin.path ? 'dragging' : ''}
        style={pins.styleFor(pin)}
        onPointerDown={(event) => pins.startDrag(pin, event)}
        onPointerMove={pins.moveDrag}
        onPointerUp={pins.finishDrag}
        onPointerCancel={pins.cancelDrag}
        onLostPointerCapture={pins.handleLostCapture}
        onClick={(event) => pins.handleClick(event, pin, index)}
        onContextMenu={(event) => pins.handleContextMenu(event, pin)}
      >
        {pin.name}
      </MeltActionButton>
    {/each}
    {#if pins.railHover}
      <div class="pin-drop-overlay" aria-hidden="true">Drop to pin folder</div>
    {/if}
    {#if pins.dropStatus}
      <div class:error={pins.dropStatusKind === 'error'} class="pin-drop-status" role="status" aria-live="polite">{pins.dropStatus}</div>
    {/if}
  </div>
  {#if pins.showScrollRight}
    <MeltActionButton class="rail-scroll right" ariaLabel="Scroll pinned folders right" tooltip="Scroll pinned folders right" onClick={pins.scrollRight}>&rsaquo;</MeltActionButton>
  {/if}
  {#if snip.startError && !snip.preparing}
    <div class="pin-drop-status error snip-start-error" role="alert">{snip.startError}</div>
  {/if}
</div>
