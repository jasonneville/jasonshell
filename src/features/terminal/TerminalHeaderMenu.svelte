<script lang="ts">
  import { untrack, type Snippet } from 'svelte';
  import { restoreTriggerFocus } from './terminalHeaderMenus';
  import type { TerminalHeaderMenu, TerminalUiState } from './TerminalUiState.svelte';

  interface Props {
    ui: TerminalUiState;
    menu: TerminalHeaderMenu;
    /** The button that opened the menu: anchors placement and takes focus back on Escape. */
    trigger: HTMLElement | null | undefined;
    label: string;
    /** Which trigger edge the menu lines up with. */
    align?: 'start' | 'end';
    class?: string;
    children: Snippet;
  }
  let { ui, menu, trigger, label, align = 'start', class: className, children }: Props = $props();

  const GUTTER = 8;
  const OFFSET = 4;

  const items = (root: HTMLElement) =>
    Array.from(root.querySelectorAll<HTMLButtonElement>('[role="menuitem"]:not(:disabled)'));

  let root = $state<HTMLElement | null>(null);

  // Keyboard opens (and re-opens while already open) ask for the first item; the request is consumed once.
  $effect(() => {
    const request = ui.headerMenuFocusRequest;
    if (!request || !root) return;
    untrack(() => {
      ui.headerMenuFocusRequest = 0;
    });
    items(root)[0]?.focus({ preventScroll: true });
  });

  /** Focus left both the menu and its trigger for another element: dismiss without stealing focus back. */
  function onFocusLeaving(event: FocusEvent) {
    const next = event.relatedTarget;
    if (!(next instanceof Node) || ui.headerMenu !== menu) return;
    if (root?.contains(next) || trigger?.contains(next)) return;
    ui.closeHeaderMenu();
  }

  $effect(() => {
    const target = trigger;
    if (!target) return;
    target.addEventListener('focusout', onFocusLeaving);
    return () => target.removeEventListener('focusout', onFocusLeaving);
  });

  function onkeydown(event: KeyboardEvent & { currentTarget: HTMLElement }) {
    if (event.key === 'Escape' || event.key === 'Tab') {
      event.preventDefault();
      event.stopPropagation();
      ui.closeHeaderMenu();
      restoreTriggerFocus(trigger);
      return;
    }
    const list = items(event.currentTarget);
    if (!list.length) return;
    const index = list.indexOf(document.activeElement as HTMLButtonElement);
    let next = -1;
    if (event.key === 'ArrowDown') next = index < 0 ? 0 : (index + 1) % list.length;
    else if (event.key === 'ArrowUp') next = index < 0 ? list.length - 1 : (index - 1 + list.length) % list.length;
    else if (event.key === 'Home') next = 0;
    else if (event.key === 'End') next = list.length - 1;
    if (next < 0) return;
    event.preventDefault();
    list[next].focus();
  }

  // Fixed placement lets a menu opened from inside the scrolling tab strip escape its clipping.
  function anchor(element: HTMLElement) {
    const place = (event?: Event) => {
      if (event?.target instanceof Node && element.contains(event.target)) return;
      if (!trigger?.isConnected) return;
      const rect = trigger.getBoundingClientRect();
      const width = element.offsetWidth;
      const preferred = align === 'end' ? rect.right - width : rect.left;
      const maxLeft = Math.max(GUTTER, window.innerWidth - width - GUTTER);
      const top = rect.bottom + OFFSET;
      element.style.left = `${Math.min(Math.max(preferred, GUTTER), maxLeft)}px`;
      element.style.top = `${top}px`;
      element.style.maxHeight = `min(22rem, ${Math.max(0, window.innerHeight - top - GUTTER)}px)`;
    };
    place();
    window.addEventListener('resize', place);
    window.addEventListener('scroll', place, true);
    return () => {
      window.removeEventListener('resize', place);
      window.removeEventListener('scroll', place, true);
    };
  }
</script>

<div
  class={['terminal-toolbar-menu', 'terminal-header-menu', className]}
  role="menu"
  tabindex="-1"
  aria-label={label}
  data-menu={menu}
  bind:this={root}
  {onkeydown}
  onfocusout={onFocusLeaving}
  oncontextmenu={(event) => event.preventDefault()}
  onpointerdown={(event) => event.stopPropagation()}
  {@attach anchor}
>
  {@render children()}
</div>
