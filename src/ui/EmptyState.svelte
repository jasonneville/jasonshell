<script lang="ts">
  import type { Snippet } from 'svelte';
  import type { HTMLAttributes } from 'svelte/elements';
  import MaterialSymbolIcon from '../components/icons/MaterialSymbolIcon.svelte';
  import type { MaterialSymbolIconName } from '../components/icons/materialSymbolIcons';

  interface Props extends Omit<HTMLAttributes<HTMLDivElement>, 'class' | 'title'> {
    title: string;
    description?: string;
    icon?: MaterialSymbolIconName;
    class?: string;
    actions?: Snippet;
  }
  let { title, description, icon, class: className, actions, ...rest }: Props = $props();
</script>

<div {...rest} class={['js-empty-state', className]}>
  {#if icon}<span class="js-empty-state__icon"><MaterialSymbolIcon name={icon} /></span>{/if}
  <p class="js-empty-state__title">{title}</p>
  {#if description}<p class="js-empty-state__description">{description}</p>{/if}
  {#if actions}<div class="js-empty-state__actions">{@render actions()}</div>{/if}
</div>

<style>
  .js-empty-state {
    align-content: center;
    color: var(--js-fg-muted);
    display: grid;
    gap: var(--js-space-1);
    justify-items: center;
    min-width: 0;
    padding: var(--js-space-4);
    text-align: center;
  }
  .js-empty-state p { margin: 0; overflow-wrap: anywhere; }
  .js-empty-state__icon { color: var(--js-fg-subtle); margin-bottom: var(--js-space-1); }
  .js-empty-state__title { color: var(--js-fg); font: var(--js-type-body); font-weight: var(--js-weight-semibold); }
  .js-empty-state__description { font: var(--js-type-caption); max-width: 36ch; }
  .js-empty-state__actions { display: flex; flex-wrap: wrap; gap: var(--js-space-2); justify-content: center; margin-top: var(--js-space-2); }
</style>
