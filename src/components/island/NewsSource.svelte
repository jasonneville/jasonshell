<script lang="ts">
  import { outletMonogram } from './newsView';
  import { hueSeed } from './NewsArt.svelte';
  import type { NewsController } from './newsController.svelte';

  // An outlet's favicon (served by Rust through `news_image`, shown as a blob URL) with its name, or a monogram tile while
  // the favicon is missing. `size` picks the tile: 12 (related rows), 14 (rows) or 24 (Following).
  interface Props {
    controller: NewsController;
    outletId: string;
    name: string;
    size?: 12 | 14 | 24;
    /** Show the name next to the tile (false for a bare tile). */
    showName?: boolean;
  }
  let { controller, outletId, name, size = 14, showName = true }: Props = $props();

  const iconId = $derived(controller.outlet(outletId)?.iconId ?? null);
  $effect(() => {
    void controller.imageEpoch; // reload after the panel closed and reopened (or an eviction) while this stayed mounted
    controller.loadImage(iconId);
  });
  const url = $derived(controller.imageUrl(iconId));
</script>

{#snippet tile()}
  <span class="news-fav" data-size={size} style:--news-hue={hueSeed(outletId)} aria-hidden="true">
    {#if url}<img src={url} alt="" decoding="async" draggable="false" />{:else}<span class="news-fav-letter">{outletMonogram(name)}</span>{/if}
  </span>
{/snippet}

{#if showName}
  <span class="news-src">{@render tile()}<span class="news-src-name">{name}</span></span>
{:else}
  {@render tile()}
{/if}

<style>
  .news-src {
    align-items: center;
    color: var(--js-fg-muted);
    display: flex;
    font: var(--js-type-caption);
    font-weight: var(--js-weight-semibold);
    gap: var(--js-space-1-5);
    min-width: 0;
  }

  .news-src-name {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .news-fav {
    background: oklch(from var(--js-fill-accent) 0.45 0.09 var(--news-hue));
    border-radius: var(--js-radius-sm);
    color: oklch(from var(--js-fill-accent) 0.97 0.01 var(--news-hue));
    display: inline-grid;
    flex: 0 0 auto;
    font-weight: var(--js-weight-bold);
    height: 14px;
    line-height: 1;
    overflow: hidden;
    place-items: center;
    width: 14px;
  }

  .news-fav[data-size='12'] {
    height: 12px;
    width: 12px;
  }

  .news-fav[data-size='24'] {
    border-radius: var(--js-radius-md);
    font: var(--js-type-caption);
    font-weight: var(--js-weight-bold);
    height: 24px;
    width: 24px;
  }

  /* The monogram scales with its tile from the caption size (no new type size). */
  .news-fav:not([data-size='24']) .news-fav-letter {
    font: var(--js-type-caption);
    font-weight: var(--js-weight-bold);
    transform: scale(0.62);
  }

  .news-fav img {
    display: block;
    height: 100%;
    object-fit: cover;
    width: 100%;
  }

  @media (forced-colors: active) {
    .news-fav {
      background: Canvas;
      border: 1px solid GrayText;
      color: CanvasText;
      forced-color-adjust: none;
    }
  }
</style>
