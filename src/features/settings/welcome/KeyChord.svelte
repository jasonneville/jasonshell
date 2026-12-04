<script lang="ts">
  // A stored binding ("Ctrl+Space") as key chips. The text content stays the raw binding, so it reads and copies
  // exactly as the Shortcuts page stores it; an empty binding reads "Not set".
  let { binding, unset = 'Not set' }: { binding: string; unset?: string } = $props();

  const keys = $derived(binding ? binding.split('+').filter(Boolean) : []);
</script>

{#if keys.length}<span class="chord">{#each keys as key, index (index)}{#if index > 0}<span class="plus">+</span>{/if}<kbd>{key}</kbd>{/each}</span>{:else}<span class="unset">{unset}</span>{/if}

<style>
  /* Inline boxes, not flex items: the chord reads (and innerText copies) as "Ctrl+K", with no line breaks. */
  .chord {
    white-space: nowrap;
  }

  kbd {
    display: inline-block;
    background: var(--js-surface-sunken);
    border: 1px solid var(--js-color-border-soft);
    border-bottom-width: 2px;
    border-radius: var(--js-radius-sm);
    color: var(--js-fg-strong);
    font: var(--js-type-caption);
    font-family: var(--js-font-mono);
    font-weight: var(--js-weight-semibold);
    line-height: 1.4;
    padding: 0 var(--js-space-1-5);
    white-space: nowrap;
  }

  .plus {
    color: var(--js-fg-muted);
    font: var(--js-type-caption);
    margin-inline: var(--js-space-0-5);
  }

  .unset {
    color: var(--js-fg-muted);
    font: var(--js-type-caption);
    font-style: italic;
  }

  @media (forced-colors: active) {
    kbd { border-color: CanvasText; color: CanvasText; }
  }
</style>
