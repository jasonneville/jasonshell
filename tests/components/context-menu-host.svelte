<script lang="ts">
  import ContextMenu from '../../src/components/ContextMenu.svelte';
  import ContextMenuItem from '../../src/components/ContextMenuItem.svelte';
  import ContextMenuSeparator from '../../src/components/ContextMenuSeparator.svelte';

  let { onOpen, onDelete, onKeydown }: { onOpen: () => void; onDelete: () => void; onKeydown?: (event: KeyboardEvent) => void } = $props();
</script>

<ContextMenu ariaLabel="File actions" onkeydown={(event) => onKeydown?.(event)}>
  <ContextMenuItem icon="settings" onClick={onOpen}>Open</ContextMenuItem>
  <ContextMenuSeparator />
  <ContextMenuItem destructive onClick={onDelete}>Delete</ContextMenuItem>
  <ContextMenuItem disabled>Unavailable</ContextMenuItem>
</ContextMenu>
