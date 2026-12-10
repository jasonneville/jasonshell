<script lang="ts">
  import { ageText, coverageTitle, rowAriaName } from '../../features/island/newsFormat';
  import { NEWS_TOPIC_LABELS, storyMs, type NewsStory } from '../../features/island/newsModel';
  import NewsArt from './NewsArt.svelte';
  import NewsIcon from './NewsIcon.svelte';
  import NewsSource from './NewsSource.svelte';
  import NewsStoryRow from './NewsStoryRow.svelte';
  import { moveRowFocus } from './newsKeys';
  import type { NewsCoverage } from './newsView';
  import type { NewsController } from './newsController.svelte';

  // NewsFullCoverage (plan 3.4): replaces the header, pills and feed while open. "‹ News" (named "Back to News", focused on
  // open), the title "Full coverage · N sources", a hero card for the lead, Top coverage (newest first), Timeline (oldest
  // first) and the topic's Follow toggle. From the wide tier the lists sit in two columns. Escape is step 4 of the ladder.
  interface Props {
    controller: NewsController;
    coverage: NewsCoverage;
    menuFor: string | null;
    onback: () => void;
    onopen: (story: NewsStory, from: HTMLElement) => void;
    onmenu: (story: NewsStory, trigger: HTMLButtonElement) => void;
  }
  let { controller, coverage, menuFor, onback, onopen, onmenu }: Props = $props();

  const uid = $props.id();
  const titleId = `${uid}-cov-title`;
  let scroller: HTMLElement | undefined = $state();
  const lead = $derived(coverage.lead);
  const followed = $derived(controller.state.followed.includes(coverage.topic));
  const topicName = $derived(NEWS_TOPIC_LABELS[coverage.topic]);
  const age = (story: NewsStory) => ageText(storyMs(story), controller.now);

  const focusOnMount = (button: HTMLButtonElement) => {
    button.focus({ preventScroll: true });
  };
</script>

<div class="news-covh" data-testid="news-full-coverage-header">
  <button type="button" class="news-back" aria-label="Back to News" onclick={onback} {@attach focusOnMount}><NewsIcon name="left" />News</button>
  <b id={titleId} class="news-covt">{coverageTitle(coverage.outletCount)}</b>
</div>

<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<div class="news-scroll news-cov" role="region" aria-labelledby={titleId} data-testid="news-full-coverage" bind:this={scroller} onkeydown={(event) => moveRowFocus(event, scroller)}>
  <div class="news-hero" data-story-id={lead.id}>
    <NewsArt {controller} imageId={lead.imageId} topic={lead.topic} seed={lead.id} glyph={22} />
    <i class="news-hero-wash" aria-hidden="true"></i>
    <div class="news-hero-ov">
      <NewsSource {controller} outletId={lead.outletId} name={lead.outletName} />
      <h3 class="news-hero-hl">{lead.title}</h3>
    </div>
    <button type="button" class="news-hero-hit" data-hit data-hit-id={lead.id} aria-label={rowAriaName(lead, controller.now, controller.isRead(lead.id))} onclick={(event) => onopen(lead, event.currentTarget)}></button>
  </div>

  <div class="news-cov-cols">
    <section aria-labelledby={`${uid}-top`}>
      <h3 class="news-plain" id={`${uid}-top`}>Top coverage</h3>
      {#each coverage.newest as story (story.id)}
        <NewsStoryRow {controller} {story} variant="secondary" menuOpen={menuFor === story.id} {onopen} {onmenu} />
      {/each}
    </section>
    <div>
      <section aria-labelledby={`${uid}-timeline`}>
        <h3 class="news-plain" id={`${uid}-timeline`}>Timeline</h3>
        <ol class="news-tline">
          {#each coverage.oldest as story (story.id)}
            <li class={[controller.isRead(story.id) && 'is-read']}>
              <button type="button" class="news-tl-hit" data-hit data-hit-id={story.id} aria-label={rowAriaName(story, controller.now, controller.isRead(story.id))} onclick={(event) => onopen(story, event.currentTarget)}></button>
              <span class="news-tl-time">{age(story)} · {story.outletName}</span>
              <span class="news-tl-hl">{story.title}</span>
            </li>
          {/each}
        </ol>
      </section>
      <section aria-labelledby={`${uid}-topic`}>
        <h3 class="news-plain" id={`${uid}-topic`}>Topic</h3>
        <div class="news-chips">
          <button type="button" class="news-tchip" aria-pressed={followed} onclick={() => (followed ? controller.unfollow(coverage.topic) : controller.follow(coverage.topic))}>
            <NewsIcon name={followed ? 'check' : 'plus'} size={12} />{followed ? 'Following' : 'Follow'} {topicName}
          </button>
        </div>
      </section>
    </div>
  </div>
</div>

<style>
  .news-covh {
    align-items: center;
    display: flex;
    flex: 0 0 auto;
    gap: var(--js-space-1-5);
    padding: var(--js-space-1-5) var(--js-space-3) var(--js-space-2) var(--js-space-2);
    position: relative;
  }

  .news-back {
    align-items: center;
    background: transparent;
    border: 0;
    border-radius: var(--js-radius-md);
    color: var(--js-fg);
    cursor: pointer;
    display: inline-flex;
    font: var(--js-type-body);
    gap: var(--js-space-0-5);
    height: var(--js-control-lg);
    padding: 0 10px 0 var(--js-space-1);
  }

  .news-back:hover {
    background: var(--js-fill-hover);
  }

  .news-covt {
    font: var(--js-type-subtitle);
    font-weight: var(--js-weight-semibold);
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .news-cov {
    flex: 1 1 auto;
    min-height: 0;
    overflow: auto;
    overscroll-behavior: contain;
    padding: 0 var(--js-space-4) var(--js-space-6);
    position: relative;
    scrollbar-color: var(--js-fill-control) transparent;
    scrollbar-width: thin;
  }

  @container island (min-width: 518px) {
    .news-cov {
      padding-inline: var(--js-space-5);
    }
  }

  .news-hero {
    border-radius: var(--js-radius-lg);
    height: 172px;
    margin: var(--js-space-0-5) 0 var(--js-space-1-5);
    overflow: hidden;
    position: relative;
  }

  /* The bottom wash that keeps the headline readable on any image: an inset shadow (UI gradients are not used). */
  .news-hero-wash {
    box-shadow: inset 0 -9rem 5rem -3rem color-mix(in srgb, black 82%, transparent);
    inset: 0;
    pointer-events: none;
    position: absolute;
  }

  .news-hero-ov {
    bottom: var(--js-space-3);
    display: grid;
    gap: var(--js-space-1);
    left: 14px;
    pointer-events: none;
    position: absolute;
    right: 14px;
    z-index: 1;
  }

  .news-hero-ov :global(.news-src) {
    color: color-mix(in srgb, white 82%, transparent);
  }

  .news-hero-hl {
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 3;
    line-clamp: 3;
    color: white;
    display: -webkit-box;
    font: var(--js-type-subtitle);
    font-weight: var(--js-weight-semibold);
    line-height: 1.28;
    margin: 0;
    overflow: hidden;
    overflow-wrap: anywhere;
  }

  .news-hero-hit,
  .news-tl-hit {
    background: transparent;
    border: 0;
    border-radius: inherit;
    cursor: pointer;
    inset: 0;
    margin: 0;
    padding: 0;
    position: absolute;
    z-index: 2;
  }

  .news-tl-hit {
    border-radius: var(--js-radius-md);
    inset: 0 calc(var(--js-space-2) * -1);
    z-index: 0;
  }

  .news-hero-hit:hover {
    background: color-mix(in srgb, white 6%, transparent);
  }

  .news-tl-hit:hover {
    background: var(--js-fill-hover);
  }

  .news-hero-hit:focus-visible,
  .news-tl-hit:focus-visible,
  .news-back:focus-visible,
  .news-tchip:focus-visible {
    outline: 2px solid var(--js-stroke-focus);
    outline-offset: -2px;
  }

  .news-plain {
    color: var(--js-fg-muted);
    font: var(--js-type-caption);
    font-weight: var(--js-weight-semibold);
    letter-spacing: 0.06em;
    margin: 18px 0 var(--js-space-0-5);
    text-transform: uppercase;
  }

  .news-cov-cols > section > .news-plain + :global(.news-row) {
    border-top: 0;
  }

  .news-tline {
    border-left: 2px solid var(--js-stroke-soft);
    list-style: none;
    margin: var(--js-space-1-5) 0 0;
    padding: 0 0 0 14px;
  }

  .news-tline li {
    display: grid;
    gap: var(--js-space-0-5);
    padding: var(--js-space-1-5) 0;
    position: relative;
  }

  .news-tline li::before {
    background: var(--js-fg-subtle);
    border-radius: var(--js-radius-full);
    content: '';
    height: 8px;
    left: -19px;
    position: absolute;
    top: 12px;
    width: 8px;
  }

  .news-tl-time {
    color: var(--js-fg-subtle);
    font: var(--js-type-caption);
    pointer-events: none;
    position: relative;
    z-index: 1;
  }

  .news-tl-hl {
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    color: var(--js-fg);
    display: -webkit-box;
    font: var(--js-type-body);
    font-weight: 500;
    overflow: hidden;
    pointer-events: none;
    position: relative;
    z-index: 1;
  }

  .is-read .news-tl-hl {
    color: var(--js-fg-subtle);
  }

  .news-chips {
    display: flex;
    flex-wrap: wrap;
    gap: var(--js-space-1-5);
    margin: var(--js-space-2) 0 var(--js-space-1);
  }

  .news-tchip {
    align-items: center;
    background: var(--js-fill-control);
    border: 1px solid var(--js-stroke-soft);
    border-radius: var(--js-radius-full);
    color: var(--js-fg);
    cursor: pointer;
    display: inline-flex;
    font: var(--js-type-caption);
    gap: 5px;
    height: var(--js-control-md);
    padding: 0 var(--js-space-3);
  }

  .news-tchip:hover {
    background: var(--js-fill-hover);
  }

  .news-tchip[aria-pressed='true'] {
    background: var(--js-fill-selected);
    border-color: var(--js-stroke-accent);
    color: var(--js-fg-strong);
  }

  @container island (min-width: 678px) {
    .news-cov-cols {
      display: grid;
      gap: 0 28px;
      grid-template-columns: minmax(0, 1.2fr) minmax(0, 1fr);
    }

    .news-hero {
      height: 220px;
    }
  }

  @media (forced-colors: active) {
    .news-hero-wash {
      display: none;
    }

    .news-hero-hl,
    .news-hero-ov :global(.news-src) {
      color: CanvasText;
      background: Canvas;
    }

    .news-tchip {
      border-color: CanvasText;
    }

    .news-tchip[aria-pressed='true'] {
      forced-color-adjust: none;
      background: Highlight;
      color: HighlightText;
    }

    .news-tline li::before {
      background: CanvasText;
      forced-color-adjust: none;
    }
  }
</style>
