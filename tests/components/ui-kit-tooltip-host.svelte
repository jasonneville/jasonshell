<script lang="ts">
  import { Tooltip } from '../../src/ui';
</script>

<Tooltip text="Pin to the top bar" openDelay={0}>
  {#snippet trigger(props)}<button type="button" {...props}>Pin</button>{/snippet}
</Tooltip>
