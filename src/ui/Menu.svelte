<script lang="ts">
  import './menu.css';
  import { onMount, tick, untrack, type Snippet } from 'svelte';
  import type { HTMLAttributes } from 'svelte/elements';
  import { positionScrollableContextMenuInViewport } from '../lib/contextMenuPosition';
  import { menuItems, setMenuContext, Typeahead, type MenuCloseReason } from './menuContext';

  interface Props extends Omit<HTMLAttributes<HTMLDivElement>, 'class' | 'onclose'> {
    label?: string;
    /** Viewport point to open at; clamped so the menu stays on screen. */
    anchor?: { x: number; y: number };
    /** manual leaves focus, keys, placement and dismissal to the caller. */
    keyboard?: 'managed' | 'manual';
    /** Element to focus on close; defaults to whatever had focus on open. */
    returnFocus?: HTMLElement | null;
    /** A submenu opens beside its returnFocus row and closes on ArrowLeft. */
    submenu?: boolean;
    class?: string;
    element?: HTMLDivElement | null | undefined;
    onclose?: (reason: MenuCloseReason) => void;
    children?: Snippet;
  }
  let {
    label, anchor, keyboard = 'managed', returnFocus, submenu = false, class: className, style,
    element = $bindable(), onclose, onkeydown, children, ...rest
  }: Props = $props();

  const typeahead = new Typeahead();
  const managed = untrack(() => keyboard === 'managed');
  let position = $state<{ x: number; y: number; maxHeight: number }>();
  let positionStyle = $derived(position ? `left:${position.x}px;top:${position.y}px;max-height:${position.maxHeight}px;` : '');
  let restoreTarget: HTMLElement | null = null;

  function restoreFocus() {
    if (restoreTarget?.isConnected) restoreTarget.focus({ preventScroll: true });
  }

  function close(reason: MenuCloseReason) {
    typeahead.reset();
    // Tab and outside pointers already name the next focus owner.
    if (reason !== 'outside' && reason !== 'tab') restoreFocus();
    onclose?.(reason);
  }
  setMenuContext({ managed, close });

  function focusItem(items: HTMLElement[], index: number) {
    for (const [slot, item] of items.entries()) item.tabIndex = slot === index ? 0 : -1;
    items[index]?.focus({ preventScroll: true });
    items[index]?.scrollIntoView?.({ block: 'nearest' });
  }

  function handleKeydown(event: KeyboardEvent & { currentTarget: EventTarget & HTMLDivElement }) {
    onkeydown?.(event);
    if (!managed || event.defaultPrevented || !element) return;
    const items = menuItems(element);
    const current = items.indexOf(document.activeElement as HTMLElement);
    const printable = event.key.length === 1 && !event.ctrlKey && !event.metaKey && !event.altKey;
    const target = event.key === 'ArrowDown' ? (current + 1) % items.length
      : event.key === 'ArrowUp' ? (current <= 0 ? items.length : current) - 1
      : event.key === 'Home' ? 0
      : event.key === 'End' ? items.length - 1
      : printable && (event.key !== ' ' || typeahead.active) ? typeahead.next(items, current, event.key)
      : undefined;
    if (target !== undefined) {
      event.preventDefault();
      event.stopPropagation();
      if (target >= 0 && items.length) focusItem(items, target);
    } else if (event.key === 'Escape' || (submenu && event.key === 'ArrowLeft')) {
      event.preventDefault();
      event.stopPropagation();
      close(event.key === 'Escape' ? 'escape' : 'back');
    } else if (event.key === 'Tab') {
      close('tab');
    } else if (event.key === 'Enter' || event.key === ' ') {
      // The item activates natively; the surface must not also treat it as its own key.
      event.stopPropagation();
    }
  }

  function handleOutside(event: PointerEvent) {
    if (!managed || submenu || !element || event.composedPath().includes(element)) return;
    close('outside');
  }

  function place(menu: HTMLElement) {
    const size = { width: menu.offsetWidth, height: menu.scrollHeight + menu.offsetHeight - menu.clientHeight };
    let point = anchor;
    if (submenu && restoreTarget) {
      const row = restoreTarget.getBoundingClientRect();
      const x = row.right + size.width > window.innerWidth ? Math.max(0, row.left - size.width) : row.right;
      point = { x, y: row.top - 5 };
    }
    if (point) position = positionScrollableContextMenuInViewport(point, size, { width: window.innerWidth, height: window.innerHeight }, submenu ? 0 : undefined);
  }

  onMount(() => {
    if (managed) {
      restoreTarget = returnFocus ?? (document.activeElement instanceof HTMLElement ? document.activeElement : null);
      void tick().then(() => {
        if (!element) return;
        place(element);
        focusItem(menuItems(element), 0);
      });
    }
    return () => {
      typeahead.reset();
      // The owner may close by unmounting; never strand focus on a removed node.
      if (managed && element?.contains(document.activeElement)) restoreFocus();
    };
  });
</script>

<svelte:document onpointerdowncapture={handleOutside} />

<div
  tabindex="-1"
  {...rest}
  bind:this={element}
  class={['js-menu', className]}
  role="menu"
  aria-label={label}
  style={`${positionStyle}${style ?? ''}`}
  onkeydown={handleKeydown}
>
  {@render children?.()}
</div>
