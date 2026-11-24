<script lang="ts">
  import type { HTMLAttributes } from 'svelte/elements';

  interface Props extends Omit<HTMLAttributes<HTMLDivElement>, 'class'> {
    lines?: number;
    /** CSS height of each bar. */
    height?: string;
    class?: string;
  }
  let { lines = 1, height = '12px', class: className, ...rest }: Props = $props();
</script>

<!-- Decorative: pair with a status message for assistive tech. -->
<div {...rest} class={['js-skeleton', className]} aria-hidden="true" style:--js-skeleton-height={height}>
  {#each { length: lines }, index (index)}<span class="js-skeleton__bar"></span>{/each}
</div>

<style>
  /* The delay keeps fast loads from flashing a placeholder. */
  .js-skeleton {
    animation: js-skeleton-in var(--js-duration-slow) var(--js-ease-standard) var(--js-duration-slow) both;
    display: grid;
    gap: var(--js-space-2);
    min-width: 0;
  }
  .js-skeleton__bar {
    animation: js-skeleton-pulse var(--js-duration-pulse) var(--js-ease-standard) infinite alternate;
    background: var(--js-fill-control);
    border-radius: var(--js-radius-sm);
    display: block;
    height: var(--js-skeleton-height);
  }
  .js-skeleton__bar:last-child:not(:only-child) { width: 64%; }
  @keyframes js-skeleton-in { from { opacity: 0; } }
  @keyframes js-skeleton-pulse { to { opacity: 0.45; } }
  @media (prefers-reduced-motion: reduce) {
    .js-skeleton,
    .js-skeleton__bar { animation: none; }
  }
  @media (forced-colors: active) {
    .js-skeleton__bar { background: GrayText; forced-color-adjust: none; opacity: 0.5; }
  }
</style>
