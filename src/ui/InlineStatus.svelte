<script lang="ts">
  import type { Snippet } from 'svelte';
  import type { HTMLAttributes } from 'svelte/elements';
  import Spinner from './Spinner.svelte';

  interface Props extends Omit<HTMLAttributes<HTMLDivElement>, 'class'> {
    tone?: 'neutral' | 'info' | 'loading' | 'success' | 'warning' | 'error';
    class?: string;
    actions?: Snippet;
    children?: Snippet;
  }
  let { tone = 'neutral', role, class: className, actions, children, ...rest }: Props = $props();
  let liveRole = $derived(role ?? (tone === 'error' ? 'alert' : 'status'));
</script>

<div {...rest} class={['js-inline-status', className]} data-tone={tone} role={liveRole}>
  {#if tone === 'loading'}<Spinner />{/if}
  <span class="js-inline-status__text">{@render children?.()}</span>
  {#if actions}<span class="js-inline-status__actions">{@render actions()}</span>{/if}
</div>

<style>
  .js-inline-status {
    align-items: center;
    background: var(--js-fill-control);
    border: 1px solid var(--js-stroke);
    border-radius: var(--js-radius-sm);
    color: var(--js-fg);
    display: flex;
    flex-wrap: wrap;
    font: var(--js-type-caption);
    gap: var(--js-space-2);
    min-width: 0;
    overflow-wrap: anywhere;
    padding: var(--js-space-1-5) var(--js-space-2);
    user-select: text;
  }
  .js-inline-status__text { flex: 1 1 auto; min-width: 0; }
  .js-inline-status__actions { display: flex; gap: var(--js-space-1); }
  .js-inline-status[data-tone='neutral'],
  .js-inline-status[data-tone='loading'] { background: transparent; border-color: transparent; color: var(--js-fg-muted); padding-inline: 0; }
  .js-inline-status[data-tone='info'] { background: var(--js-color-info); }
  .js-inline-status[data-tone='success'] { background: var(--js-color-success); border-color: var(--js-color-success-border); }
  .js-inline-status[data-tone='warning'] { background: var(--js-color-warning); border-color: var(--js-color-warning-border); }
  .js-inline-status[data-tone='error'] { background: var(--js-color-error); border-color: var(--js-color-error-border); color: var(--js-color-error-text); }
  @media (prefers-contrast: more), (forced-colors: active) {
    .js-inline-status[data-tone] { background: Canvas; border-color: CanvasText; color: CanvasText; padding-inline: var(--js-space-2); }
  }
</style>
