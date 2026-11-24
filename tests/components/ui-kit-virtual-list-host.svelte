<script lang="ts">
  import { VirtualList } from '../../src/ui';

  const items = Array.from({ length: 1000 }, (_, index) => `Row ${index}`);
  let list = $state<ReturnType<typeof VirtualList<string>>>();
</script>

<button type="button" onclick={() => list?.scrollToIndex(999)}>Go to last</button>
<VirtualList bind:this={list} {items} rowHeight={20} estimatedHeight={200} key={(item) => item} aria-label="Rows">
  {#snippet row(item)}<span>{item}</span>{/snippet}
</VirtualList>
