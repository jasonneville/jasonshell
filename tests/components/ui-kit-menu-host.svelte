<script lang="ts">
  import { Menu, MenuItem, MenuSeparator } from '../../src/ui';

  let { onpick, onclose, keyboard = 'managed' }: { onpick: (name: string) => void; onclose: (reason: string) => void; keyboard?: 'managed' | 'manual' } = $props();
  let open = $state(false);
</script>

<button type="button" onclick={() => (open = true)}>Open</button>
<button type="button">Elsewhere</button>
{#if open}
  <Menu label="Actions" {keyboard} onclose={(reason) => { open = false; onclose(reason); }}>
    <MenuItem disabled>Cannot</MenuItem>
    <MenuItem icon="file_copy" shortcut="Ctrl+C" onclick={() => onpick('Copy')}>Copy</MenuItem>
    <MenuItem icon="content_cut" onclick={() => onpick('Cut')}>Cut</MenuItem>
    <MenuSeparator />
    <MenuItem icon="delete" destructive onclick={() => onpick('Delete')}>Delete</MenuItem>
    <MenuItem submenuLabel="More actions">
      More
      {#snippet submenu()}
        <MenuItem onclick={() => onpick('Rename')}>Rename</MenuItem>
      {/snippet}
    </MenuItem>
  </Menu>
{/if}
