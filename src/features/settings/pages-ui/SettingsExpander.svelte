<script lang="ts">
  import type { Snippet } from 'svelte';
  import type { Attachment } from 'svelte/attachments';
  import SettingsPageIcon from '../frame/SettingsPageIcon.svelte';

  // Fluent expander card: a disclosure button (icon, title, one-line summary, chevron) over a body that is
  // `hidden` while collapsed, so its controls leave the accessibility tree but stay mounted for search jumps.
  let { title, summary, icon, open = $bindable(true), mono = false, children }: {
    title: string;
    summary?: string;
    icon?: string;
    open?: boolean;
    /** Summary in the monospace face (format strings). */
    mono?: boolean;
    children: Snippet;
  } = $props();

  const uid = $props.id();

  // A settings-search jump highlights a row inside a collapsed body: open it, then bring the row into view.
  const revealHighlighted: Attachment<HTMLElement> = (body) => {
    const observer = new MutationObserver((records) => {
      for (const record of records) {
        const row = record.target;
        if (!(row instanceof HTMLElement) || row.getAttribute('data-highlighted') !== 'true' || open) continue;
        open = true;
        requestAnimationFrame(() => row.scrollIntoView({ block: 'center' }));
      }
    });
    observer.observe(body, { attributes: true, attributeFilter: ['data-highlighted'], subtree: true });
    return () => observer.disconnect();
  };
</script>

<div class="expander" data-open={open ? '' : undefined}>
  <button
    type="button"
    class="expander-head"
    aria-expanded={open}
    aria-controls={`${uid}-body`}
    onclick={() => (open = !open)}
  >
    {#if icon}<span class="expander-icon"><SettingsPageIcon name={icon} /></span>{/if}
    <span class="expander-text">
      <span class="expander-title">{title}</span>
      {#if summary}<span class={['expander-summary', mono && 'mono']}>{summary}</span>{/if}
    </span>
    <svg class="expander-chevron" viewBox="0 0 24 24" aria-hidden="true" focusable="false"><path d="m6 9 6 6 6-6" /></svg>
  </button>
  <div id={`${uid}-body`} class="expander-body" hidden={!open} {@attach revealHighlighted}>
    {@render children()}
  </div>
</div>

<style>
  .expander {
    background: var(--js-color-surface-overlay);
    border: 1px solid var(--js-color-border-soft);
    border-radius: var(--js-radius-md);
    min-width: 0;
  }

  .expander-head {
    align-items: center;
    background: transparent;
    border: 0;
    border-radius: var(--js-radius-md);
    color: var(--js-fg);
    display: flex;
    gap: var(--js-space-3);
    min-height: 56px;
    padding: var(--js-space-2) var(--js-space-4);
    text-align: left;
    width: 100%;
  }

  .expander[data-open] .expander-head {
    border-bottom-left-radius: 0;
    border-bottom-right-radius: 0;
  }

  .expander-head:hover {
    background: var(--js-fill-hover);
  }

  .expander-head:active {
    background: var(--js-fill-pressed);
  }

  .expander-head:focus-visible {
    outline: 2px solid var(--js-stroke-focus);
    outline-offset: -2px;
  }

  .expander-icon {
    color: var(--js-fg-muted);
    display: inline-flex;
  }

  .expander-text {
    display: grid;
    flex: 1 1 auto;
    gap: var(--js-space-0-5);
    min-width: 0;
  }

  .expander-title {
    color: var(--js-fg-strong);
    font: var(--js-type-body-strong);
  }

  .expander-summary {
    color: var(--js-fg-muted);
    font: var(--js-type-caption);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .expander-summary.mono {
    font-family: var(--js-font-mono);
  }

  .expander-chevron {
    fill: none;
    flex: 0 0 auto;
    height: 16px;
    stroke: var(--js-fg-muted);
    stroke-linecap: round;
    stroke-linejoin: round;
    stroke-width: 1.8;
    transition: transform var(--js-duration-fast) var(--js-ease-standard);
    width: 16px;
  }

  .expander[data-open] .expander-chevron {
    transform: rotate(180deg);
  }

  .expander-body {
    border-top: 1px solid var(--js-color-border-soft);
    display: grid;
    gap: var(--js-space-3);
    min-width: 0;
    padding: var(--js-space-3) var(--js-space-4) var(--js-space-4);
  }

  .expander-body[hidden] {
    display: none;
  }

  @media (forced-colors: active) {
    .expander-chevron { stroke: ButtonText; }
  }
</style>
