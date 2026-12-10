<script lang="ts" module>
  import type { NewsTopic } from '../../features/island/newsModel';

  // Topic hues for the tinted placeholders (the art a story shows while its image is missing, loading or failed).
  const TOPIC_HUE: Record<NewsTopic | 'local', number> = {
    tech: 250, science: 170, space: 285, world: 220, business: 60, climate: 150, health: 10, sports: 120, local: 30
  };

  /** A small, stable hash of an id (0..359): spreads stories and outlets of one topic across nearby hues. */
  export function hueSeed(id: string): number {
    let hash = 0;
    for (let index = 0; index < id.length; index += 1) hash = (hash * 31 + id.charCodeAt(index)) >>> 0;
    return hash % 360;
  }

  /** The tint hue of a story: its topic's hue, nudged by the story id so neighbouring placeholders differ. */
  export function storyHue(topic: string, id: string): number {
    const base = TOPIC_HUE[topic as NewsTopic] ?? 220;
    return (base + (hueSeed(id) % 5) * 9) % 360;
  }
</script>

<script lang="ts">
  import NewsIcon, { isNewsIconName } from './NewsIcon.svelte';
  import type { NewsController } from './newsController.svelte';

  // A story's art: the image Rust proxied (`news_image` bytes shown as a blob URL), or a topic-tinted tile with the topic
  // glyph while the image is missing, loading or failed. Decorative unless `alt` is given (reader figures).
  interface Props {
    controller: NewsController;
    imageId: string | null | undefined;
    topic: string;
    seed: string;
    alt?: string;
    /** Glyph size as a share of the tile, in percent. */
    glyph?: number;
  }
  let { controller, imageId, topic, seed, alt = '', glyph = 38 }: Props = $props();

  $effect(() => {
    void controller.imageEpoch; // reload after the panel closed and reopened (or an eviction) while this stayed mounted
    controller.loadImage(imageId);
  });

  const url = $derived(controller.imageUrl(imageId));
  const icon = $derived(isNewsIconName(topic) ? topic : 'news');
</script>

<span class="news-art" data-testid="news-art" data-art={url ? 'image' : 'tint'} style:--news-hue={storyHue(topic, seed)} style:--news-glyph={`${glyph}%`}>
  {#if url}
    <img class="news-art-image" src={url} {alt} decoding="async" draggable="false" />
  {:else}
    <span class="news-art-glyph"><NewsIcon name={icon} size={24} /></span>
    {#if alt}<span class="news-sr">{alt}</span>{/if}
  {/if}
</span>

<style>
  .news-art {
    background: oklch(from var(--js-fill-accent) 0.3 0.06 var(--news-hue));
    display: grid;
    inset: 0;
    isolation: isolate;
    overflow: hidden;
    place-items: center;
    position: absolute;
  }

  /* A soft light in the upper left corner: a blurred solid disc (UI gradients are not used). */
  .news-art[data-art='tint']::before {
    background: oklch(from var(--js-fill-accent) 0.5 0.11 var(--news-hue));
    border-radius: var(--js-radius-full);
    content: '';
    filter: blur(18px);
    height: 80%;
    left: -20%;
    position: absolute;
    top: -30%;
    width: 90%;
    z-index: -1;
  }

  .news-art-glyph {
    color: oklch(from var(--js-fill-accent) 0.86 0.07 var(--news-hue) / 0.55);
    display: grid;
    height: var(--news-glyph);
    place-items: center;
    width: var(--news-glyph);
  }

  .news-art-glyph :global(svg) {
    height: 100%;
    width: 100%;
  }

  .news-art-image {
    display: block;
    height: 100%;
    object-fit: cover;
    width: 100%;
  }

  .news-sr {
    clip-path: inset(50%);
    height: 1px;
    overflow: hidden;
    position: absolute;
    white-space: nowrap;
    width: 1px;
  }

  @media (forced-colors: active) {
    .news-art {
      background: Canvas;
      border: 1px solid GrayText;
      forced-color-adjust: none;
    }

    .news-art[data-art='tint']::before {
      display: none;
    }

    .news-art-glyph {
      color: GrayText;
    }
  }
</style>
