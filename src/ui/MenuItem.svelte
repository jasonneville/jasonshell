<script lang="ts">
  import type { Snippet } from 'svelte';
  import type { HTMLButtonAttributes } from 'svelte/elements';
  import MaterialSymbolIcon from '../components/icons/MaterialSymbolIcon.svelte';
  import type { MaterialSymbolIconName } from '../components/icons/materialSymbolIcons';
  import Menu from './Menu.svelte';
  import { getMenuContext } from './menuContext';

  interface Props extends Omit<HTMLButtonAttributes, 'class' | 'role' | 'type'> {
    icon?: MaterialSymbolIconName | null;
    destructive?: boolean;
    shortcut?: string;
    checked?: boolean;
    class?: string;
    element?: HTMLButtonElement | null | undefined;
    /** Items of a nested menu; the row then opens it instead of activating. */
    submenu?: Snippet;
    submenuLabel?: string;
    children?: Snippet;
  }
  let {
    icon = null, destructive = false, shortcut, checked, class: className, element = $bindable(),
    submenu, submenuLabel, onclick, onkeydown, children, ...rest
  }: Props = $props();

  const menu = getMenuContext();
  let open = $state(false);
  let closeTimer: ReturnType<typeof setTimeout> | undefined;

  function setOpen(next: boolean) {
    clearTimeout(closeTimer);
    open = next && !rest.disabled;
  }
  function scheduleClose() {
    clearTimeout(closeTimer);
    closeTimer = setTimeout(() => { open = false; }, 180);
  }
  $effect(() => () => clearTimeout(closeTimer));

  function handleClick(event: MouseEvent & { currentTarget: EventTarget & HTMLButtonElement }) {
    if (submenu) {
      event.stopPropagation();
      setOpen(true);
      return;
    }
    onclick?.(event);
    if (menu?.managed && !event.defaultPrevented) menu.close('select');
  }
  function handleKeydown(event: KeyboardEvent & { currentTarget: EventTarget & HTMLButtonElement }) {
    onkeydown?.(event);
    if (submenu && event.key === 'ArrowRight' && !event.defaultPrevented) {
      event.preventDefault();
      event.stopPropagation();
      setOpen(true);
    }
  }
</script>

{#snippet item()}
  <button
    {...rest}
    bind:this={element}
    class={['js-menu__item', className]}
    type="button"
    role={checked === undefined ? 'menuitem' : 'menuitemcheckbox'}
    aria-checked={checked}
    aria-haspopup={submenu ? 'menu' : undefined}
    aria-expanded={submenu ? open : undefined}
    data-destructive={destructive ? '' : undefined}
    tabindex={menu?.managed ? -1 : undefined}
    onclick={handleClick}
    onkeydown={handleKeydown}
  >
    <span class="js-menu__icon" aria-hidden="true">
      {#if checked}&#10003;{:else if icon}<MaterialSymbolIcon name={icon} />{/if}
    </span>
    <span class="js-menu__label">{@render children?.()}</span>
    {#if shortcut}<span class="js-menu__shortcut">{shortcut}</span>{:else if submenu}<span class="js-menu__shortcut" aria-hidden="true">&#8250;</span>{/if}
  </button>
{/snippet}

{#if submenu}
  <div role="none" onpointerenter={() => setOpen(true)} onpointerleave={scheduleClose}>
    {@render item()}
    {#if open}
      <Menu
        submenu
        label={submenuLabel}
        returnFocus={element}
        onclose={(reason) => {
          open = false;
          if (reason === 'select' || reason === 'tab') menu?.close(reason);
        }}
      >{@render submenu()}</Menu>
    {/if}
  </div>
{:else}
  {@render item()}
{/if}
