<script lang="ts">
  import { ageText } from '../../features/island/newsFormat';
  import { storyMs, type NewsStory, type ReaderSize, type ReaderWidth } from '../../features/island/newsModel';
  import NewsArt from './NewsArt.svelte';
  import NewsIcon from './NewsIcon.svelte';
  import NewsReaderTextMenu, { READER_SIZE_OPTIONS, READER_WIDTH_OPTIONS } from './NewsReaderTextMenu.svelte';
  import NewsSource from './NewsSource.svelte';
  import type { ArticleView, NewsController } from './newsController.svelte';
  import type { NewsBlock } from './newsView';

  // NewsReader (R1, plan 3.9): the in-panel article reader, an overlay over the News area (the carousel header stays usable).
  // The tab owns opening and closing (the clip-path morph, focus return, the Esc ladder); this component draws the bar (Back,
  // the title once collapsed, Aa, Open in browser, the progress line), the parallax hero, the head, "In short", the typed
  // body blocks (never HTML), the end block and the loading / unsupported / paywall / error states. It never traps focus.
  interface Props {
    controller: NewsController;
    story: NewsStory;
    view: ArticleView | null;
    /** Line width applies from the medium tier up. */
    showWidth: boolean;
    onclose: () => void;
    onupnext: (story: NewsStory) => void;
  }
  let { controller, story, view, showWidth, onclose, onupnext }: Props = $props();

  const uid = $props.id();
  const titleId = `${uid}-title`;
  const summaryId = `${uid}-short`;
  let backButton: HTMLButtonElement | undefined = $state();
  let aaButton: HTMLButtonElement | undefined = $state();
  let scroller: HTMLElement | undefined = $state();
  let textMenu = $state(false);
  let summaryOpen = $state(true);
  let feedback = $state<'more' | 'less' | null>(null);
  let scrollY = $state(0);
  let progress = $state(0);

  const status = $derived(view?.status ?? 'loading');
  const article = $derived(view?.article ?? null);
  const reader = $derived(controller.state.reader);
  const fontPx = $derived(READER_SIZE_OPTIONS.find((option) => option.id === reader.size)?.px ?? 17);
  const widthPx = $derived(READER_WIDTH_OPTIONS.find((option) => option.id === reader.width)?.px ?? 620);
  const heroId = $derived(article?.heroImageId ?? story.imageId);
  const title = $derived(article?.title || story.title);
  const byline = $derived.by(() => {
    const parts: string[] = [];
    const by = article?.byline?.trim();
    if (by) parts.push(/^by\s/i.test(by) ? by : `By ${by}`);
    parts.push(ageText(article?.publishedMs ?? storyMs(story), controller.now));
    if (article) parts.push(`${article.readMinutes} min read`);
    return parts.join(' · ');
  });
  const firstParagraph = $derived(article?.blocks.find((block) => block.kind === 'paragraph') ?? null);
  const next = $derived(status === 'ok' ? controller.upNext(story.id) : null);
  const errorText = $derived(
    view?.error === 'offline' ? "You're offline. Check your connection and try again."
      : view?.error === 'timeout' ? `${story.outletName} took too long to answer.`
        : view?.error === 'notFound' ? 'This story is no longer in the feed.'
          : `${story.outletName} sent a page the reader can't use.`
  );

  /** Focus Back (on open and when Up next replaces the story). */
  export function focusBack() {
    backButton?.focus({ preventScroll: true });
  }

  /** Esc step 2: close the text options and focus Aa. True when it handled the key. */
  export function escape(): boolean {
    if (!textMenu) return false;
    closeTextMenu(true);
    return true;
  }

  function closeTextMenu(refocus: boolean) {
    textMenu = false;
    if (refocus) aaButton?.focus({ preventScroll: true });
  }

  function onscroll() {
    if (!scroller) return;
    const y = scroller.scrollTop;
    scrollY = Math.min(y, 260);
    const room = scroller.scrollHeight - scroller.clientHeight;
    progress = room > 0 ? Math.round(Math.min(1, y / room) * 100) : 0;
    if (status === 'ok') controller.setReaderProgress(progress);
  }

  function more() {
    if (feedback === 'more') return;
    feedback = 'more';
    controller.readerMore(story);
  }

  function less() {
    if (feedback === 'less') return;
    feedback = 'less';
    controller.readerLess(story);
  }

  const focusOnMount = (button: HTMLButtonElement) => {
    button.focus({ preventScroll: true });
  };
</script>

{#snippet spans(block: Extract<NewsBlock, { kind: 'paragraph' }>)}
  {#each block.spans as span, index (index)}
    {#if span.kind === 'em'}<em>{span.text}</em>{:else if span.kind === 'strong'}<strong>{span.text}</strong>{:else if span.kind === 'link'}<span class="news-rd-link">{span.text}</span>{#if span.host}<span class="news-rd-host">{` (${span.host})`}</span>{/if}{:else}{span.text}{/if}
  {/each}
{/snippet}

{#snippet head()}
  <NewsSource {controller} outletId={story.outletId} name={story.outletName} />
  <h1 class="news-rd-h1" id={titleId}>{title}</h1>
{/snippet}

{#snippet actions(primary: 'back' | 'retry')}
  <div class="news-rd-row">
    {#if primary === 'retry'}
      <button type="button" class="news-pb is-primary" onclick={() => controller.retryArticle()}>Try again</button>
    {:else}
      <button type="button" class="news-pb is-primary" onclick={onclose}>Back to stories</button>
    {/if}
    <button type="button" class="news-pb" onclick={() => controller.openOriginal(story)}><NewsIcon name="ext" size={12} />Open in browser</button>
  </div>
{/snippet}

<div
  class="news-reader"
  role="region"
  aria-labelledby={titleId}
  data-testid="news-reader"
  data-status={status}
  style:--news-fs={`${fontPx}px`}
  style:--news-mw={`${widthPx}px`}
  style:--news-sy={scrollY}
>
  <div class={['news-rd-bar', scrollY > 150 && 'is-solid']} data-testid="news-reader-bar">
    <button type="button" class="news-ib" aria-label="Back to News" bind:this={backButton} onclick={onclose} {@attach focusOnMount}><NewsIcon name="left" size={18} /></button>
    <span class="news-rd-bt" aria-hidden="true">{title}</span>
    <button
      type="button"
      class="news-ib is-aa"
      aria-label="Text options"
      aria-haspopup="dialog"
      aria-expanded={textMenu}
      bind:this={aaButton}
      onclick={() => (textMenu ? closeTextMenu(false) : (textMenu = true))}
    >Aa</button>
    <button type="button" class="news-ib" aria-label="Open in browser" onclick={() => controller.openOriginal(story)}><NewsIcon name="ext" /></button>
    <div class="news-rd-prog" role="progressbar" aria-label="Reading progress" aria-valuemin="0" aria-valuemax="100" aria-valuenow={progress} style:--news-p={progress / 100}><i></i></div>
  </div>

  {#if textMenu}
    <NewsReaderTextMenu
      size={reader.size}
      width={reader.width}
      {showWidth}
      anchor={aaButton}
      onsize={(size: ReaderSize) => controller.setReader({ size })}
      onwidth={(width: ReaderWidth) => controller.setReader({ width })}
      onclose={closeTextMenu}
    />
  {/if}

  <div class="news-rd-scroll" bind:this={scroller} {onscroll}>
    {#if status === 'loading'}
      <div class="news-rd-hero is-loading" aria-hidden="true"><span class="news-skel"></span></div>
      <div class="news-rd-in" aria-busy="true">
        <span class="news-sr">Loading the story</span>
        {@render head()}
        <div class="news-rd-skel" aria-hidden="true">
          {#each [96, 88, 92, 60, 0, 94, 90, 85, 40] as width, index (index)}
            {#if width}<span class="news-skel" style:width={`${width}%`}></span>{:else}<span class="news-skel-gap"></span>{/if}
          {/each}
        </div>
      </div>
    {:else}
      <div class="news-rd-hero" data-testid="news-reader-hero">
        <span class="news-rd-art"><NewsArt {controller} imageId={heroId} topic={story.topic} seed={story.id} glyph={22} /></span>
        <i class="news-rd-wash" aria-hidden="true"></i>
      </div>
      <div class="news-rd-in">
        {@render head()}
        {#if status !== 'unsupported' && status !== 'error'}
          <div class="news-rd-by">{byline}</div>
          {#if article?.dek}<p class="news-rd-dek">{article.dek}</p>{/if}
        {/if}

        {#if status === 'ok' && article}
          {#if article.summary.length}
            <div class="news-rd-short" data-testid="news-reader-summary">
              <button type="button" aria-expanded={summaryOpen} aria-controls={summaryId} onclick={() => (summaryOpen = !summaryOpen)}>
                <NewsIcon name="doc" size={14} />In short <small>from the article</small><span class="news-rd-chev"><NewsIcon name="down" size={14} /></span>
              </button>
              <ul id={summaryId} hidden={!summaryOpen}>
                {#each article.summary as line, index (index)}<li>{line}</li>{/each}
              </ul>
            </div>
          {/if}

          <div class="news-rd-body">
            {#each article.blocks as block, index (index)}
              {#if block.kind === 'paragraph'}
                <p>{@render spans(block)}</p>
              {:else if block.kind === 'heading'}
                {#if block.level === 3}<h3>{block.text}</h3>{:else}<h2>{block.text}</h2>{/if}
              {:else if block.kind === 'quote'}
                <blockquote>{block.text}</blockquote>
              {:else if block.kind === 'list'}
                {#if block.ordered}
                  <ol>{#each block.items as item, itemIndex (itemIndex)}<li>{item}</li>{/each}</ol>
                {:else}
                  <ul>{#each block.items as item, itemIndex (itemIndex)}<li>{item}</li>{/each}</ul>
                {/if}
              {:else if block.kind === 'image'}
                <figure>
                  <span class="news-rd-fig"><NewsArt {controller} imageId={block.imageId} topic={story.topic} seed={`${story.id}-${index}`} alt={block.alt} glyph={22} /></span>
                  {#if block.caption}<figcaption>{block.caption}</figcaption>{/if}
                </figure>
              {/if}
            {/each}
          </div>

          {#if article.partial}
            <div class="news-rd-partial" data-testid="news-reader-partial">
              <p>This is only the part of the story that {story.outletName} shares in its feed.</p>
              <button type="button" class="news-pb is-primary" onclick={() => controller.openOriginal(story)}><NewsIcon name="ext" size={12} />Open in browser for the full story</button>
            </div>
          {/if}

          <div class="news-rd-end" data-testid="news-reader-end">
            <p class="news-rd-srcnote">
              Text from {story.outletName}, shown in a simplified view. Photos, video and comments are on
              <button type="button" class="news-linkbtn" onclick={() => controller.openOriginal(story)}>the original page</button>.
            </p>
            <div class="news-rd-fb">
              <span class="news-rd-lbl">More stories like this in For you?</span>
              <button type="button" class="news-tchip" aria-pressed={feedback === 'more'} onclick={more}><NewsIcon name="plus" size={12} />More like this</button>
              <button type="button" class="news-tchip" aria-pressed={feedback === 'less'} onclick={less}><NewsIcon name="minus" size={12} />Less like this</button>
            </div>
            {#if next}
              <div class="news-rd-next" data-testid="news-reader-next">
                <button type="button" class="news-rd-next-hit" aria-label={`Up next: ${next.title}. ${next.outletName}`} onclick={() => onupnext(next)}></button>
                <div class="news-rd-next-tx">
                  <span class="news-rd-k">Up next</span>
                  <NewsSource {controller} outletId={next.outletId} name={next.outletName} size={12} />
                  <span class="news-rd-next-hl">{next.title}</span>
                </div>
                <span class="news-rd-next-th"><NewsArt {controller} imageId={next.imageId} topic={next.topic} seed={next.id} /></span>
              </div>
            {/if}
            <button type="button" class="news-pb news-rd-back" onclick={onclose}><NewsIcon name="left" size={12} />Back to News</button>
          </div>
        {:else if status === 'paywall'}
          {#if firstParagraph?.kind === 'paragraph'}
            <div class="news-rd-body news-rd-fade" aria-hidden="true"><p>{@render spans(firstParagraph)}</p></div>
          {/if}
          <div class="news-rd-fallback" role="status" data-testid="news-reader-fallback">
            <span class="news-rd-ico"><NewsIcon name="lock" size={20} /></span>
            <h2>{story.outletName} keeps this story for subscribers</h2>
            <p>If you subscribe, you can sign in and read it on their site.</p>
            {@render actions('back')}
          </div>
        {:else if status === 'unsupported'}
          <div class="news-rd-fallback" role="status" data-testid="news-reader-fallback">
            <span class="news-rd-ico"><NewsIcon name="doc" size={20} /></span>
            <h2>This story can't be shown here</h2>
            <p>No readable text could be found for this story from {story.outletName}. Open the original to read it.</p>
            {@render actions('back')}
          </div>
        {:else}
          <div class="news-rd-fallback" role="status" data-testid="news-reader-fallback">
            <span class="news-rd-ico"><NewsIcon name="wifioff" size={20} /></span>
            <h2>Couldn't load this story</h2>
            <p>{errorText}</p>
            {@render actions('retry')}
          </div>
        {/if}
      </div>
    {/if}
  </div>
</div>

<style>
  .news-reader {
    --news-serif: 'Iowan Old Style', Charter, Georgia, 'Times New Roman', serif;
    background: var(--js-surface-flyout);
    display: flex;
    flex-direction: column;
    inset: 0;
    position: absolute;
  }

  .news-sr {
    clip-path: inset(50%);
    height: 1px;
    overflow: hidden;
    position: absolute;
    white-space: nowrap;
    width: 1px;
  }

  /* ---- bar */
  .news-rd-bar {
    align-items: center;
    border-bottom: 1px solid transparent;
    display: flex;
    gap: var(--js-space-1);
    height: 48px;
    left: 0;
    padding: 0 var(--js-space-2);
    position: absolute;
    right: 0;
    top: 0;
    transition: background-color var(--js-duration-slow) var(--js-ease-standard), border-color var(--js-duration-slow) var(--js-ease-standard);
    z-index: 3;
  }

  .news-ib {
    align-items: center;
    background: color-mix(in srgb, black 55%, transparent);
    border: 0;
    border-radius: var(--js-radius-md);
    color: white;
    cursor: pointer;
    display: inline-grid;
    flex: 0 0 auto;
    height: var(--js-control-lg);
    justify-items: center;
    padding: 0;
    width: var(--js-control-lg);
  }

  .news-ib:hover {
    background: color-mix(in srgb, black 75%, transparent);
  }

  .news-ib.is-aa {
    font: var(--js-type-body);
    font-weight: var(--js-weight-semibold);
    padding: 0 10px;
    width: auto;
  }

  .news-ib.is-aa[aria-expanded='true'] {
    background: var(--js-fill-accent);
    color: var(--js-fg-on-accent);
  }

  .news-ib:focus-visible {
    outline: 2px solid var(--js-stroke-focus);
    outline-offset: 1px;
  }

  .news-rd-bt {
    flex: 1 1 auto;
    font: var(--js-type-body);
    font-weight: var(--js-weight-semibold);
    margin: 0 var(--js-space-1);
    min-width: 0;
    opacity: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    transform: translateY(4px);
    transition: opacity var(--js-duration-slow) var(--js-ease-standard), transform var(--js-duration-slow) var(--js-ease-decelerate);
    white-space: nowrap;
  }

  .news-rd-bar.is-solid {
    background: var(--js-surface-flyout);
    border-bottom-color: var(--js-stroke-soft);
  }

  .news-rd-bar.is-solid .news-ib {
    background: transparent;
    color: var(--js-fg);
  }

  .news-rd-bar.is-solid .news-ib:hover {
    background: var(--js-fill-hover);
  }

  .news-rd-bar.is-solid .news-ib.is-aa[aria-expanded='true'] {
    background: var(--js-fill-accent);
    color: var(--js-fg-on-accent);
  }

  .news-rd-bar.is-solid .news-rd-bt {
    opacity: 1;
    transform: none;
  }

  .news-rd-prog {
    bottom: -1px;
    height: 2px;
    left: 0;
    position: absolute;
    right: 0;
  }

  .news-rd-prog i {
    background: var(--js-fill-accent);
    display: block;
    height: 100%;
    transform: scaleX(var(--news-p, 0));
    transform-origin: 0 50%;
  }

  /* ---- scroll + hero */
  .news-rd-scroll {
    flex: 1 1 auto;
    min-height: 0;
    overflow: auto;
    overscroll-behavior: contain;
    scrollbar-color: var(--js-fill-control) transparent;
    scrollbar-width: thin;
  }

  .news-rd-hero {
    height: 220px;
    overflow: hidden;
    position: relative;
  }

  /* The hero parallaxes at 0.4x and fades over 260px of scroll (no parallax under reduced motion). */
  .news-rd-art {
    inset: 0;
    opacity: calc(1 - var(--news-sy) / 260);
    position: absolute;
    transform: translateY(calc(var(--news-sy) * 0.4px)) scale(1.06);
  }

  /* Top and bottom washes as inset shadows (UI gradients are not used): the bar's buttons on top, the page colour below. */
  .news-rd-wash {
    box-shadow: inset 0 4rem 3rem -2rem color-mix(in srgb, black 45%, transparent), inset 0 -5rem 3rem -2rem var(--js-surface-flyout);
    inset: 0;
    pointer-events: none;
    position: absolute;
  }

  .news-rd-hero.is-loading .news-skel {
    border-radius: 0;
    height: 100%;
    inset: 0;
    position: absolute;
  }

  .news-rd-in {
    margin: 0 auto;
    max-width: var(--news-mw);
    padding: 0 var(--js-space-5) 28px;
  }

  .news-rd-in > :global(.news-src) {
    margin-top: calc(var(--js-space-1-5) * -1);
    position: relative;
  }

  .news-rd-hero.is-loading + .news-rd-in > :global(.news-src) {
    margin-top: var(--js-space-3);
  }

  .news-rd-h1 {
    color: var(--js-fg-strong);
    font-family: var(--js-font-sans);
    font-size: calc(var(--news-fs) * 1.38);
    font-weight: var(--js-weight-semibold);
    letter-spacing: -0.01em;
    line-height: 1.22;
    margin: var(--js-space-2) 0 var(--js-space-1-5);
    overflow-wrap: anywhere;
  }

  .news-rd-by {
    color: var(--js-fg-subtle);
    font: var(--js-type-caption);
  }

  .news-rd-dek {
    color: var(--js-fg-muted);
    font-family: var(--news-serif);
    font-size: calc(var(--news-fs) * 1.02);
    line-height: 1.5;
    margin: 10px 0 0;
  }

  /* ---- In short */
  .news-rd-short {
    background: var(--js-fill-control);
    border: 1px solid var(--js-stroke-soft);
    border-radius: var(--js-radius-lg);
    margin: var(--js-space-4) 0 18px;
  }

  .news-rd-short > button {
    align-items: center;
    background: transparent;
    border: 0;
    border-radius: var(--js-radius-lg);
    color: var(--js-fg-strong);
    cursor: pointer;
    display: flex;
    font: var(--js-type-body);
    font-weight: var(--js-weight-semibold);
    gap: var(--js-space-2);
    height: 40px;
    padding: 0 var(--js-space-3);
    text-align: left;
    width: 100%;
  }

  .news-rd-short > button small {
    color: var(--js-fg-subtle);
    font: var(--js-type-caption);
  }

  .news-rd-chev {
    margin-left: auto;
    transition: transform var(--js-duration-slow) var(--js-ease-decelerate);
  }

  .news-rd-short > button[aria-expanded='false'] .news-rd-chev {
    transform: rotate(-90deg);
  }

  .news-rd-short > button:focus-visible {
    outline: 2px solid var(--js-stroke-focus);
    outline-offset: -2px;
  }

  .news-rd-short ul {
    color: var(--js-fg);
    display: grid;
    font-size: calc(var(--news-fs) * 0.84);
    gap: var(--js-space-1-5);
    line-height: 1.45;
    margin: 0;
    padding: 0 14px var(--js-space-3) 30px;
  }

  .news-rd-short ul[hidden] {
    display: none;
  }

  /* ---- body (typed blocks) */
  .news-rd-body p,
  .news-rd-body li {
    color: var(--js-fg);
    font-family: var(--news-serif);
    font-size: var(--news-fs);
    line-height: 1.62;
  }

  .news-rd-body p {
    margin: 0 0 1em;
  }

  .news-rd-body ul,
  .news-rd-body ol {
    margin: 0 0 1em;
    padding-left: 1.4em;
  }

  .news-rd-body h2,
  .news-rd-body h3 {
    color: var(--js-fg-strong);
    font-size: calc(var(--news-fs) * 1.05);
    font-weight: var(--js-weight-semibold);
    margin: 1.4em 0 0.5em;
  }

  .news-rd-body h3 {
    font-size: var(--news-fs);
  }

  .news-rd-body blockquote {
    border-left: 3px solid var(--js-fill-accent);
    color: var(--js-fg-strong);
    font-family: var(--news-serif);
    font-size: calc(var(--news-fs) * 1.08);
    font-style: italic;
    margin: 1.2em 0;
    padding: 2px 0 2px var(--js-space-4);
  }

  .news-rd-body figure {
    margin: 1.2em 0;
  }

  .news-rd-fig {
    aspect-ratio: 16 / 9;
    border-radius: var(--js-radius-lg);
    display: block;
    overflow: hidden;
    position: relative;
  }

  .news-rd-body figcaption {
    color: var(--js-fg-subtle);
    font: var(--js-type-caption);
    margin-top: var(--js-space-1-5);
  }

  .news-rd-link {
    color: var(--js-fg-accent);
    text-decoration: underline;
    text-underline-offset: 2px;
  }

  .news-rd-host {
    color: var(--js-fg-subtle);
    font: var(--js-type-caption);
  }

  /* Paywall: the first paragraph fades out under a page-coloured inset shadow. */
  .news-rd-fade {
    margin-top: 14px;
    max-height: 150px;
    overflow: hidden;
    position: relative;
  }

  .news-rd-fade::after {
    box-shadow: inset 0 -7rem 4rem -2rem var(--js-surface-flyout);
    content: '';
    inset: 0;
    position: absolute;
  }

  /* ---- end block */
  .news-rd-end {
    border-top: 1px solid var(--js-stroke-soft);
    display: grid;
    gap: 14px;
    margin-top: var(--js-space-6);
    padding-top: var(--js-space-4);
  }

  .news-rd-srcnote {
    color: var(--js-fg-subtle);
    font: var(--js-type-caption);
    margin: 0;
  }

  .news-linkbtn {
    background: none;
    border: 0;
    border-radius: var(--js-radius-sm);
    color: var(--js-fg-accent);
    cursor: pointer;
    font: inherit;
    padding: 0;
    text-decoration: underline;
    text-underline-offset: 2px;
  }

  .news-rd-fb {
    align-items: center;
    color: var(--js-fg-muted);
    display: flex;
    flex-wrap: wrap;
    font: var(--js-type-caption);
    gap: var(--js-space-2);
  }

  .news-rd-lbl {
    flex: 1 1 100%;
  }

  .news-tchip,
  .news-pb {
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

  .news-tchip:hover,
  .news-pb:hover {
    background: var(--js-fill-hover);
    color: var(--js-fg-strong);
  }

  .news-tchip[aria-pressed='true'],
  .news-pb.is-primary {
    background: var(--js-fill-accent);
    border-color: transparent;
    color: var(--js-fg-on-accent);
    font-weight: var(--js-weight-semibold);
  }

  .news-pb.is-primary:hover {
    background: var(--js-fill-accent-hover);
  }

  .news-tchip:focus-visible,
  .news-pb:focus-visible,
  .news-linkbtn:focus-visible,
  .news-rd-next-hit:focus-visible {
    outline: 2px solid var(--js-stroke-focus);
    outline-offset: 1px;
  }

  .news-rd-next {
    background: var(--js-fill-control);
    border-radius: var(--js-radius-lg);
    display: grid;
    gap: var(--js-space-3);
    grid-template-columns: minmax(0, 1fr) 64px;
    padding: var(--js-space-3);
    position: relative;
  }

  .news-rd-next-hit {
    background: transparent;
    border: 0;
    border-radius: inherit;
    cursor: pointer;
    inset: 0;
    padding: 0;
    position: absolute;
  }

  .news-rd-next-hit:hover {
    background: var(--js-fill-hover);
  }

  .news-rd-next-tx {
    display: grid;
    gap: var(--js-space-1);
    min-width: 0;
    pointer-events: none;
    position: relative;
  }

  .news-rd-k {
    color: var(--js-fg-subtle);
    font: var(--js-type-caption);
    font-weight: var(--js-weight-semibold);
    letter-spacing: 0.06em;
    text-transform: uppercase;
  }

  .news-rd-next-hl {
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    color: var(--js-fg);
    display: -webkit-box;
    font: var(--js-type-body);
    font-weight: 500;
    overflow: hidden;
  }

  .news-rd-next-th {
    border-radius: var(--js-radius-lg);
    height: 64px;
    overflow: hidden;
    pointer-events: none;
    position: relative;
    width: 64px;
  }

  .news-rd-back {
    justify-self: center;
  }

  /* ---- states */
  .news-rd-skel {
    display: grid;
    gap: 10px;
    margin-top: var(--js-space-4);
  }

  .news-skel {
    animation: news-reader-pulse var(--js-duration-pulse) var(--js-ease-standard) infinite alternate;
    background: var(--js-fill-control);
    border-radius: var(--js-radius-sm);
    display: block;
    height: 14px;
  }

  .news-skel-gap {
    height: 6px;
  }

  @keyframes news-reader-pulse {
    to {
      opacity: 0.45;
    }
  }

  .news-rd-fallback {
    background: var(--js-fill-control);
    border: 1px solid var(--js-stroke-soft);
    border-radius: var(--js-radius-lg);
    display: grid;
    gap: 10px;
    justify-items: start;
    margin: 18px 0 0;
    padding: 18px;
  }

  .news-rd-ico {
    background: var(--js-fill-hover);
    border-radius: var(--js-radius-full);
    color: var(--js-fg);
    display: grid;
    height: 40px;
    place-items: center;
    width: 40px;
  }

  .news-rd-fallback h2 {
    color: var(--js-fg-strong);
    font: var(--js-type-subtitle);
    font-weight: var(--js-weight-semibold);
    margin: 0;
  }

  .news-rd-fallback p {
    color: var(--js-fg-muted);
    font: var(--js-type-body);
    margin: 0;
  }

  /* Partial story: the feed's own text, with a way to the full story. */
  .news-rd-partial {
    align-items: center;
    background: var(--js-fill-control);
    border: 1px solid var(--js-stroke-soft);
    border-radius: var(--js-radius-lg);
    display: flex;
    flex-wrap: wrap;
    gap: var(--js-space-2);
    justify-content: space-between;
    margin: 18px 0 0;
    padding: 12px 14px;
  }

  .news-rd-partial p {
    color: var(--js-fg-muted);
    flex: 1 1 200px;
    font: var(--js-type-body);
    margin: 0;
  }

  .news-rd-row {
    display: flex;
    flex-wrap: wrap;
    gap: var(--js-space-2);
    margin-top: var(--js-space-1);
  }

  @container island (min-width: 518px) {
    .news-rd-hero {
      height: 260px;
    }
  }

  @container island (min-width: 1038px) {
    .news-rd-hero {
      height: 300px;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .news-rd-art {
      opacity: 1;
      transform: none;
    }

    .news-skel {
      animation: none;
    }
  }

  @media (forced-colors: active) {
    .news-rd-wash,
    .news-rd-fade::after {
      display: none;
    }

    .news-rd-bar {
      background: Canvas;
      border-bottom-color: CanvasText;
    }

    .news-ib {
      background: Canvas;
      border: 1px solid CanvasText;
      color: CanvasText;
    }

    .news-ib.is-aa[aria-expanded='true'],
    .news-rd-bar.is-solid .news-ib.is-aa[aria-expanded='true'],
    .news-tchip[aria-pressed='true'],
    .news-pb.is-primary {
      forced-color-adjust: none;
      background: Highlight;
      color: HighlightText;
    }

    .news-rd-prog i {
      forced-color-adjust: none;
      background: Highlight;
    }

    .news-rd-short,
    .news-rd-fallback,
    .news-rd-partial,
    .news-rd-next,
    .news-tchip,
    .news-pb {
      border: 1px solid CanvasText;
    }

    .news-skel {
      background: GrayText;
      forced-color-adjust: none;
    }
  }
</style>
