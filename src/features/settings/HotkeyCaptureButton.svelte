<script lang="ts">
  import type { HotkeyCaptureTarget, HotkeyController } from './hotkeyController.svelte';

  interface Props {
    hotkeys: HotkeyController;
    target: HotkeyCaptureTarget;
    label: string;
    binding: string;
    describedBy: string;
    disabled: boolean;
    flagged: boolean;
    element?: HTMLButtonElement | null;
  }
  let { hotkeys, target, label, binding, describedBy, disabled, flagged, element = $bindable() }: Props = $props();
</script>

<button
  bind:this={element}
  type="button"
  class="hotkey-capture custom-hotkey-capture"
  data-hotkey-target={target}
  data-flagged={flagged ? '' : undefined}
  aria-label={label}
  aria-describedby={describedBy}
  aria-pressed={hotkeys.captureAction === target}
  disabled={disabled || !hotkeys.listenerReady}
  onclick={() => void hotkeys.startCapture(target)}
  onblur={hotkeys.stopCapture}
  onkeydown={hotkeys.captureBinding}
>
  {#if binding}<kbd>{binding}</kbd>{:else}<span class="unset">Not set</span>{/if}
</button>

<style>
  .custom-hotkey-capture { font: var(--js-type-caption); min-width: 0; width: 100%; }
  .custom-hotkey-capture[aria-pressed='true'] { background: var(--js-fill-selected); border-color: var(--js-stroke-accent); }
  .custom-hotkey-capture[data-flagged] { border-color: var(--js-stroke-danger); }
  .unset { color: var(--js-fg-muted); }
</style>
