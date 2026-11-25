<script lang="ts">
  // Production attachments on a stand-in panel: the real tokens, panelEnter and panelExit, no panel content logic.
  import { panelEnter, panelExit } from '../../../src/ui';
  let clicks = $state(0);
  let text = $state('');
</script>

<div class="surface" role="dialog" aria-label="Motion panel" style="width:360px;height:260px;padding:16px" {@attach panelEnter()} {@attach panelExit()}>
  <input aria-label="Name" bind:value={text} />
  <button type="button" onclick={() => (clicks += 1)}>Count {clicks}</button>
</div>
