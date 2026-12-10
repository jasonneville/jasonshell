<script lang="ts">
  import { tick } from 'svelte';
  import type { PanelLayout } from '../../features/island/panelLayout';
  import { clockText, offlineBannerText, sectionHeadingName, updatedText } from '../../features/island/newsFormat';
  import { NEWS_TOPIC_LABELS, isNewsTopicId, type NewsStory, type NewsTopic } from '../../features/island/newsModel';
  import { homeTopicSections, localLeads, rankForYou, topicLeads, topStories, type RankedStory, type VisibleCluster } from '../../features/island/newsRank';
  import NewsClusterCard from './NewsClusterCard.svelte';
  import NewsFollowing from './NewsFollowing.svelte';
  import NewsFullCoverage from './NewsFullCoverage.svelte';
  import NewsIcon from './NewsIcon.svelte';
  import NewsReader from './NewsReader.svelte';
  import NewsStoryMenu, { type NewsMenuAction } from './NewsStoryMenu.svelte';
  import NewsStoryRow from './NewsStoryRow.svelte';
  import type { NewsController } from './newsController.svelte';
  import { moveRowFocus, newsShortcut, rovingIndex, stepHit } from './newsKeys';
  import { HOME_FOR_YOU, TOP_PILL_LIMIT, buildHome, coverageOf, pinRanking, pinThrough, sectionPills, type NewsSectionId } from './newsView';

  // The News tab of the island panel (docs/plans/island-news-tab.md sections 3 and 4; visual source of truth
  // docs/mockups/island-news-tab-final.html). Header (date, "Updated 12:40", Refresh), the section pills (a tablist with
  // automatic activation), the feed tabpanel (Home in 1, 2 or 3 columns by tier with sticky column labels, For you, Following,
  // Local and topic sections) with its loading / offline / failed / empty states, Full coverage, the ⋮ story menu, one toast
  // with Undo, one polite live region and the R1 reader (morphs out of the clicked row). Every request and write goes through
  // `controller` (Rust owns the network and the `news` section); nothing here renders HTML from data.
  //
  // Esc ladder (plan 3.11), innermost first, each step preventing the default so the surface does nothing: the story menu,
  // the reader's text options, the reader, Full coverage. Otherwise Escape falls through and the surface hides the panel.
  interface Props {
    controller: NewsController;
    layout: PanelLayout;
    /** The panel is open (timers run only while open on the News tab; the surface owns them). */
    open: boolean;
  }
  let { controller, layout, open }: Props = $props();

  type Shown = NewsSectionId | 'top';

  const uid = $props.id();
  const feedId = `${uid}-feed`;
  const pillId = (id: string) => `${uid}-pill-${id}`;

  let root: HTMLElement | undefined = $state();
  let scroller: HTMLElement | undefined = $state();
  let readerLayer: HTMLElement | undefined = $state();
  let readerView: ReturnType<typeof NewsReader> | undefined = $state();

  let section = $state<Shown>('home');
  let coverage = $state<{ id: string; opener: HTMLElement | null } | null>(null);
  let menu = $state<{ story: NewsStory; anchor: HTMLButtonElement } | null>(null);
  let reader = $state<{ story: NewsStory; opener: HTMLElement | null } | null>(null);
  let morph = $state<'clip' | 'fade' | null>(null);
  let closing = false;
  /** Home's For you rows through the acted one keep their place after More / Fewer (plan 3.7). */
  let homePin = $state.raw<string[]>([]);
  /** The last focused control outside the toast: where focus goes back after Undo. */
  let lastFocus: HTMLElement | null = null;

  const news = $derived(controller.state);
  const status = $derived(controller.status);
  const stories = $derived(controller.stories);
  const region = $derived(controller.localRegion);
  const rankAt = $derived(controller.rankAt);
  const pills = $derived(sectionPills(news, region));
  const activePill = $derived<NewsSectionId>(section !== 'top' && pills.some((pill) => pill.id === section) ? section : 'home');
  const shown = $derived<Shown>(section === 'top' ? 'top' : activePill);
  const pillsDisabled = $derived(status === 'loading' || status === 'failed');
  const ready = $derived(status === 'ready' || status === 'offline' || (status === 'empty' && shown === 'following'));

  const home = $derived(ready && shown === 'home' ? buildHome(stories, news, rankAt, region !== null) : null);
  const homeForYou = $derived.by((): RankedStory[] => {
    if (!home) return [];
    if (homePin.length === 0) return home.forYou;
    const exclude = new Set(home.top.map((entry) => entry.cluster.id));
    const ranked = rankForYou(stories, news, rankAt, { limit: 30, excludeClusterIds: exclude });
    return pinRanking(ranked, homePin).slice(0, Math.max(HOME_FOR_YOU, homePin.length));
  });
  // Topic sections skip every cluster Home shows above, the pinned For you head included (no repeat after More / Fewer).
  const homeTopics = $derived.by(() => {
    if (!home) return [];
    if (homePin.length === 0) return home.topics;
    const taken = new Set([...home.top.map((entry) => entry.cluster.id), ...homeForYou.map((row) => row.cluster.id)]);
    return homeTopicSections(stories, news, rankAt, { excludeClusterIds: taken });
  });
  const topList = $derived(ready && shown === 'top' ? topStories(stories, news, rankAt, TOP_PILL_LIMIT) : []);
  const topicList = $derived(ready && isNewsTopicId(shown) ? topicLeads(stories, news, shown, rankAt, 30) : []);
  const localList = $derived(ready && shown === 'local' ? localLeads(stories, news) : []);
  const coverageData = $derived(coverage ? coverageOf(stories, news, coverage.id) : null);
  const coverageShown = $derived(coverage !== null && coverageData !== null);
  const readerShown = $derived(reader !== null && controller.article !== null);

  const dateText = $derived(new Date(controller.now).toLocaleDateString(undefined, { weekday: 'short', day: 'numeric', month: 'short' }));
  const updated = $derived(
    controller.refreshing ? 'Updating…'
      : status === 'offline' && controller.updatedMs ? `Offline · saved ${clockText(controller.updatedMs)}`
        : controller.updatedMs ? updatedText(controller.updatedMs) : ''
  );
  const failedText = $derived(
    controller.error === 'offline' ? "You're offline and there are no saved stories yet. News loads again when you're connected."
      : controller.error === 'timeout' ? 'The news sources took too long to answer. Try again in a moment.'
        : 'The news sources sent an answer the panel could not use. Try again in a moment.'
  );

  const reduced = () => typeof matchMedia === 'function' && matchMedia('(prefers-reduced-motion: reduce)').matches;
  const topicName = (topic: NewsTopic) => NEWS_TOPIC_LABELS[topic];

  // Leaving the News tab with the reader open closes it: its dwell and read signals are sent and the controller's reader
  // state (which also stops the carousel digit keys) is gone before the tab unmounts.
  $effect(() => () => {
    if (controller.readerOpen) controller.closeReader();
  });

  // ---------------------------------------------------------------------------------------------- sections
  function selectSection(next: Shown, focus: boolean) {
    section = next;
    coverage = null;
    menu = null;
    homePin = [];
    controller.clearPin();
    if (scroller) scroller.scrollTop = 0;
    if (!focus) return;
    const pill = next === 'top' ? 'home' : next;
    void tick().then(() => {
      const button = document.getElementById(pillId(pill));
      button?.focus({ preventScroll: true });
      button?.scrollIntoView?.({ block: 'nearest', inline: 'nearest' });
    });
  }

  function pillKey(event: KeyboardEvent, index: number) {
    const next = rovingIndex(event.key, index, pills.length);
    if (next === null) return;
    event.preventDefault();
    selectSection(pills[next].id, true);
  }

  // ---------------------------------------------------------------------------------------------- menu
  function toggleMenu(story: NewsStory, anchor: HTMLButtonElement) {
    if (menu?.story.id === story.id) closeMenu(true);
    else menu = { story, anchor };
  }

  function closeMenu(refocus: boolean) {
    const anchor = menu?.anchor ?? null;
    menu = null;
    if (refocus && anchor?.isConnected) anchor.focus({ preventScroll: true });
  }

  function menuAction(action: NewsMenuAction) {
    if (!menu) return;
    const { story, anchor } = menu;
    menu = null;
    if ((action === 'more' || action === 'fewer') && home) {
      const pinned = pinThrough(homeForYou, story.clusterId || story.id);
      if (pinned.length) homePin = pinned;
    }
    lastFocus = anchor;
    if (action === 'more') controller.moreLike(story);
    else if (action === 'fewer') controller.fewerLike(story);
    else if (action === 'copy') controller.copyLink(story);
    else controller.hideOutlet(story.outletId);
    void tick().then(() => {
      if (action === 'hide') {
        // The row is gone: focus Undo (or the feed when no toast came up).
        const undo = root?.querySelector<HTMLElement>('[data-testid="news-toast"] button');
        (undo ?? feedFallback())?.focus({ preventScroll: true });
      } else if (anchor.isConnected) anchor.focus({ preventScroll: true });
      else feedFallback()?.focus({ preventScroll: true });
    });
  }

  // ---------------------------------------------------------------------------------------------- full coverage
  function openCoverage(clusterId: string, opener: HTMLElement) {
    menu = null;
    coverage = { id: clusterId, opener };
  }

  function closeCoverage() {
    const opener = coverage?.opener ?? null;
    coverage = null;
    menu = null;
    void tick().then(() => (opener?.isConnected ? opener : feedFallback())?.focus({ preventScroll: true }));
  }

  // ---------------------------------------------------------------------------------------------- reader
  /** The rect of `element` as clip-path insets of the News area. */
  function insetOf(element: Element | null): string | null {
    if (!root || !element) return null;
    const area = root.getBoundingClientRect();
    const box = element.getBoundingClientRect();
    if (box.width <= 0 || box.height <= 0) return null;
    const px = (value: number) => `${Math.max(0, Math.round(value))}px`;
    return `${px(box.top - area.top)} ${px(area.right - box.right)} ${px(area.bottom - box.bottom)} ${px(box.left - area.left)}`;
  }

  const rowBox = (hit: HTMLElement | null) => hit?.closest('article, li, .news-hero') ?? hit;

  function animateIn(from: HTMLElement | null) {
    const layer = readerLayer;
    const inset = from ? insetOf(rowBox(from)) : null;
    morph = reduced() || !inset ? 'fade' : 'clip';
    if (!layer || typeof layer.animate !== 'function') return;
    if (morph === 'fade') layer.animate([{ opacity: 0 }, { opacity: 1 }], { duration: 120, easing: 'linear' });
    else layer.animate([{ clipPath: `inset(${inset} round 12px)` }, { clipPath: 'inset(0px 0px 0px 0px round 0px)' }], { duration: 380, easing: 'cubic-bezier(.2,.8,.2,1)' });
  }

  function openStory(story: NewsStory, from: HTMLElement) {
    menu = null;
    if (reader) return;
    reader = { story, opener: from };
    controller.openReader(story);
    void tick().then(() => animateIn(from));
  }

  /** Up next opens with a fade, not the morph; focus goes to Back (the reader remounts for the new story). */
  function openNext(next: NewsStory) {
    if (!reader) return;
    controller.closeReader();
    controller.openReader(next);
    reader = { story: next, opener: findHit(next.id) };
    void tick().then(() => animateIn(null));
  }

  /** The visible row button of a story in the feed or Full coverage (never one under the hidden feed). */
  function findHit(id: string): HTMLElement | null {
    const hits = root?.querySelectorAll<HTMLElement>(`.news-main [data-hit-id="${id}"]`) ?? [];
    return [...hits].find((hit) => !hit.closest('[hidden]')) ?? null;
  }

  function rowTarget(story: NewsStory, opener: HTMLElement | null): HTMLElement | null {
    // The opener counts only while it still is this story's button (a keyed cluster card can hand its lead row to another story).
    if (opener?.isConnected && opener.dataset.hitId === story.id && !readerLayer?.contains(opener) && !opener.closest('[hidden]')) return opener;
    return findHit(story.id);
  }

  /** Where focus goes when its control is gone: Full coverage while open, else the feed tabpanel. */
  function feedFallback(): HTMLElement | null {
    return (coverageShown ? root?.querySelector<HTMLElement>('[data-testid="news-full-coverage"]') : null) ?? scroller ?? null;
  }

  /** Back, Esc or Back to News: the reverse clip into the row (a fade under reduced motion), then focus that row's button. */
  function closeReader() {
    if (!reader || closing) return;
    closing = true;
    const { story, opener } = reader;
    const target = rowTarget(story, opener);
    let done = false;
    const finish = () => {
      if (done) return;
      done = true;
      closing = false;
      controller.closeReader();
      reader = null;
      morph = null;
      void tick().then(() => {
        const back = rowTarget(story, target) ?? feedFallback();
        back?.focus({ preventScroll: true });
        back?.scrollIntoView?.({ block: 'nearest' });
      });
    };
    const layer = readerLayer;
    if (!layer || typeof layer.animate !== 'function') return finish();
    target?.scrollIntoView?.({ block: 'nearest' });
    const inset = target ? insetOf(rowBox(target)) : null;
    const animation = reduced() || !inset
      ? layer.animate([{ opacity: 1 }, { opacity: 0 }], { duration: 120, easing: 'linear', fill: 'forwards' })
      : layer.animate([{ clipPath: 'inset(0px 0px 0px 0px round 0px)' }, { clipPath: `inset(${inset} round 12px)` }], { duration: 300, easing: 'cubic-bezier(.4,0,.2,1)', fill: 'forwards' });
    animation.onfinish = finish;
    // A hidden window may not advance its animations: the timer backs up onfinish.
    setTimeout(finish, (reduced() || !inset ? 120 : 300) + 60);
  }

  // ---------------------------------------------------------------------------------------------- Esc ladder + toast
  function onEscape(event: KeyboardEvent) {
    if (event.key !== 'Escape' || event.defaultPrevented) return;
    if (menu) {
      event.preventDefault();
      closeMenu(true);
    } else if (readerShown && readerView?.escape()) {
      event.preventDefault();
    } else if (readerShown) {
      event.preventDefault();
      closeReader();
    } else if (coverageShown) {
      event.preventDefault();
      closeCoverage();
    }
  }

  // ---------------------------------------------------------------------------------------------- letter shortcuts (P3-D1)
  /** j/k row hits, m the focused row's menu, r refresh, [ / ] section pills. Idle while a menu, the reader (text options too) is open. */
  function onShortcut(event: KeyboardEvent) {
    if (!open || menu || reader || readerShown) return;
    const action = newsShortcut(event);
    if (!action) return;
    if (action === 'refresh') {
      event.preventDefault();
      if (!controller.refreshing) controller.refresh();
    } else if (action === 'pill-prev' || action === 'pill-next') {
      if (pillsDisabled || pills.length === 0) return;
      event.preventDefault();
      const at = pills.findIndex((pill) => pill.id === activePill);
      selectSection(pills[(at + (action === 'pill-next' ? 1 : pills.length - 1)) % pills.length].id, true);
    } else if (action === 'menu') {
      const row = (document.activeElement as HTMLElement | null)?.closest<HTMLElement>('[data-story-id]');
      const anchor = row?.querySelector<HTMLButtonElement>('[data-menu-for]');
      const story = stories.find((entry) => entry.id === row?.dataset.storyId);
      if (!row || !anchor || !story || !root?.contains(row) || row.closest('[hidden], [inert]')) return;
      event.preventDefault();
      toggleMenu(story, anchor);
    } else {
      const next = stepHit(root, document.activeElement, action === 'next' ? 1 : -1);
      if (!next) return;
      event.preventDefault();
      next.focus({ preventScroll: true });
      next.scrollIntoView?.({ block: 'nearest' });
    }
  }

  function undo() {
    const back = lastFocus;
    controller.undo();
    void tick().then(() => (back?.isConnected && !back.closest('[inert]') ? back : feedFallback())?.focus({ preventScroll: true }));
  }

  function trackFocus(event: FocusEvent) {
    const target = event.target as HTMLElement | null;
    if (target && !target.closest('[data-testid="news-toast"]')) lastFocus = target;
  }
</script>

<svelte:window onkeydowncapture={onEscape} onkeydown={onShortcut} />

{#snippet heading(id: Shown, label: string, sub: string, idAttr: string)}
  <h3 class="news-sh" id={idAttr}>
    <button type="button" aria-label={sectionHeadingName(label)} onclick={() => selectSection(id, true)}>{label}<NewsIcon name="right" size={14} /></button>
    {#if sub}<span class="news-sh-sub">{sub}</span>{/if}
  </h3>
{/snippet}

{#snippet title(label: string, sub: string, idAttr: string)}
  <h3 class="news-sh is-static" id={idAttr}><span>{label}</span>{#if sub}<span class="news-sh-sub">{sub}</span>{/if}</h3>
{/snippet}

{#snippet forYouRow(row: RankedStory)}
  <NewsStoryRow {controller} story={row.story} reason={row.reason} sources={row.cluster.outletCount} menuOpen={menu?.story.id === row.story.id} onopen={openStory} onmenu={toggleMenu} onchip={(story, trigger) => openCoverage(story.clusterId || story.id, trigger)} />
{/snippet}

{#snippet clusterOrRow(cluster: VisibleCluster)}
  {#if cluster.members.length > 1}
    <NewsClusterCard {controller} {cluster} menuFor={menu?.story.id ?? null} onopen={openStory} onmenu={toggleMenu} oncoverage={openCoverage} />
  {:else}
    <NewsStoryRow {controller} story={cluster.lead} menuOpen={menu?.story.id === cluster.lead.id} onopen={openStory} onmenu={toggleMenu} />
  {/if}
{/snippet}

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div
  class="island-news"
  data-testid="island-news"
  data-tier={layout.tier}
  data-open={open || undefined}
  data-feed-state={status}
  data-section={shown}
  bind:this={root}
  onfocusin={trackFocus}
>
  <div class="news-main" inert={readerShown}>
    {#if coverageShown && coverageData}
      <NewsFullCoverage {controller} coverage={coverageData} menuFor={menu?.story.id ?? null} onback={closeCoverage} onopen={openStory} onmenu={toggleMenu} />
    {/if}
    <!-- The feed stays mounted (hidden) under Full coverage, so its scroll position and the opener survive the round trip. -->
    <div class="news-feedview" hidden={coverageShown}>
      <div class="news-head" data-testid="news-header">
        <p class="news-date">{dateText}</p>
        <span class="news-up" data-testid="news-updated">{updated}</span>
        <span class="news-sp"></span>
        <button
          type="button"
          class={['news-ib', controller.refreshing && 'is-spinning']}
          aria-label="Refresh stories"
          aria-disabled={controller.refreshing || undefined}
          onclick={() => { if (!controller.refreshing) controller.refresh(); }}
        ><NewsIcon name="refresh" /></button>
      </div>

      <div class="news-pills-wrap">
        <div class="news-pills" role="tablist" aria-label="News sections">
          {#each pills as pill, index (pill.id)}
            <button
              type="button"
              role="tab"
              id={pillId(pill.id)}
              aria-controls={feedId}
              aria-selected={activePill === pill.id}
              tabindex={activePill === pill.id ? 0 : -1}
              disabled={pillsDisabled}
              onclick={() => selectSection(pill.id, false)}
              onkeydown={(event) => pillKey(event, index)}
            >{pill.label}</button>
          {/each}
        </div>
      </div>

      <div
        class="news-scroll"
        role="tabpanel"
        id={feedId}
        aria-labelledby={pillId(activePill)}
        aria-busy={status === 'loading' || undefined}
        tabindex="-1"
        data-testid="news-feed"
        bind:this={scroller}
        onkeydown={(event) => moveRowFocus(event, scroller)}
      >
        {#if status === 'loading'}
          <div class="news-loading" data-testid="news-loading">
            <span class="news-sr">Loading stories</span>
            {#each [0, 1, 2, 3, 4] as index (index)}
              <div class="news-sk-row" aria-hidden="true">
                <div>
                  <span class="news-skel" style:width="40%" style:height="10px"></span>
                  <span class="news-skel" style:width={`${92 - index * 6}%`}></span>
                  <span class="news-skel" style:width={`${70 - index * 4}%`}></span>
                  <span class="news-skel" style:width="24%" style:height="10px"></span>
                </div>
                <span class="news-skel news-sk-th"></span>
              </div>
            {/each}
          </div>
        {:else if status === 'failed'}
          <div class="news-state" data-testid="news-failed">
            <span class="news-state-ico"><NewsIcon name="wifioff" size={22} /></span>
            <h3>Can't load the news</h3>
            <p>{failedText}</p>
            <button type="button" class="news-pb is-primary" onclick={() => controller.refresh()}>Try again</button>
          </div>
        {:else if status === 'empty' && shown !== 'following'}
          <div class="news-state" data-testid="news-empty">
            <span class="news-state-ico"><NewsIcon name="filter" size={22} /></span>
            <h3>No stories to show</h3>
            <p>{news.hiddenOutlets.length ? 'Every source is hidden. Show some sources again to fill your feed.' : 'Your sources have no stories right now. Try again later.'}</p>
            <div class="news-state-row">
              <button type="button" class="news-pb is-primary" onclick={() => { controller.showAllSources(); selectSection('home', true); }}>Show all sources</button>
              <button type="button" class="news-pb" onclick={() => selectSection('following', true)}>Choose sources</button>
            </div>
          </div>
        {:else}
          {#if status === 'offline'}
            <div class="news-banner" data-testid="news-offline">
              <NewsIcon name="wifioff" size={14} />
              <span>{offlineBannerText(controller.updatedMs ?? 0)}</span>
              <button type="button" class="news-pb" onclick={() => controller.refresh()}>Retry</button>
            </div>
          {/if}

          {#if shown === 'home' && home}
            <div class="news-cols" data-testid="news-home">
              <div class="news-col">
                <section class="news-sec" aria-labelledby={`${uid}-h-top`}>
                  {@render heading('top', 'Top stories', '', `${uid}-h-top`)}
                  {#each home.top as entry (entry.cluster.id)}
                    <NewsClusterCard {controller} cluster={entry.cluster} menuFor={menu?.story.id ?? null} onopen={openStory} onmenu={toggleMenu} oncoverage={openCoverage} />
                  {/each}
                </section>
              </div>
              <div class="news-col">
                {#if homeForYou.length}
                  <section class="news-sec" aria-labelledby={`${uid}-h-foryou`}>
                    {@render heading('foryou', 'For you', 'Based on your reading', `${uid}-h-foryou`)}
                    {#each homeForYou as row (row.cluster.id)}{@render forYouRow(row)}{/each}
                  </section>
                {/if}
                {#if home.local.length && region}
                  <section class="news-sec" aria-labelledby={`${uid}-h-local`}>
                    {@render heading('local', 'Local', region, `${uid}-h-local`)}
                    {#each home.local as cluster (cluster.id)}
                      <NewsStoryRow {controller} story={cluster.lead} variant="secondary" menuOpen={menu?.story.id === cluster.lead.id} onopen={openStory} onmenu={toggleMenu} />
                    {/each}
                  </section>
                {/if}
              </div>
              <div class="news-col">
                {#each homeTopics.filter((entry) => entry.leads.length > 0) as entry (entry.topic)}
                  <section class="news-sec" aria-labelledby={`${uid}-h-${entry.topic}`}>
                    {@render heading(entry.topic, topicName(entry.topic), '', `${uid}-h-${entry.topic}`)}
                    {#each entry.leads as cluster (cluster.id)}
                      <NewsStoryRow {controller} story={cluster.lead} variant="secondary" sources={cluster.outletCount} menuOpen={menu?.story.id === cluster.lead.id} onopen={openStory} onmenu={toggleMenu} onchip={(story, trigger) => openCoverage(cluster.id, trigger)} />
                    {/each}
                  </section>
                {/each}
              </div>
            </div>
          {:else if shown === 'top'}
            <section class="news-sec" aria-labelledby={`${uid}-h-top`}>
              {@render title('Top stories', 'The same for everyone', `${uid}-h-top`)}
              {#each topList as entry (entry.cluster.id)}
                <NewsClusterCard {controller} cluster={entry.cluster} menuFor={menu?.story.id ?? null} onopen={openStory} onmenu={toggleMenu} oncoverage={openCoverage} />
              {/each}
            </section>
          {:else if shown === 'foryou'}
            <section class="news-sec" aria-labelledby={`${uid}-h-foryou`}>
              {@render title('For you', 'Based on your reading', `${uid}-h-foryou`)}
              {#each controller.forYou as row (row.cluster.id)}{@render forYouRow(row)}{:else}<p class="news-note">Nothing new for you right now.</p>{/each}
            </section>
          {:else if shown === 'following'}
            <NewsFollowing {controller} />
          {:else if shown === 'local'}
            <section class="news-sec" aria-labelledby={`${uid}-h-local`}>
              {@render title('Local', region ? `${region} · your default Weather city` : '', `${uid}-h-local`)}
              {#each localList as cluster (cluster.id)}
                <NewsStoryRow {controller} story={cluster.lead} menuOpen={menu?.story.id === cluster.lead.id} onopen={openStory} onmenu={toggleMenu} />
              {:else}<p class="news-note">No local stories right now.</p>{/each}
            </section>
          {:else if isNewsTopicId(shown)}
            {@const followed = news.followed.includes(shown)}
            <section class="news-sec" aria-labelledby={`${uid}-h-topic`}>
              <div class="news-topich">
                <h3 id={`${uid}-h-topic`}>{topicName(shown)}</h3>
                <button type="button" class="news-tchip" aria-pressed={followed} onclick={() => (followed ? controller.unfollow(shown) : controller.follow(shown))}>
                  <NewsIcon name={followed ? 'check' : 'plus'} size={12} />{followed ? 'Following' : 'Follow'}
                </button>
              </div>
              {#each topicList as cluster (cluster.id)}{@render clusterOrRow(cluster)}{:else}<p class="news-note">No {topicName(shown)} stories from your sources right now.</p>{/each}
            </section>
          {/if}
        {/if}
      </div>
    </div>
  </div>

  {#if readerShown && reader}
    <div class="news-reader-layer" data-testid="news-reader-layer" data-morph={morph ?? undefined} bind:this={readerLayer}>
      {#key reader.story.id}
        <NewsReader
          bind:this={readerView}
          {controller}
          story={reader.story}
          view={controller.article}
          showWidth={layout.tier !== 'compact'}
          onclose={closeReader}
          onupnext={openNext}
        />
      {/key}
    </div>
  {/if}

  {#if menu && open && root}
    <NewsStoryMenu story={menu.story} outletName={controller.outletName(menu.story.outletId)} anchor={menu.anchor} bounds={root} onaction={menuAction} onclose={closeMenu} />
  {/if}

  {#if controller.toast}
    {#key controller.toast.id}
      <!-- svelte-ignore a11y_no_static_element_interactions -->
      <div
        class="news-toast"
        data-testid="news-toast"
        onmouseenter={() => controller.pauseToast()}
        onmouseleave={() => controller.resumeToast()}
        onfocusin={() => controller.pauseToast()}
        onfocusout={() => controller.resumeToast()}
      >
        <span>{controller.toast.message}</span>
        {#if controller.toast.undo || controller.toast.undoCall}<button type="button" class="news-undo" onclick={undo}>Undo</button>{/if}
      </div>
    {/key}
  {/if}

  <div class="news-sr" role="status" aria-live="polite" data-testid="news-live">{controller.announcement}</div>
</div>

<style>
  /* The News area spans the pane edge to edge (the tabpanel's side padding is undone) and down to the panel's bottom edge,
     so the feed, Full coverage and the reader scroll the full width; each part pads itself (16px, 20px from medium). */
  .island-news {
    display: flex;
    flex: 1 1 auto;
    flex-direction: column;
    margin: 0 calc(var(--js-space-4) * -1) calc(var(--js-space-3) * -1);
    min-height: 0;
    min-width: 0;
    position: relative;
  }

  .news-main,
  .news-feedview {
    display: flex;
    flex: 1 1 auto;
    flex-direction: column;
    min-height: 0;
  }

  .news-feedview[hidden] {
    display: none;
  }

  .news-sr {
    clip-path: inset(50%);
    height: 1px;
    overflow: hidden;
    position: absolute;
    white-space: nowrap;
    width: 1px;
  }

  /* ---- header */
  .news-head {
    align-items: center;
    display: flex;
    flex: 0 0 auto;
    gap: var(--js-space-2);
    padding: var(--js-space-1-5) var(--js-space-4) 0;
  }

  .news-date {
    color: var(--js-fg-strong);
    font: var(--js-type-subtitle);
    font-weight: var(--js-weight-semibold);
    margin: 0;
    white-space: nowrap;
  }

  .news-up {
    color: var(--js-fg-subtle);
    font: var(--js-type-caption);
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .news-sp {
    flex: 1 1 auto;
  }

  .news-ib {
    align-items: center;
    background: transparent;
    border: 0;
    border-radius: var(--js-radius-md);
    color: var(--js-fg-muted);
    cursor: pointer;
    display: inline-grid;
    flex: 0 0 auto;
    height: var(--js-control-lg);
    justify-items: center;
    padding: 0;
    width: var(--js-control-lg);
  }

  .news-ib:hover {
    background: var(--js-fill-hover);
    color: var(--js-fg-strong);
  }

  .news-ib[aria-disabled='true'] {
    background: transparent;
    cursor: default;
    opacity: 0.4;
  }

  .news-ib.is-spinning :global(svg) {
    animation: news-spin var(--js-duration-spin) linear infinite;
  }

  @keyframes news-spin {
    to {
      transform: rotate(360deg);
    }
  }

  /* ---- pills */
  .news-pills-wrap {
    flex: 0 0 auto;
    position: relative;
  }

  /* The edge fade that hints at more pills: a page-coloured shadow (UI gradients are not used). */
  .news-pills-wrap::after {
    bottom: 10px;
    box-shadow: -6px 0 12px 8px var(--js-surface-flyout);
    content: '';
    pointer-events: none;
    position: absolute;
    right: -2px;
    top: 8px;
    width: 2px;
  }

  .news-pills {
    display: flex;
    gap: var(--js-space-1-5);
    overflow-x: auto;
    padding: var(--js-space-2) var(--js-space-6) 10px var(--js-space-4);
    scrollbar-width: none;
  }

  .news-pills::-webkit-scrollbar {
    display: none;
  }

  .news-pills button {
    background: transparent;
    border: 1px solid var(--js-stroke-soft);
    border-radius: var(--js-radius-full);
    color: var(--js-fg);
    cursor: pointer;
    flex: 0 0 auto;
    font: var(--js-type-caption);
    height: var(--js-control-md);
    padding: 0 var(--js-space-3);
  }

  .news-pills button:hover {
    background: var(--js-fill-hover);
  }

  .news-pills button[aria-selected='true'] {
    background: var(--js-fill-accent);
    border-color: transparent;
    color: var(--js-fg-on-accent);
    font-weight: var(--js-weight-semibold);
  }

  .news-pills button:disabled {
    cursor: default;
    opacity: 0.5;
  }

  .news-pills button:focus-visible,
  .news-ib:focus-visible {
    outline: 2px solid var(--js-stroke-focus);
    outline-offset: 1px;
  }

  /* ---- feed */
  .news-scroll {
    flex: 1 1 auto;
    min-height: 0;
    overflow: auto;
    overscroll-behavior: contain;
    padding: 0 var(--js-space-4) var(--js-space-6);
    position: relative;
    scrollbar-color: var(--js-fill-control) transparent;
    scrollbar-width: thin;
  }

  .news-scroll:focus {
    outline: none;
  }

  .news-scroll:focus-visible {
    outline: 2px solid var(--js-stroke-focus);
    outline-offset: -2px;
  }

  .news-col {
    min-width: 0;
    position: relative;
  }

  .news-sec {
    position: relative;
  }

  .news-sh {
    align-items: baseline;
    display: flex;
    gap: var(--js-space-2);
    margin: 14px 0 var(--js-space-0-5);
    min-width: 0;
    position: relative;
  }

  .news-col:first-child > .news-sec:first-child > .news-sh,
  .news-scroll > .news-sec:first-child > .news-sh,
  .news-banner + .news-sec > .news-sh {
    margin-top: var(--js-space-1);
  }

  .news-sh button,
  .news-sh.is-static > span:first-child {
    align-items: center;
    background: transparent;
    border: 0;
    border-radius: var(--js-radius-md);
    color: var(--js-fg-strong);
    display: inline-flex;
    flex: 0 0 auto;
    font: var(--js-type-subtitle);
    font-weight: var(--js-weight-semibold);
    gap: var(--js-space-0-5);
    padding: var(--js-space-0-5) var(--js-space-1) var(--js-space-0-5) 0;
  }

  .news-sh button {
    cursor: pointer;
  }

  .news-sh button :global(svg) {
    color: var(--js-fg-subtle);
  }

  .news-sh button:hover :global(svg) {
    color: var(--js-fg-strong);
  }

  .news-sh button:focus-visible {
    outline: 2px solid var(--js-stroke-focus);
    outline-offset: 1px;
  }

  .news-sh-sub {
    color: var(--js-fg-subtle);
    font: var(--js-type-caption);
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .news-sh + :global(.news-row),
  .news-sh + :global(.news-cluster),
  .news-topich + :global(.news-row),
  .news-topich + :global(.news-cluster) {
    border-top: 0;
  }

  .news-topich {
    align-items: center;
    display: flex;
    gap: var(--js-space-2);
    justify-content: space-between;
    margin: var(--js-space-1) 0 var(--js-space-0-5);
  }

  .news-topich h3 {
    color: var(--js-fg-strong);
    font: var(--js-type-subtitle);
    font-weight: var(--js-weight-semibold);
    margin: 0;
  }

  .news-note {
    color: var(--js-fg-subtle);
    font: var(--js-type-caption);
    margin: var(--js-space-2) 0;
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
    flex: 0 0 auto;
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

  .news-tchip[aria-pressed='true'] {
    background: var(--js-fill-selected);
    border-color: var(--js-stroke-accent);
    color: var(--js-fg-strong);
  }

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
  .news-undo:focus-visible {
    outline: 2px solid var(--js-stroke-focus);
    outline-offset: 1px;
  }

  /* ---- states */
  .news-state {
    color: var(--js-fg-muted);
    display: grid;
    gap: var(--js-space-2);
    justify-items: center;
    padding: 56px var(--js-space-6) var(--js-space-6);
    text-align: center;
  }

  .news-state-ico {
    background: var(--js-fill-control);
    border-radius: var(--js-radius-full);
    color: var(--js-fg-muted);
    display: grid;
    height: 48px;
    margin-bottom: var(--js-space-1);
    place-items: center;
    width: 48px;
  }

  .news-state h3 {
    color: var(--js-fg-strong);
    font: var(--js-type-subtitle);
    font-weight: var(--js-weight-semibold);
    margin: 0;
  }

  .news-state p {
    font: var(--js-type-body);
    margin: 0 0 var(--js-space-2);
    max-width: 280px;
  }

  .news-state-row {
    display: flex;
    flex-wrap: wrap;
    gap: var(--js-space-2);
    justify-content: center;
  }

  .news-banner {
    align-items: center;
    background: color-mix(in srgb, var(--js-fill-accent) 14%, transparent);
    border-radius: var(--js-radius-md);
    color: var(--js-fg);
    display: flex;
    font: var(--js-type-caption);
    gap: var(--js-space-2);
    margin: var(--js-space-0-5) 0 var(--js-space-1-5);
    padding: var(--js-space-2) 10px;
  }

  .news-banner > span {
    flex: 1 1 auto;
    min-width: 0;
  }

  .news-banner .news-pb {
    height: 26px;
  }

  .news-sk-row {
    border-top: 1px solid var(--js-stroke-soft);
    display: grid;
    gap: var(--js-space-3);
    grid-template-columns: minmax(0, 1fr) 76px;
    padding: var(--js-space-3) 0;
  }

  .news-sk-row:first-of-type {
    border-top: 0;
  }

  .news-sk-row > div {
    align-content: start;
    display: grid;
    gap: 7px;
  }

  .news-skel {
    animation: news-pulse var(--js-duration-pulse) var(--js-ease-standard) infinite alternate;
    background: var(--js-fill-control);
    border-radius: var(--js-radius-sm);
    display: block;
    height: 13px;
  }

  .news-sk-th {
    border-radius: var(--js-radius-lg);
    height: 76px;
    width: 76px;
  }

  @keyframes news-pulse {
    to {
      opacity: 0.45;
    }
  }

  /* ---- reader layer, toast */
  .news-reader-layer {
    inset: 0;
    position: absolute;
    z-index: 10;
  }

  .news-toast {
    align-items: center;
    animation: news-rise var(--js-duration-slow) var(--js-ease-decelerate);
    background: color-mix(in srgb, var(--js-surface-flyout) 88%, var(--js-fg-strong));
    border: 1px solid var(--js-stroke-soft);
    border-radius: var(--js-radius-lg);
    bottom: var(--js-space-3);
    box-shadow: var(--js-elevation-3);
    color: var(--js-fg-strong);
    display: flex;
    font: var(--js-type-body);
    gap: var(--js-space-3);
    left: var(--js-space-3);
    min-height: 44px;
    padding: var(--js-space-1-5) var(--js-space-1-5) var(--js-space-1-5) 14px;
    position: absolute;
    right: var(--js-space-3);
    z-index: 40;
  }

  .news-toast > span {
    flex: 1 1 auto;
    min-width: 0;
  }

  .news-undo {
    background: transparent;
    border: 0;
    border-radius: var(--js-radius-md);
    color: var(--js-fg-accent);
    cursor: pointer;
    flex: 0 0 auto;
    font: var(--js-type-body);
    font-weight: var(--js-weight-semibold);
    height: var(--js-control-lg);
    padding: 0 var(--js-space-3);
  }

  .news-undo:hover {
    background: var(--js-fill-hover);
  }

  @keyframes news-rise {
    from {
      opacity: 0;
      transform: translateY(8px);
    }
  }

  /* ---- tiers: content width (the panel's island container) */
  @container island (min-width: 518px) {
    .news-head {
      padding-inline: var(--js-space-5);
    }

    .news-pills {
      padding-left: var(--js-space-5);
    }

    .news-scroll {
      padding-inline: var(--js-space-5);
    }
  }

  @container island (min-width: 678px) {
    .island-news {
      margin-inline: calc(var(--js-space-5) * -1);
    }

    .news-cols {
      align-items: start;
      column-gap: 28px;
      display: grid;
      grid-template-columns: minmax(0, 1.2fr) minmax(0, 1fr);
      grid-template-rows: auto 1fr;
    }

    .news-col:nth-child(1) {
      grid-row: 1 / span 2;
    }

    .news-col:nth-child(2),
    .news-col:nth-child(3) {
      border-left: 1px solid var(--js-stroke-soft);
      grid-column: 2;
      margin-left: -28px;
      padding-left: 28px;
    }

    /* G4 column labels: the first heading of each column sticks as a compact uppercase label. */
    .news-col:nth-child(-n + 2) > .news-sec:first-child > .news-sh {
      background: var(--js-surface-flyout);
      border-bottom: 1px solid var(--js-stroke-soft);
      margin: 0 0 var(--js-space-0-5);
      padding: var(--js-space-2) 0 var(--js-space-1-5);
      position: sticky;
      top: 0;
      z-index: 3;
    }

    .news-col:nth-child(-n + 2) > .news-sec:first-child > .news-sh button {
      font: var(--js-type-caption);
      font-weight: var(--js-weight-semibold);
      letter-spacing: 0.07em;
      text-transform: uppercase;
    }
  }

  @container island (min-width: 1038px) {
    .news-cols {
      grid-template-columns: minmax(0, 1.25fr) minmax(0, 1fr) minmax(0, 1fr);
      grid-template-rows: auto;
    }

    .news-col:nth-child(1) {
      grid-row: auto;
    }

    .news-col:nth-child(3) {
      grid-column: 3;
    }

    .news-col:nth-child(3) > .news-sec:first-child > .news-sh {
      background: var(--js-surface-flyout);
      border-bottom: 1px solid var(--js-stroke-soft);
      margin: 0 0 var(--js-space-0-5);
      padding: var(--js-space-2) 0 var(--js-space-1-5);
      position: sticky;
      top: 0;
      z-index: 3;
    }

    .news-col:nth-child(3) > .news-sec:first-child > .news-sh button {
      font: var(--js-type-caption);
      font-weight: var(--js-weight-semibold);
      letter-spacing: 0.07em;
      text-transform: uppercase;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .news-skel,
    .news-toast,
    .news-ib.is-spinning :global(svg) {
      animation: none;
    }
  }

  @media (forced-colors: active) {
    .news-pills button,
    .news-tchip,
    .news-pb,
    .news-toast,
    .news-banner {
      border: 1px solid CanvasText;
    }

    .news-pills-wrap::after {
      display: none;
    }

    .news-pills button[aria-selected='true'],
    .news-tchip[aria-pressed='true'],
    .news-pb.is-primary {
      forced-color-adjust: none;
      background: Highlight;
      color: HighlightText;
    }

    .news-pills button:disabled {
      color: GrayText;
    }

    .news-skel {
      background: GrayText;
      forced-color-adjust: none;
    }
  }
</style>
