<script lang="ts">
  import { tick, type ComponentProps } from 'svelte';
  import MaterialSymbolIcon from '../components/icons/MaterialSymbolIcon.svelte';
  import IconButton from './IconButton.svelte';
  import Input from './Input.svelte';

  interface Props extends Omit<ComponentProps<typeof Input>, 'type' | 'label' | 'value'> {
    /** Accessible name; the field shows only its icon and placeholder. */
    label: string;
    clearLabel?: string;
    value?: string;
    onclear?: () => void;
  }
  let { label, clearLabel = 'Clear search', value = $bindable(''), element = $bindable(), class: className, onclear, ...rest }: Props = $props();

  async function clear() {
    value = '';
    onclear?.();
    await tick();
    element?.focus();
  }
</script>

<div class={['js-search-field', className]}>
  <span class="js-search-field__icon"><MaterialSymbolIcon name="search" /></span>
  <Input role="searchbox" {...rest} bind:value bind:element type="text" aria-label={label} class="js-search-field__input" />
  {#if value}
    <IconButton class="js-search-field__clear" label={clearLabel} icon="close" size="sm" disabled={rest.disabled ?? false} onclick={clear} />
  {/if}
</div>

<style>
  .js-search-field { align-items: center; display: flex; min-width: 0; position: relative; }
  .js-search-field__icon {
    align-items: center;
    color: var(--js-fg-muted);
    display: flex;
    left: var(--js-space-2);
    pointer-events: none;
    position: absolute;
  }
  .js-search-field :global(.js-search-field__input) { padding-inline: 30px 28px; }
  .js-search-field :global(.js-search-field__clear) { position: absolute; right: 2px; }
</style>
