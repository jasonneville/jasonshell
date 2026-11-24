<script lang="ts">
  import type { Snippet } from 'svelte';
  import '../ui/menu.css';

  // Compatibility shell for surfaces that own menu focus, keys, placement and
  // dismissal themselves. New menus use Menu from src/ui directly.
  interface Props {
    className?: string;
    ariaLabel?: string;
    tabindex?: number;
    style?: string;
    element?: HTMLDivElement | null | undefined;
    onclick?: (event: MouseEvent) => void;
    oncontextmenu?: (event: MouseEvent) => void;
    onkeydown?: (event: KeyboardEvent) => void;
    onpointerdown?: (event: PointerEvent) => void;
    onscroll?: (event: Event) => void;
    children?: Snippet;
  }

  let {
    className = '',
    ariaLabel,
    tabindex = -1,
    style = '',
    element = $bindable(),
    onclick,
    oncontextmenu,
    onkeydown,
    onpointerdown,
    onscroll,
    children
  }: Props = $props();
</script>

<div
  class={`js-menu js-context-menu ${className}`}
  role="menu"
  aria-label={ariaLabel}
  {tabindex}
  {style}
  bind:this={element}
  {onclick}
  {oncontextmenu}
  {onkeydown}
  {onpointerdown}
  {onscroll}
>
  {@render children?.()}
</div>
