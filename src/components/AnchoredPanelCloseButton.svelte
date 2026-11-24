<script lang="ts">
  import { IconButton } from '../ui';

  let { label, onClick }: { label: string; onClick: () => void } = $props();
</script>

<IconButton class="anchored-panel-close" {label} icon="close" onclick={() => onClick()} />
