<script lang="ts">
  import ContextMenu from '../../src/components/ContextMenu.svelte';
  import ContextMenuItem from '../../src/components/ContextMenuItem.svelte';
  import { Button, IconButton, Input, Menu, MenuItem, SearchField, Textarea, VirtualList } from '../../src/ui';

  // Callers usually declare refs without a value; that must not be a bind error.
  let refs = $state<Record<string, HTMLElement | null | undefined>>({});
  let { onready }: { onready: (names: string[]) => void } = $props();
  $effect(() => onready(Object.keys(refs).filter((name) => refs[name] instanceof HTMLElement).sort()));
</script>

<Button bind:element={refs.button as never}>Button</Button>
<IconButton label="Icon" icon="close" bind:element={refs.iconButton as never} />
<Input aria-label="Input" bind:element={refs.input as never} />
<SearchField label="Search" bind:element={refs.searchField as never} />
<Textarea aria-label="Area" bind:element={refs.textarea as never} />
<VirtualList items={['a']} rowHeight={20} key={(item) => item} bind:element={refs.virtualList as never}>
  {#snippet row(item)}{item}{/snippet}
</VirtualList>
<Menu label="Kit" bind:element={refs.menu as never}>
  <MenuItem bind:element={refs.menuItem as never}>Kit item</MenuItem>
</Menu>
<ContextMenu ariaLabel="Shell" bind:element={refs.contextMenu as never}>
  <ContextMenuItem bind:element={refs.contextMenuItem as never}>Shell item</ContextMenuItem>
</ContextMenu>
