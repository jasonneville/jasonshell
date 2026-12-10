<script lang="ts">
  import type { NewsStory } from '../../features/island/newsModel';
  import NewsIcon from './NewsIcon.svelte';

  // NewsStoryMenu (plan 3.7): the ⋮ menu of a row. role=menu with roving focus (Up/Down wrap, Home/End), Enter or Space
  // activates, Tab closes it and returns to ⋮; Escape is step 1 of the tab's Esc ladder. It is anchored to ⋮, opens below
  // and flips above near the bottom, and is clamped inside the News area so it never leaves the panel.
  export type NewsMenuAction = 'more' | 'fewer' | 'hide' | 'copy';
  interface Props {
    story: NewsStory;
    outletName: string;
    anchor: HTMLElement;
    /** The positioned News area the menu lives in (and stays inside). */
    bounds: HTMLElement;
    onaction: (action: NewsMenuAction) => void;
    /** `refocus` returns focus to ⋮ (Tab, Escape); an outside click leaves focus where the click put it. */
    onclose: (refocus: boolean) => void;
  }
  let { story, outletName, anchor, bounds, onaction, onclose }: Props = $props();

  const WIDTH = 236;
  const GAP = 4;
  const EDGE = 8;
  let left = $state(EDGE);
  let top = $state(EDGE);
  let flip = $state<'down' | 'up'>('down');

  function place(menu: HTMLElement) {
    const area = bounds.getBoundingClientRect();
    const at = anchor.getBoundingClientRect();
    const height = menu.offsetHeight;
    const maxLeft = Math.max(EDGE, area.width - WIDTH - EDGE);
    left = Math.min(maxLeft, Math.max(EDGE, at.right - area.left - WIDTH));
    let y = at.bottom - area.top + GAP;
    flip = 'down';
    if (y + height > area.height - EDGE) {
      y = at.top - area.top - height - GAP;
      flip = 'up';
    }
    top = Math.max(EDGE, Math.min(y, area.height - height - EDGE));
  }

  function items(menu: HTMLElement): HTMLButtonElement[] {
    return [...menu.querySelectorAll<HTMLButtonElement>('[role="menuitem"]')];
  }

  /** Places the menu (before the first paint, so it never shows unplaced), focuses its first item and closes it on a pointer
   * press outside it (or its ⋮). */
  function setup(menu: HTMLElement) {
    place(menu);
    items(menu)[0]?.focus({ preventScroll: true });
    const outside = (event: PointerEvent) => {
      const target = event.target as Node | null;
      if (target && (menu.contains(target) || anchor.contains(target))) return;
      onclose(false);
    };
    document.addEventListener('pointerdown', outside, true);
    return () => document.removeEventListener('pointerdown', outside, true);
  }

  function keydown(event: KeyboardEvent) {
    const menu = event.currentTarget as HTMLElement;
    if (event.key === 'Tab') {
      event.preventDefault();
      onclose(true);
      return;
    }
    const list = items(menu);
    const at = list.indexOf(document.activeElement as HTMLButtonElement);
    let next: number | null = null;
    if (event.key === 'ArrowDown') next = (at + 1) % list.length;
    else if (event.key === 'ArrowUp') next = (at - 1 + list.length) % list.length;
    else if (event.key === 'Home') next = 0;
    else if (event.key === 'End') next = list.length - 1;
    if (next === null) return;
    event.preventDefault();
    list[next]?.focus();
  }
</script>

<!-- svelte-ignore a11y_interactive_supports_focus -->
<div
  class="news-menu"
  role="menu"
  aria-label={`Options for: ${story.title}`}
  data-testid="news-story-menu"
  data-flip={flip}
  style:left={`${left}px`}
  style:top={`${top}px`}
  onkeydown={keydown}
  {@attach setup}
>
  <button type="button" role="menuitem" tabindex="-1" onclick={() => onaction('more')}><NewsIcon name="plus" size={14} />More stories like this</button>
  <button type="button" role="menuitem" tabindex="-1" onclick={() => onaction('fewer')}><NewsIcon name="minus" size={14} />Fewer stories like this</button>
  <button type="button" role="menuitem" tabindex="-1" onclick={() => onaction('hide')}><NewsIcon name="eyeoff" size={14} /><span class="news-menu-label">Hide stories from {outletName}</span></button>
  <hr />
  <button type="button" role="menuitem" tabindex="-1" onclick={() => onaction('copy')}><NewsIcon name="link" size={14} />Copy link</button>
  <span class="news-menu-note">Tunes For you on this PC only</span>
</div>

<style>
  .news-menu {
    background: color-mix(in srgb, var(--js-surface-flyout) 93%, var(--js-fg-strong));
    border: 1px solid var(--js-stroke-soft);
    border-radius: var(--js-radius-lg);
    box-shadow: var(--js-elevation-3);
    box-sizing: border-box;
    padding: var(--js-space-1);
    position: absolute;
    width: 236px;
    z-index: 30;
  }

  .news-menu button {
    align-items: center;
    background: transparent;
    border: 0;
    border-radius: var(--js-radius-md);
    color: var(--js-fg);
    cursor: pointer;
    display: flex;
    font: var(--js-type-body);
    gap: 10px;
    height: 34px;
    overflow: hidden;
    padding: 0 10px;
    text-align: left;
    white-space: nowrap;
    width: 100%;
  }

  .news-menu-label {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .news-menu button:hover,
  .news-menu button:focus-visible {
    background: var(--js-fill-hover);
    color: var(--js-fg-strong);
  }

  .news-menu button:focus-visible {
    outline: 2px solid var(--js-stroke-focus);
    outline-offset: -2px;
  }

  .news-menu hr {
    border: 0;
    border-top: 1px solid var(--js-stroke-soft);
    margin: var(--js-space-1) var(--js-space-1-5);
  }

  .news-menu-note {
    color: var(--js-fg-subtle);
    display: block;
    font: var(--js-type-caption);
    padding: var(--js-space-1) 10px var(--js-space-1-5);
  }

  @media (forced-colors: active) {
    .news-menu {
      border-color: CanvasText;
    }

    .news-menu button:focus-visible {
      forced-color-adjust: none;
      background: Highlight;
      color: HighlightText;
    }
  }
</style>
