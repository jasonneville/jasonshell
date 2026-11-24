<script lang="ts">
  import type { Snippet } from 'svelte';
  import type { HTMLAttributes } from 'svelte/elements';
  import IconButton from './IconButton.svelte';

  interface Props extends Omit<HTMLAttributes<HTMLElement>, 'class' | 'title'> {
    title: string;
    subtitle?: string;
    /** Set when the panel labels itself with aria-labelledby. */
    titleId?: string;
    level?: 1 | 2 | 3;
    closeLabel?: string;
    onclose?: () => void;
    class?: string;
    actions?: Snippet;
  }
  let { title, subtitle, titleId, level = 2, closeLabel = 'Close', onclose, class: className, actions, ...rest }: Props = $props();
</script>

<header {...rest} class={['js-panel-header', className]}>
  <div class="js-panel-header__text">
    <svelte:element this={`h${level}`} id={titleId} class="js-panel-header__title">{title}</svelte:element>
    {#if subtitle}<p class="js-panel-header__subtitle">{subtitle}</p>{/if}
  </div>
  {#if actions}<div class="js-panel-header__actions">{@render actions()}</div>{/if}
  {#if onclose}<IconButton label={closeLabel} icon="close" onclick={() => onclose?.()} />{/if}
</header>

<style>
  .js-panel-header { align-items: center; display: flex; gap: var(--js-space-2); min-width: 0; }
  .js-panel-header__text { flex: 1 1 auto; min-width: 0; }
  .js-panel-header__title {
    color: var(--js-fg-strong);
    font: var(--js-type-subtitle);
    margin: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .js-panel-header__subtitle { color: var(--js-fg-muted); font: var(--js-type-caption); margin: 0; overflow-wrap: anywhere; }
  .js-panel-header__actions { align-items: center; display: flex; flex: 0 0 auto; flex-wrap: wrap; gap: var(--js-space-1); }
</style>
