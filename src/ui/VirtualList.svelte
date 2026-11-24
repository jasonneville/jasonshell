<script lang="ts" generics="Item">
  import type { Snippet } from 'svelte';
  import type { HTMLAttributes } from 'svelte/elements';
  import { scrollTopForRow, virtualWindow } from './virtualWindow';

  interface Props extends Omit<HTMLAttributes<HTMLDivElement>, 'class' | 'children'> {
    items: readonly Item[];
    rowHeight: number;
    key: (item: Item, index: number) => string | number;
    row: Snippet<[item: Item, index: number]>;
    overscan?: number;
    /** Used until the viewport has been measured. */
    estimatedHeight?: number;
    /** Anything but list renders presentational row wrappers: the row snippet owns its role. */
    role?: 'list' | 'listbox' | 'rowgroup' | 'presentation';
    class?: string;
    element?: HTMLDivElement | null | undefined;
  }
  let {
    items, rowHeight, key, row, overscan = 4, estimatedHeight = 320, role = 'list',
    class: className, element = $bindable(), onscroll, ...rest
  }: Props = $props();

  let scrollTop = $state(0);
  let measured = $state(0);
  let viewport = $derived(measured || estimatedHeight);
  let visible = $derived(virtualWindow(items.length, rowHeight, scrollTop, viewport, overscan));
  let isList = $derived(role === 'list');

  export function scrollToIndex(index: number) {
    if (!element || index < 0 || index >= items.length) return;
    element.scrollTop = scrollTopForRow(index, rowHeight, element.scrollTop, viewport);
    scrollTop = element.scrollTop;
  }
</script>

<!-- svelte-ignore a11y_no_noninteractive_tabindex (a scroll region needs a keyboard stop) -->
<div
  tabindex="0"
  {...rest}
  bind:this={element}
  bind:clientHeight={measured}
  class={['js-virtual-list', className]}
  {role}
  onscroll={(event) => { scrollTop = event.currentTarget.scrollTop; onscroll?.(event); }}
>
  <div class="js-virtual-list__canvas" role="presentation" style:height={`${visible.total}px`}>
    {#each items.slice(visible.start, visible.end) as item, offset (key(item, visible.start + offset))}
      {@const index = visible.start + offset}
      <div
        class="js-virtual-list__row"
        role={isList ? 'listitem' : 'presentation'}
        aria-setsize={isList ? items.length : undefined}
        aria-posinset={isList ? index + 1 : undefined}
        style:height={`${rowHeight}px`}
        style:transform={`translateY(${index * rowHeight}px)`}
      >{@render row(item, index)}</div>
    {/each}
  </div>
</div>

<style>
  .js-virtual-list { min-height: 0; overflow: auto; overscroll-behavior: contain; position: relative; }
  .js-virtual-list:focus-visible { outline-offset: -2px; }
  .js-virtual-list__canvas { position: relative; width: 100%; }
  .js-virtual-list__row { left: 0; position: absolute; right: 0; top: 0; }
</style>
