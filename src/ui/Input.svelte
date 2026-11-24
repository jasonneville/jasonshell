<script lang="ts">
  import type { HTMLInputAttributes } from 'svelte/elements';
  import Field from './Field.svelte';

  interface Props extends Omit<HTMLInputAttributes, 'class' | 'size'> {
    label?: string;
    hint?: string;
    error?: string;
    size?: 'sm' | 'md' | 'lg';
    mono?: boolean;
    class?: string;
    element?: HTMLInputElement | null | undefined;
  }
  const uid = $props.id();
  let {
    label, hint, error, size = 'md', mono = false, id = uid, class: className,
    value = $bindable(), element = $bindable(), 'aria-describedby': describedBy, 'aria-invalid': invalid, ...rest
  }: Props = $props();
  let description = $derived([describedBy, hint && `${id}-hint`, error && `${id}-error`].filter(Boolean).join(' ') || undefined);
</script>

<Field id={id ?? uid} {label} {hint} {error}>
  <input
    {...rest}
    {id}
    bind:this={element}
    bind:value
    class={['js-input', mono && 'js-input--mono', className]}
    data-size={size}
    aria-describedby={description}
    aria-invalid={error ? 'true' : invalid}
  />
</Field>

<style>
  /* Global, single-class specificity: a surface class can always override layout. */
  :global(.js-input) {
    background: var(--js-surface-sunken);
    border: 1px solid var(--js-stroke);
    border-radius: var(--js-radius-sm);
    color: var(--js-fg);
    font: var(--js-type-body);
    min-height: max(var(--js-target-min), var(--js-control-md));
    min-width: 0;
    padding: 0 var(--js-space-2);
    width: 100%;
  }
  :global(.js-input:where([data-size='sm'])) { min-height: var(--js-control-sm); }
  :global(.js-input:where([data-size='lg'])) { min-height: var(--js-control-lg); }
  :global(.js-input--mono) { font-family: var(--js-font-mono); }
  :global(.js-input::placeholder) { color: var(--js-fg-subtle); }
  :global(.js-input:where(:hover:not(:disabled))) { border-color: var(--js-stroke-accent); }
  :global(.js-input:where(:focus)) { border-color: var(--js-stroke-accent); }
  :global(.js-input:where([aria-invalid='true'])) { border-color: var(--js-stroke-danger); }
  :global(.js-input:where(:disabled)) { opacity: 0.5; }
  @media (forced-colors: active) {
    :global(.js-input) { border-color: CanvasText; }
    :global(.js-input:where(:disabled)) { border-color: GrayText; color: GrayText; opacity: 1; }
  }
</style>
