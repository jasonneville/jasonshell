<script lang="ts">
  import { untrack, type Snippet } from 'svelte';
  import { Tooltip } from 'melt/builders';

  interface Props {
    text?: string;
    placement?: 'top' | 'bottom' | 'left' | 'right';
    openDelay?: number;
    /** False when the text only repeats the trigger's accessible name. */
    describes?: boolean;
    /** Receives the attributes to spread onto the trigger element. */
    trigger: Snippet<[Record<PropertyKey, unknown>]>;
  }
  let { text = '', placement = 'bottom', openDelay = 500, describes = true, trigger }: Props = $props();

  // Most buttons have no tooltip: build the floating machinery only once there is
  // text. The trigger itself never remounts, so focus survives text appearing.
  let builder = $state.raw<Tooltip>();
  let needed = $derived(text !== '');
  $effect.pre(() => {
    if (!needed) return;
    builder = untrack(() => new Tooltip({
      closeOnPointerDown: true,
      openDelay: () => openDelay,
      closeDelay: 40,
      floatingConfig: () => ({ computePosition: { placement } })
    }));
    return () => { builder = undefined; };
  });
  let triggerProps = $derived.by(() => {
    if (!builder) return {};
    const props: Record<PropertyKey, unknown> = { ...builder.trigger };
    if (!describes) delete props['aria-describedby'];
    return props;
  });
</script>

{@render trigger(triggerProps)}

{#if builder && text}
  <div {...builder.content} class="js-tooltip">{text}</div>
{/if}

<style>
  .js-tooltip {
    background: var(--js-surface-flyout);
    border: 1px solid var(--js-stroke);
    border-radius: var(--js-radius-sm);
    box-shadow: var(--js-elevation-2);
    color: var(--js-fg);
    font: var(--js-type-caption);
    inset: auto;
    margin: 0;
    max-width: min(18rem, calc(100vw - 8px));
    padding: var(--js-space-1) var(--js-space-2);
    text-overflow: ellipsis;
    transition:
      opacity var(--js-duration-fast) var(--js-ease-decelerate),
      overlay var(--js-duration-fast) allow-discrete,
      display var(--js-duration-fast) allow-discrete;
    white-space: nowrap;
    z-index: var(--js-z-tooltip);
  }
  .js-tooltip:not([data-open]) { opacity: 0; }
  @starting-style {
    .js-tooltip[data-open] { opacity: 0; }
  }
</style>
