<script lang="ts" module>
  import type { ReaderSize, ReaderWidth } from '../../features/island/newsModel';

  /** Text size options (plan 3.9): body size in px. */
  export const READER_SIZE_OPTIONS: ReadonlyArray<{ id: ReaderSize; label: string; name: string; px: number }> = [
    { id: 's', label: 'S', name: 'Small', px: 15 },
    { id: 'm', label: 'M', name: 'Medium', px: 17 },
    { id: 'l', label: 'L', name: 'Large', px: 19 },
    { id: 'xl', label: 'XL', name: 'Extra large', px: 22 }
  ];
  /** Line width options: the body's max width in px. */
  export const READER_WIDTH_OPTIONS: ReadonlyArray<{ id: ReaderWidth; label: string; px: number }> = [
    { id: 'narrow', label: 'Narrow', px: 520 },
    { id: 'normal', label: 'Normal', px: 620 },
    { id: 'wide', label: 'Wide', px: 760 }
  ];
</script>

<script lang="ts">
  import { rovingIndex } from './newsKeys';

  // NewsReaderTextMenu (plan 3.9): the non-modal "Aa" popover (role=dialog). Two radiogroups: Text size (S/M/L/XL) and
  // Line width (Narrow/Normal/Wide; hidden below the medium tier, where a note explains why). Arrow keys move and select
  // within a group. Escape is step 2 of the tab's ladder; a press outside it (other than on Aa) closes it.
  interface Props {
    size: ReaderSize;
    width: ReaderWidth;
    /** The panel is at least the medium tier (line width only applies there). */
    showWidth: boolean;
    anchor: HTMLElement | null | undefined;
    onsize: (size: ReaderSize) => void;
    onwidth: (width: ReaderWidth) => void;
    onclose: (refocus: boolean) => void;
  }
  let { size, width, showWidth, anchor, onsize, onwidth, onclose }: Props = $props();

  const uid = $props.id();

  function setup(popover: HTMLElement) {
    popover.querySelector<HTMLElement>('[role="radio"][aria-checked="true"]')?.focus({ preventScroll: true });
    const outside = (event: PointerEvent) => {
      const target = event.target as Node | null;
      if (target && (popover.contains(target) || anchor?.contains(target))) return;
      onclose(false);
    };
    document.addEventListener('pointerdown', outside, true);
    return () => document.removeEventListener('pointerdown', outside, true);
  }

  function roving<T extends string>(event: KeyboardEvent, ids: readonly T[], current: T, choose: (id: T) => void) {
    const next = rovingIndex(event.key, ids.indexOf(current), ids.length, true);
    if (next === null) return;
    event.preventDefault();
    choose(ids[next]);
    const group = event.currentTarget as HTMLElement;
    queueMicrotask(() => group.querySelectorAll<HTMLElement>('[role="radio"]')[next]?.focus());
  }
</script>

<div class="news-aa" role="dialog" aria-label="Text options" data-testid="news-text-options" {@attach setup}>
  <span class="news-aa-lb" id={`${uid}-size`}>Text size</span>
  <div class="news-seg" role="radiogroup" aria-labelledby={`${uid}-size`} tabindex="-1" onkeydown={(event) => roving(event, READER_SIZE_OPTIONS.map((option) => option.id), size, onsize)}>
    {#each READER_SIZE_OPTIONS as option (option.id)}
      <button type="button" role="radio" aria-checked={size === option.id} aria-label={option.name} tabindex={size === option.id ? 0 : -1} onclick={() => onsize(option.id)}>{option.label}</button>
    {/each}
  </div>
  {#if showWidth}
    <span class="news-aa-lb" id={`${uid}-width`}>Line width</span>
    <div class="news-seg" role="radiogroup" aria-labelledby={`${uid}-width`} tabindex="-1" onkeydown={(event) => roving(event, READER_WIDTH_OPTIONS.map((option) => option.id), width, onwidth)}>
      {#each READER_WIDTH_OPTIONS as option (option.id)}
        <button type="button" role="radio" aria-checked={width === option.id} tabindex={width === option.id ? 0 : -1} onclick={() => onwidth(option.id)}>{option.label}</button>
      {/each}
    </div>
  {:else}
    <span class="news-aa-note">Line width applies when the panel is wider.</span>
  {/if}
</div>

<style>
  .news-aa {
    background: color-mix(in srgb, var(--js-surface-flyout) 93%, var(--js-fg-strong));
    border: 1px solid var(--js-stroke-soft);
    border-radius: var(--js-radius-lg);
    box-shadow: var(--js-elevation-3);
    box-sizing: border-box;
    display: grid;
    gap: 10px;
    padding: var(--js-space-3);
    position: absolute;
    right: var(--js-space-2);
    top: 52px;
    width: 244px;
    z-index: 5;
  }

  .news-aa-lb {
    color: var(--js-fg-subtle);
    font: var(--js-type-caption);
    font-weight: var(--js-weight-semibold);
    letter-spacing: 0.06em;
    text-transform: uppercase;
  }

  .news-seg {
    background: var(--js-fill-control);
    border-radius: var(--js-radius-md);
    display: grid;
    gap: var(--js-space-0-5);
    grid-auto-columns: 1fr;
    grid-auto-flow: column;
    padding: var(--js-space-0-5);
  }

  .news-seg:focus {
    outline: none;
  }

  .news-seg button {
    background: transparent;
    border: 0;
    border-radius: var(--js-radius-sm);
    color: var(--js-fg-muted);
    cursor: pointer;
    font: var(--js-type-caption);
    height: 30px;
  }

  .news-seg button:hover {
    color: var(--js-fg-strong);
  }

  .news-seg button[aria-checked='true'] {
    background: var(--js-surface-flyout);
    box-shadow: var(--js-elevation-1);
    color: var(--js-fg-strong);
    font-weight: var(--js-weight-semibold);
  }

  .news-seg button:focus-visible {
    outline: 2px solid var(--js-stroke-focus);
    outline-offset: -2px;
  }

  .news-aa-note {
    color: var(--js-fg-subtle);
    font: var(--js-type-caption);
  }

  @media (forced-colors: active) {
    .news-aa {
      border-color: CanvasText;
    }

    .news-seg button[aria-checked='true'] {
      forced-color-adjust: none;
      background: Highlight;
      color: HighlightText;
    }
  }
</style>
