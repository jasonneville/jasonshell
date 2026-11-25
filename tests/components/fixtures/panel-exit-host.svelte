<script lang="ts">
  // Test-owned host for the `panelExit` attachment: a dialog with a focusable control.
  import { panelExit } from '../../../src/ui';
</script>

<div role="dialog" aria-label="Exit host" {@attach panelExit()}>
  <button type="button">Inside</button>
</div>
