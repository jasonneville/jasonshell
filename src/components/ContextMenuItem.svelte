<script lang="ts">
  import type { Snippet } from 'svelte';
  import type { MaterialSymbolIconName } from './icons/materialSymbolIcons';
  import MenuItem from '../ui/MenuItem.svelte';

  interface Props {
    icon?: MaterialSymbolIconName | null;
    disabled?: boolean;
    destructive?: boolean;
    ariaLabel?: string;
    onClick?: (event: MouseEvent) => void;
    element?: HTMLButtonElement | null | undefined;
    children?: Snippet;
  }
  let { icon = null, disabled = false, destructive = false, ariaLabel, onClick, element = $bindable(), children }: Props = $props();
</script>

<MenuItem bind:element class={destructive ? 'context-menu-item context-menu-item--destructive' : 'context-menu-item'} {icon} {disabled} {destructive} aria-label={ariaLabel} onclick={onClick} {children} />
