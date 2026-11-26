<script lang="ts" generics="Id extends string">
  import type { HTMLAttributes } from 'svelte/elements';

  interface Tab { id: Id; label: string; disabled?: boolean; }
  interface Props extends Omit<HTMLAttributes<HTMLDivElement>, 'class' | 'onchange'> {
    label: string;
    tabs: readonly Tab[];
    value: Id;
    orientation?: 'horizontal' | 'vertical';
    /** manual waits for Enter/Space instead of selecting on arrow. */
    activation?: 'automatic' | 'manual';
    tabId?: (id: Id) => string;
    panelId?: (id: Id) => string;
    class?: string;
    onchange?: (id: Id) => void;
  }
  const uid = $props.id();
  let {
    label, tabs, value = $bindable(), orientation = 'horizontal', activation = 'automatic',
    tabId = (id) => `${uid}-tab-${id}`, panelId = (id) => `${uid}-panel-${id}`,
    class: className, onchange, ...rest
  }: Props = $props();
  let root = $state<HTMLDivElement>();

  // With onchange the caller owns the selection; otherwise write through bind:value.
  function select(id: Id) {
    if (id === value) return;
    if (onchange) onchange(id);
    else value = id;
  }

  function handleKeydown(event: KeyboardEvent, id: Id) {
    const enabled = tabs.filter((tab) => !tab.disabled);
    const index = enabled.findIndex((tab) => tab.id === id);
    const [previous, next] = orientation === 'vertical' ? ['ArrowUp', 'ArrowDown'] : ['ArrowLeft', 'ArrowRight'];
    const target = event.key === next ? enabled[(index + 1) % enabled.length]
      : event.key === previous ? enabled[(index - 1 + enabled.length) % enabled.length]
      : event.key === 'Home' ? enabled[0]
      : event.key === 'End' ? enabled.at(-1)
      : undefined;
    if (!target) return;
    event.preventDefault();
    const buttons = [...(root?.querySelectorAll<HTMLButtonElement>('[role="tab"]') ?? [])];
    buttons[tabs.findIndex((tab) => tab.id === target.id)]?.focus();
    if (activation === 'automatic') select(target.id);
  }
</script>

<div {...rest} bind:this={root} class={['js-tabs', className]} role="tablist" aria-label={label} aria-orientation={orientation}>
  {#each tabs as tab (tab.id)}
    <button
      id={tabId(tab.id)}
      class="js-tabs__tab"
      type="button"
      role="tab"
      aria-selected={tab.id === value}
      aria-controls={panelId(tab.id)}
      tabindex={tab.id === value ? 0 : -1}
      disabled={tab.disabled}
      onclick={() => select(tab.id)}
      onkeydown={(event) => handleKeydown(event, tab.id)}
    >{tab.label}</button>
  {/each}
</div>

<style>
  :global(.js-tabs) { display: flex; flex-wrap: wrap; gap: var(--js-space-1); min-width: 0; }
  .js-tabs[aria-orientation='vertical'] { flex-direction: column; flex-wrap: nowrap; }
  :global(.js-tabs__tab) {
    flex: 0 0 auto;
    border-radius: var(--js-radius-sm);
    color: var(--js-fg-muted);
    font: var(--js-type-body);
    min-height: max(var(--js-target-min), var(--js-control-md));
    min-width: var(--js-target-min);
    padding: 0 var(--js-space-3);
    position: relative;
    text-align: center;
    white-space: nowrap;
  }
  .js-tabs[aria-orientation='vertical'] .js-tabs__tab { text-align: left; }
  .js-tabs__tab:hover:not(:disabled) { background: var(--js-fill-hover); color: var(--js-fg); }
  .js-tabs__tab:active:not(:disabled) { background: var(--js-fill-pressed); }
  .js-tabs__tab[aria-selected='true'] { color: var(--js-fg-strong); font-weight: var(--js-weight-semibold); }
  .js-tabs__tab[aria-selected='true']::after {
    background: var(--js-fill-accent);
    border-radius: var(--js-radius-full);
    bottom: 0;
    content: '';
    height: 3px;
    left: 25%;
    position: absolute;
    right: 25%;
  }
  .js-tabs[aria-orientation='vertical'] .js-tabs__tab[aria-selected='true']::after { bottom: 25%; height: auto; left: 0; right: auto; top: 25%; width: 3px; }
  .js-tabs__tab:disabled { cursor: default; opacity: 0.5; }
  @media (prefers-contrast: more), (forced-colors: active) {
    .js-tabs__tab:hover:not(:disabled) { color: var(--js-fg-on-hover); }
  }
  @media (forced-colors: active) {
    /* app.css paints the selected tab Highlight, so the indicator takes the text colour on it. */
    .js-tabs__tab[aria-selected='true']::after { background: HighlightText; forced-color-adjust: none; }
    .js-tabs__tab:hover:not(:disabled) { forced-color-adjust: none; }
    .js-tabs__tab:disabled { color: GrayText; opacity: 1; }
  }
</style>
