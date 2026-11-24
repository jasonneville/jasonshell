<script lang="ts">
  import type { Snippet } from 'svelte';

  interface Props {
    id: string;
    label?: string;
    hint?: string;
    error?: string;
    class?: string;
    children: Snippet;
  }
  let { id, label, hint, error, class: className, children }: Props = $props();
</script>

{#if label || hint || error}
  <div class={['js-field', className]}>
    {#if label}<label class="js-field__label" for={id}>{label}</label>{/if}
    {@render children()}
    {#if hint}<p class="js-field__hint" id={`${id}-hint`}>{hint}</p>{/if}
    {#if error}<p class="js-field__error" id={`${id}-error`} role="alert">{error}</p>{/if}
  </div>
{:else}
  {@render children()}
{/if}

<style>
  .js-field { display: grid; gap: var(--js-space-1); min-width: 0; }
  .js-field__label { color: var(--js-fg-muted); font: var(--js-type-caption); font-weight: var(--js-weight-semibold); }
  .js-field__hint,
  .js-field__error { font: var(--js-type-caption); margin: 0; }
  .js-field__hint { color: var(--js-fg-muted); }
  .js-field__error { color: var(--js-fg-danger); }
</style>
