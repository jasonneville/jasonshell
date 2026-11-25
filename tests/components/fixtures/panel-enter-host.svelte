<script lang="ts">
  // Test-owned host for the `panelEnter` attachment.
  import { panelEnter } from '../../../src/ui';
</script>

<div role="dialog" aria-label="Enter host" {@attach panelEnter()}>
  <button type="button">Inside</button>
</div>
