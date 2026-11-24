<script lang="ts">
  import type { ComponentProps, Snippet } from 'svelte';
  import type { MaterialSymbolIconName } from '../components/icons/materialSymbolIcons';
  import Button from './Button.svelte';

  interface Props extends Omit<ComponentProps<typeof Button>, 'iconOnly' | 'icon' | 'children' | 'aria-label' | 'tooltip'> {
    /** Required accessible name; also the tooltip unless tooltip overrides it. */
    label: string;
    icon?: MaterialSymbolIconName;
    /** Pass an empty string for no tooltip. */
    tooltip?: string;
    /** Custom glyph when no Material symbol fits. */
    children?: Snippet;
  }
  let { label, icon, tooltip, variant = 'ghost', element = $bindable(), children, ...rest }: Props = $props();
  let tooltipText = $derived(tooltip ?? label);
</script>

<Button
  {...rest}
  bind:element
  {variant}
  {icon}
  iconOnly
  aria-label={label}
  tooltip={tooltipText}
  tooltipDescribes={tooltipText !== label}
  {children}
/>
