<script lang="ts">
  import { clusterAriaName, coverageAriaName } from '../../features/island/newsFormat';
  import type { NewsStory } from '../../features/island/newsModel';
  import type { VisibleCluster } from '../../features/island/newsRank';
  import NewsIcon from './NewsIcon.svelte';
  import NewsStoryRow from './NewsStoryRow.svelte';
  import type { NewsController } from './newsController.svelte';

  // NewsClusterCard (plan 3.4): the lead story at the large size, up to two related rows behind a left rule (a list named
  // "More coverage") and a "Full coverage" pill button, hidden when only one source covers the story.
  interface Props {
    controller: NewsController;
    cluster: VisibleCluster;
    menuFor: string | null;
    onopen: (story: NewsStory, from: HTMLElement) => void;
    onmenu: (story: NewsStory, trigger: HTMLButtonElement) => void;
    oncoverage: (clusterId: string, trigger: HTMLButtonElement) => void;
  }
  let { controller, cluster, menuFor, onopen, onmenu, oncoverage }: Props = $props();

  const related = $derived(cluster.members.filter((story) => story.id !== cluster.lead.id).slice(0, 2));
</script>

<section class="news-cluster" data-testid="news-cluster" aria-label={clusterAriaName(cluster.lead.title)}>
  <NewsStoryRow {controller} story={cluster.lead} variant="lead" menuOpen={menuFor === cluster.lead.id} {onopen} {onmenu} />
  {#if related.length}
    <ul class="news-related" aria-label="More coverage">
      {#each related as story (story.id)}
        <li><NewsStoryRow {controller} {story} variant="related" menuOpen={menuFor === story.id} {onopen} {onmenu} /></li>
      {/each}
    </ul>
  {/if}
  {#if cluster.outletCount > 1}
    <button type="button" class="news-fc" data-testid="news-full-coverage-button" aria-label={coverageAriaName(cluster.outletCount)} onclick={(event) => oncoverage(cluster.id, event.currentTarget)}>
      <NewsIcon name="layers" size={14} /><span aria-hidden="true">Full coverage</span>
    </button>
  {/if}
</section>

<style>
  .news-cluster {
    border-top: 1px solid var(--js-stroke-soft);
    padding: var(--js-space-0-5) 0 10px;
    position: relative;
  }

  .news-related {
    border-left: 2px solid var(--js-stroke-soft);
    list-style: none;
    margin: calc(var(--js-space-1) * -1) 0 0 var(--js-space-0-5);
    padding: 0 0 0 var(--js-space-3);
  }

  .news-fc {
    align-items: center;
    background: transparent;
    border: 1px solid var(--js-stroke-soft);
    border-radius: var(--js-radius-full);
    color: var(--js-fg);
    cursor: pointer;
    display: inline-flex;
    font: var(--js-type-caption);
    gap: var(--js-space-1-5);
    height: var(--js-control-md);
    margin: var(--js-space-2) 0 0;
    padding: 0 var(--js-space-3) 0 10px;
    position: relative;
  }

  .news-fc:hover {
    background: var(--js-fill-hover);
    color: var(--js-fg-strong);
  }

  .news-fc:focus-visible {
    outline: 2px solid var(--js-stroke-focus);
    outline-offset: 1px;
  }

  @media (forced-colors: active) {
    .news-fc {
      border-color: CanvasText;
    }
  }
</style>
