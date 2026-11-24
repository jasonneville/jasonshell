<script lang="ts">
  import type { Snippet } from 'svelte';
  import type { HTMLButtonAttributes } from 'svelte/elements';
  import MaterialSymbolIcon from '../components/icons/MaterialSymbolIcon.svelte';
  import type { MaterialSymbolIconName } from '../components/icons/materialSymbolIcons';
  import Spinner from './Spinner.svelte';
  import Tooltip from './Tooltip.svelte';
  import { mergeProps } from './mergeProps';

  interface Props extends Omit<HTMLButtonAttributes, 'class'> {
    variant?: 'primary' | 'secondary' | 'ghost' | 'danger';
    size?: 'sm' | 'md' | 'lg';
    icon?: MaterialSymbolIconName;
    /** Working: stays focusable, ignores activation, exposes aria-busy. */
    busy?: boolean;
    tooltip?: string;
    tooltipDescribes?: boolean;
    iconOnly?: boolean;
    class?: string;
    element?: HTMLButtonElement | null | undefined;
    children?: Snippet;
  }
  let {
    variant = 'secondary',
    size = 'md',
    icon,
    busy = false,
    tooltip = '',
    tooltipDescribes = true,
    iconOnly = false,
    class: className,
    element = $bindable(),
    type = 'button',
    disabled = false,
    onclick,
    children,
    ...rest
  }: Props = $props();

  function handleClick(event: MouseEvent & { currentTarget: EventTarget & HTMLButtonElement }) {
    if (busy) {
      event.preventDefault();
      event.stopPropagation();
      return;
    }
    onclick?.(event);
  }
</script>

<Tooltip text={tooltip} describes={tooltipDescribes}>
  {#snippet trigger(props)}
    <button
      {...mergeProps(props, rest)}
      bind:this={element}
      class={['js-button', iconOnly && 'js-button--icon', className]}
      data-variant={variant}
      data-size={size}
      {type}
      {disabled}
      aria-busy={busy || undefined}
      aria-disabled={busy || rest['aria-disabled']}
      onclick={handleClick}
    >
      {#if busy}
        <Spinner />
      {:else if icon}
        <MaterialSymbolIcon name={icon} />
      {/if}
      {#if !iconOnly || !(busy || icon)}{@render children?.()}{/if}
    </button>
  {/snippet}
</Tooltip>

<style>
  /* Global, single-class specificity: a surface class can always override layout. */
  :global(.js-button) {
    align-items: center;
    background: var(--js-fill-control);
    border: 1px solid var(--js-stroke);
    border-radius: var(--js-radius-sm);
    color: var(--js-fg);
    display: inline-flex;
    flex: 0 0 auto;
    font: var(--js-type-body);
    gap: var(--js-space-1-5);
    justify-content: center;
    max-width: 100%;
    min-height: max(var(--js-target-min), var(--js-control-md));
    min-width: var(--js-target-min);
    padding: 0 var(--js-space-3);
    text-align: center;
    white-space: nowrap;
  }
  :global(.js-button:where([data-size='sm'])) { min-height: var(--js-control-sm); padding: 0 var(--js-space-2); }
  :global(.js-button:where([data-size='lg'])) { min-height: var(--js-control-lg); padding: 0 var(--js-space-4); }
  :global(.js-button--icon),
  :global(.js-button--icon:where([data-size])) { aspect-ratio: 1; padding: 0; }

  :global(.js-button:where(:hover)) { background: var(--js-fill-hover); }
  :global(.js-button:where(:active)) { background: var(--js-fill-pressed); }

  :global(.js-button:where([data-variant='primary'])) {
    background: var(--js-fill-accent);
    border-color: transparent;
    color: var(--js-fg-on-accent);
    font-weight: var(--js-weight-semibold);
  }
  :global(.js-button:where([data-variant='primary']:hover)) { background: var(--js-fill-accent-hover); }
  :global(.js-button:where([data-variant='primary']:active)) { background: var(--js-fill-accent-pressed); }

  :global(.js-button:where([data-variant='ghost'])) { background: transparent; border-color: transparent; }
  :global(.js-button:where([data-variant='ghost']:hover)) { background: var(--js-fill-hover); }
  :global(.js-button:where([data-variant='ghost']:active)) { background: var(--js-fill-pressed); }

  :global(.js-button:where([data-variant='danger'])) {
    background: var(--js-fill-danger);
    border-color: var(--js-stroke-danger);
    color: var(--js-color-error-text);
  }
  :global(.js-button:where([data-variant='danger']:hover)) { background: var(--js-fill-danger-hover); }
  :global(.js-button:where([data-variant='danger']:active)) { background: var(--js-fill-danger-pressed); }

  :global(.js-button:where([data-variant='primary']:is([aria-pressed='true'], [aria-expanded='true']))) { background: var(--js-fill-accent-pressed); }

  :global(.js-button:where(:not([data-variant='primary'])[aria-pressed='true'])),
  :global(.js-button:where(:not([data-variant='primary'])[aria-expanded='true'])) {
    background: var(--js-fill-selected);
    border-color: var(--js-stroke-accent);
  }

  :global(.js-button:where(:disabled)),
  :global(.js-button:where([aria-disabled='true'])) { cursor: default; opacity: 0.65; }
  :global(.js-button:where([aria-busy='true'])) { cursor: progress; opacity: 0.8; }
  :global(.js-button:where(:disabled:is(:hover, :active))) { background: var(--js-fill-control); }
  :global(.js-button:where([data-variant='ghost']:disabled)) { background: transparent; }
  :global(.js-button:where([data-variant='primary']:disabled)) { background: var(--js-fill-control); border-color: var(--js-stroke); color: var(--js-fg-muted); }
  :global(.js-button:where([data-variant='danger']:disabled)) { background: var(--js-fill-danger); }

  @media (prefers-contrast: more), (forced-colors: active) {
    :global(.js-button),
    :global(.js-button:where([data-variant])) { border-color: ButtonText; }
    :global(.js-button:where([data-variant='primary'])) { border-color: Highlight; }
    :global(.js-button:where(:is(:hover, :active, [aria-pressed='true'], [aria-expanded='true']):not(:disabled))) { color: var(--js-fg-on-hover); }
    :global(.js-button:where(:disabled)),
    :global(.js-button:where([data-variant]:disabled)) { background: Canvas; border-color: GrayText; color: GrayText; opacity: 1; }
  }
  @media (forced-colors: active) {
    :global(.js-button:where([data-variant='primary']:not(:disabled))),
    :global(.js-button:where(:is(:hover, :active, [aria-pressed='true'], [aria-expanded='true']):not(:disabled))) { forced-color-adjust: none; }
  }
</style>
