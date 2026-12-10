<script lang="ts">
  import { ageText, coverageAriaName, coverageChipText, menuAriaName, reasonText, rowAriaName } from '../../features/island/newsFormat';
  import { storyMs, type NewsStory } from '../../features/island/newsModel';
  import type { NewsReason } from '../../features/island/newsRank';
  import NewsArt from './NewsArt.svelte';
  import NewsIcon from './NewsIcon.svelte';
  import NewsSource from './NewsSource.svelte';
  import type { NewsController } from './newsController.svelte';

  // NewsStoryRow (plan 3.3): source line, headline, foot (age, reason, coverage chip, ⋮) and a thumbnail. The whole row is
  // one button laid behind the text (its name is "{headline}. {outlet}, {age}", plus ". Read"); the chip and ⋮ sit above it
  // as their own tab stops. Up/Down on a row button moves between rows (handled by the feed, `data-hit`).
  interface Props {
    controller: NewsController;
    story: NewsStory;
    /** row: 76px art; lead: cluster lead (16px headline, 92px art); related: inside a cluster (13px, no art); secondary: 64px art. */
    variant?: 'row' | 'lead' | 'related' | 'secondary';
    reason?: NewsReason | null;
    /** Distinct sources covering the story; the +N chip shows when this is over 1 and `onchip` is given. */
    sources?: number;
    menuOpen?: boolean;
    onopen: (story: NewsStory, from: HTMLElement) => void;
    onmenu: (story: NewsStory, trigger: HTMLButtonElement) => void;
    onchip?: (story: NewsStory, trigger: HTMLButtonElement) => void;
  }
  let { controller, story, variant = 'row', reason = null, sources = 1, menuOpen = false, onopen, onmenu, onchip }: Props = $props();

  const read = $derived(controller.isRead(story.id));
  const age = $derived(ageText(storyMs(story), controller.now));
  const why = $derived(reasonText(reason));
  const chip = $derived(onchip ? coverageChipText(sources) : '');

  function menuKey(event: KeyboardEvent) {
    if (event.key !== 'ArrowDown') return;
    event.preventDefault();
    onmenu(story, event.currentTarget as HTMLButtonElement);
  }
</script>

<article class={['news-row', `is-${variant}`, read && 'is-read']} data-testid="news-row" data-story-id={story.id}>
  <button
    type="button"
    class="news-hit"
    data-hit
    data-hit-id={story.id}
    aria-label={rowAriaName(story, controller.now, read)}
    onclick={(event) => onopen(story, event.currentTarget)}
  ></button>
  <div class="news-tx">
    <NewsSource {controller} outletId={story.outletId} name={story.outletName} size={variant === 'related' ? 12 : 14} />
    <h4 class="news-hl">{story.title}</h4>
    <div class="news-ft">
      <span class="news-age">{age}</span>
      {#if why}
        <span class={['news-why', reason?.kind === 'new' && 'is-new']}>
          {#if reason?.kind === 'new'}<NewsIcon name="compass" size={11} />{/if}{why}
        </span>
      {/if}
      {#if chip}
        <button type="button" class="news-chip" data-testid="news-coverage-chip" aria-label={coverageAriaName(sources)} onclick={(event) => onchip?.(story, event.currentTarget)}>{chip}</button>
      {/if}
      <button
        type="button"
        class="news-dots"
        data-menu-for={story.id}
        aria-label={menuAriaName(story.title)}
        aria-haspopup="menu"
        aria-expanded={menuOpen}
        onclick={(event) => onmenu(story, event.currentTarget)}
        onkeydown={menuKey}
      ><NewsIcon name="kebab" size={14} /></button>
    </div>
  </div>
  {#if variant !== 'related'}
    <span class="news-th"><NewsArt {controller} imageId={story.imageId} topic={story.topic} seed={story.id} /></span>
  {/if}
</article>

<style>
  .news-row {
    border-top: 1px solid var(--js-stroke-soft);
    display: grid;
    gap: var(--js-space-3);
    grid-template-columns: minmax(0, 1fr) auto;
    padding: var(--js-space-3) 0;
    position: relative;
  }

  .news-row.is-related {
    border-top: 0;
    gap: var(--js-space-0-5);
    grid-template-columns: minmax(0, 1fr);
    padding: var(--js-space-1-5) 0;
  }

  .news-row.is-lead {
    border-top: 0;
  }

  .news-hit {
    background: transparent;
    border: 0;
    border-radius: var(--js-radius-lg);
    cursor: pointer;
    inset: 3px calc(var(--js-space-2) * -1);
    margin: 0;
    padding: 0;
    position: absolute;
    z-index: 0;
  }

  .news-hit:hover {
    background: var(--js-fill-hover);
  }

  .news-hit:focus-visible {
    outline: 2px solid var(--js-stroke-focus);
    outline-offset: -2px;
  }

  .news-tx {
    align-content: start;
    display: grid;
    gap: var(--js-space-1);
    min-width: 0;
    pointer-events: none;
    position: relative;
    z-index: 1;
  }

  .news-hl {
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 3;
    line-clamp: 3;
    color: var(--js-fg-strong);
    display: -webkit-box;
    font: var(--js-type-body-strong);
    font-weight: var(--js-weight-semibold);
    line-height: 1.32;
    margin: 0;
    overflow: hidden;
    overflow-wrap: anywhere;
  }

  .is-lead .news-hl {
    font-size: var(--js-text-subtitle);
    line-height: 1.28;
  }

  .is-related .news-hl {
    -webkit-line-clamp: 2;
    line-clamp: 2;
    color: var(--js-fg);
    font: var(--js-type-body);
    font-weight: 500;
  }

  .is-read .news-hl {
    color: var(--js-fg-subtle);
  }

  .news-ft {
    align-items: center;
    color: var(--js-fg-subtle);
    display: flex;
    font: var(--js-type-caption);
    gap: var(--js-space-2);
    min-height: var(--js-control-sm);
  }

  .news-ft > * {
    flex: 0 0 auto;
  }

  .news-why {
    align-items: center;
    color: var(--js-fg-muted);
    display: inline-flex;
    flex: 0 1 auto;
    gap: 3px;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .news-why.is-new {
    color: var(--js-fg-accent);
  }

  .news-chip,
  .news-dots {
    pointer-events: auto;
    position: relative;
  }

  .news-chip {
    background: var(--js-fill-control);
    border: 0;
    border-radius: var(--js-radius-full);
    color: var(--js-fg);
    cursor: pointer;
    font: var(--js-type-caption);
    font-weight: var(--js-weight-semibold);
    height: 20px;
    min-width: var(--js-target-min);
    padding: 0 7px;
  }

  .news-chip:hover {
    background: var(--js-fill-hover);
    color: var(--js-fg-strong);
  }

  .news-dots {
    background: transparent;
    border: 0;
    border-radius: var(--js-radius-md);
    color: var(--js-fg-subtle);
    cursor: pointer;
    display: grid;
    height: var(--js-control-md);
    margin-left: auto;
    padding: 0;
    place-items: center;
    width: var(--js-control-md);
  }

  .news-dots:hover,
  .news-dots[aria-expanded='true'] {
    background: var(--js-fill-hover);
    color: var(--js-fg-strong);
  }

  .news-chip:focus-visible,
  .news-dots:focus-visible {
    outline: 2px solid var(--js-stroke-focus);
    outline-offset: 1px;
  }

  .is-related .news-ft {
    min-height: 22px;
  }

  .news-th {
    border-radius: var(--js-radius-lg);
    height: 76px;
    overflow: hidden;
    pointer-events: none;
    position: relative;
    width: 76px;
    z-index: 1;
  }

  .is-lead .news-th {
    height: 92px;
    width: 92px;
  }

  .is-secondary .news-th {
    height: 64px;
    width: 64px;
  }

  @media (forced-colors: active) {
    .news-hit:focus-visible {
      outline-color: Highlight;
    }

    .news-chip {
      border: 1px solid CanvasText;
    }

    .news-dots[aria-expanded='true'] {
      forced-color-adjust: none;
      background: Highlight;
      color: HighlightText;
    }
  }
</style>
