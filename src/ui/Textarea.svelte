<script lang="ts">
  import type { HTMLTextareaAttributes } from 'svelte/elements';
  import Field from './Field.svelte';

  interface Props extends Omit<HTMLTextareaAttributes, 'class'> {
    label?: string;
    hint?: string;
    error?: string;
    mono?: boolean;
    class?: string;
    element?: HTMLTextAreaElement | null | undefined;
  }
  const uid = $props.id();
  let {
    label, hint, error, mono = false, id = uid, class: className, rows = 3,
    value = $bindable(), element = $bindable(), 'aria-describedby': describedBy, 'aria-invalid': invalid, ...rest
  }: Props = $props();
  let description = $derived([describedBy, hint && `${id}-hint`, error && `${id}-error`].filter(Boolean).join(' ') || undefined);
</script>

<Field id={id ?? uid} {label} {hint} {error}>
  <textarea
    {...rest}
    {id}
    {rows}
    bind:this={element}
    bind:value
    class={['js-textarea', mono && 'js-textarea--mono', className]}
    aria-describedby={description}
    aria-invalid={error ? 'true' : invalid}
  ></textarea>
</Field>

<style>
  /* Global, single-class specificity: a surface class can always override layout. */
  :global(.js-textarea) {
    background: var(--js-surface-sunken);
    border: 1px solid var(--js-stroke);
    border-radius: var(--js-radius-sm);
    color: var(--js-fg);
    font: var(--js-type-body);
    min-height: var(--js-control-lg);
    min-width: 0;
    padding: var(--js-space-1) var(--js-space-2);
    resize: vertical;
    width: 100%;
  }
  :global(.js-textarea--mono) { font-family: var(--js-font-mono); }
  :global(.js-textarea::placeholder) { color: var(--js-fg-subtle); }
  :global(.js-textarea:where(:hover:not(:disabled))),
  :global(.js-textarea:where(:focus)) { border-color: var(--js-stroke-accent); }
  :global(.js-textarea:where([aria-invalid='true'])) { border-color: var(--js-stroke-danger); }
  :global(.js-textarea:where(:disabled)) { opacity: 0.5; }
  @media (forced-colors: active) {
    :global(.js-textarea) { border-color: CanvasText; }
    :global(.js-textarea:where(:disabled)) { border-color: GrayText; color: GrayText; opacity: 1; }
  }
</style>
