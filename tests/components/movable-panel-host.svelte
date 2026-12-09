<script lang="ts">
  // Test host: wires a MovablePanelController the way every surface must (root attachment on the panel, handle on the
  // header, grab dots + chip in the header, chrome as a SIBLING of the root) around the controls the gestures must respect.
  import MovablePanelChrome from '../../src/ui/movablePanel/MovablePanelChrome.svelte';
  import PanelGrabDots from '../../src/ui/movablePanel/PanelGrabDots.svelte';
  import PanelStateChip from '../../src/ui/movablePanel/PanelStateChip.svelte';
  let { controller, onclose = () => {}, ontab = () => {}, onclick = () => {} }: { controller: any; onclose?: () => void; ontab?: () => void; onclick?: () => void } = $props();
</script>

<div class="host-panel" data-testid="panel" role="dialog" aria-label="Host panel" {@attach controller.root}>
  <header class="host-header" data-testid="header" {@attach controller.handle} {onclick}>
    <PanelGrabDots />
    <span data-testid="title">Host</span>
    <div role="tablist" aria-label="Tabs">
      <button type="button" role="tab" aria-selected="true" onclick={ontab}>General</button>
      <span role="tab" tabindex="0" aria-selected="false" data-testid="span-tab">Advanced</span>
    </div>
    <span data-testid="no-drag" data-no-drag>no drag zone</span>
    <span role="slider" tabindex="0" aria-valuenow="1" data-testid="slider">slider</span>
    <PanelStateChip {controller} />
    <button type="button" aria-label="Close panel" onclick={onclose}>x</button>
  </header>
  <main>
    <input aria-label="Name" />
    <textarea aria-label="Notes"></textarea>
    <div contenteditable="true" data-testid="editable">edit</div>
    <div class="xterm"><textarea aria-label="Terminal input"></textarea></div>
    <p data-testid="body">body</p>
  </main>
</div>
<MovablePanelChrome {controller} />

<style>
  :global(html, body) { margin: 0; height: 100%; }
  .host-panel { position: fixed; inset: 0; display: flex; flex-direction: column; overflow: hidden; background: var(--js-color-surface, #1f1f24); color: var(--js-color-text, #eee); font: 13px system-ui, sans-serif; }
  .host-header { display: flex; align-items: center; gap: 10px; min-height: 40px; padding: 0 10px; background: var(--js-color-surface-raised, #26262c); border-bottom: 1px solid var(--js-color-border, #3a3a42); }
  .host-header [role='tab'], .host-header button { cursor: pointer; }
  main { flex: 1; padding: 12px; display: flex; flex-direction: column; gap: 8px; }
  .xterm { min-height: 40px; border: 1px dashed var(--js-color-border, #3a3a42); }
</style>
