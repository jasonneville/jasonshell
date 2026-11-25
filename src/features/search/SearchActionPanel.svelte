<script lang="ts">
  import { onMount } from 'svelte';
  import type { RunSearchResultActionResponse, SearchActionRequest } from '../../ipc/bindings.js';
  import { Input, Skeleton, Spinner } from '../../ui';
  import { ActionPanelController, type ActionPanelTarget } from './actionPanel.svelte';

  interface Props {
    target: ActionPanelTarget;
    sequence: number;
    /** False while an interim payload has not supplied the bound row again. */
    available?: boolean;
    /** `message` is worth showing after the panel is gone (for example "Path copied"). */
    onclose: (message?: string | null) => void;
    onrun: (request: SearchActionRequest) => Promise<RunSearchResultActionResponse>;
  }
  let { target, sequence, available = true, onclose, onrun }: Props = $props();

  const uid = $props.id();
  const listId = `${uid}-actions`;
  let dialog = $state<HTMLElement | null>(null);
  let filterInput = $state<HTMLInputElement | null>(null);

  const panel = new ActionPanelController({
    sequence: () => sequence,
    available: () => available,
    run: (request) => onrun(request),
    done: (message) => onclose(message)
  });
  const optionId = (id: string) => `${uid}-${id}`;

  onMount(() => {
    void panel.open(target);
    filterInput?.focus({ preventScroll: true });
    return () => panel.close();
  });

  function consume(event: Event) {
    event.preventDefault();
    event.stopPropagation();
  }

  function handleKeydown(event: KeyboardEvent) {
    if (event.isComposing) return;
    const toggles = event.key.toLowerCase() === 'k' && event.ctrlKey && !event.altKey && !event.metaKey && !event.shiftKey;
    if (toggles || event.key === 'Escape') {
      consume(event);
      if (!event.repeat) onclose();
      return;
    }
    if (event.key === 'Enter') {
      consume(event);
      // A held Enter must never reach the confirmation it just asked for.
      if (!event.repeat) void panel.run();
      return;
    }
    panel.cancelConfirmation();
    if (event.ctrlKey || event.altKey || event.metaKey) return;
    if (event.key === 'ArrowDown') panel.move(1);
    else if (event.key === 'ArrowUp') panel.move(-1);
    else if (event.key === 'Home' && !event.shiftKey) panel.moveToEdge('first');
    else if (event.key === 'End' && !event.shiftKey) panel.moveToEdge('last');
    // The filter is the dialog's only focus stop.
    else if (event.key !== 'Tab') return;
    consume(event);
  }

  function pressOption(event: MouseEvent, index: number) {
    // The second half of a double click is not a considered confirmation.
    if (event.detail > 1) return;
    panel.point(index);
    void panel.run();
  }

  function dismissOutside(event: PointerEvent) {
    if (!(event.target instanceof Element) || dialog?.contains(event.target)) return;
    // The button that opened the panel toggles it.
    if (event.target.closest('[data-search-actions-trigger]')) return;
    onclose();
  }

  const reveal = (node: HTMLElement) => {
    node.scrollIntoView?.({ block: 'nearest' });
  };
</script>

<svelte:window onpointerdowncapture={dismissOutside} />

<div
  bind:this={dialog}
  class="search-actions"
  role="dialog"
  aria-label="Result actions"
  aria-modal="true"
  aria-busy={panel.busy}
  tabindex="-1"
  onkeydown={handleKeydown}
>
  <div class="search-actions__header">
    <p class="search-actions__title" title={target.title}>{target.title}</p>
    <Input
      bind:element={filterInput}
      type="text"
      role="combobox"
      aria-label="Filter actions"
      aria-autocomplete="list"
      aria-expanded="true"
      aria-controls={listId}
      aria-activedescendant={panel.active ? optionId(panel.active.id) : undefined}
      autocomplete="off"
      spellcheck="false"
      placeholder="Filter actions"
      bind:value={() => panel.filter, (value) => panel.setFilter(String(value ?? ''))}
    />
  </div>

  <div id={listId} class="search-actions__list" role="listbox" aria-label="Actions">
    {#if panel.state === 'loading'}
      <Skeleton lines={3} height="20px" class="search-actions__loading" />
    {/if}
    {#each panel.visible as action, index (action.id)}
      <!-- Keyboard operation lives on the dialog: focus stays in the filter (aria-activedescendant). -->
      <!-- svelte-ignore a11y_click_events_have_key_events -->
      <div
        id={optionId(action.id)}
        class="search-actions__option"
        role="option"
        tabindex="-1"
        aria-selected={index === panel.activeIndex}
        data-danger={action.danger ? 'true' : undefined}
        data-confirming={panel.confirming === action.id ? 'true' : undefined}
        {@attach index === panel.activeIndex && reveal}
        onmousedown={(event) => event.preventDefault()}
        onclick={(event) => pressOption(event, index)}
      >
        <span class="search-actions__label">{action.label}</span>
        {#if panel.running === action.id}<Spinner />{/if}
        {#if action.shortcutHint}<kbd>{action.shortcutHint}</kbd>{/if}
      </div>
    {/each}
  </div>

  <div
    class="search-actions__status"
    data-failed={panel.failed ? '' : undefined}
    role="status"
    aria-live="polite"
    aria-atomic="true"
  >{panel.status}</div>
</div>

<style>
  .search-actions {
    animation: search-actions-in var(--js-duration-spring-settle) var(--js-ease-spring-settle);
    background: var(--js-surface-flyout);
    border: 1px solid var(--js-stroke);
    border-radius: var(--js-radius-md);
    bottom: 0;
    box-shadow: var(--js-elevation-3);
    color: var(--js-fg);
    display: flex;
    flex-direction: column;
    font: var(--js-type-body);
    max-height: 100%;
    min-height: 0;
    overflow: hidden;
    position: absolute;
    right: 0;
    transform-origin: bottom right;
    width: min(100%, 340px);
    z-index: var(--js-z-popover);
  }
  .search-actions__header {
    border-bottom: 1px solid var(--js-stroke-soft);
    display: grid;
    flex: 0 0 auto;
    gap: var(--js-space-1);
    padding: var(--js-space-2);
  }
  .search-actions__title {
    color: var(--js-fg-muted);
    font: var(--js-type-caption);
    margin: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .search-actions__list {
    flex: 0 1 auto;
    min-height: 0;
    overflow-y: auto;
    padding: var(--js-space-1);
    scrollbar-color: var(--js-scrollbar-thumb) var(--js-scrollbar-track);
  }
  .search-actions__list :global(.search-actions__loading) { padding: var(--js-space-1); }
  .search-actions__option {
    align-items: center;
    border: 1px solid transparent;
    border-radius: var(--js-radius-sm);
    cursor: pointer;
    display: flex;
    gap: var(--js-space-2);
    min-height: max(var(--js-target-min), var(--js-control-md));
    padding: var(--js-space-0-5) var(--js-space-2);
    user-select: none;
  }
  .search-actions__option:hover { background: var(--js-fill-hover); }
  .search-actions__option[aria-selected='true'] {
    background: var(--js-fill-selected);
    border-color: var(--js-stroke-accent);
    color: var(--js-fg-strong);
  }
  .search-actions__option[data-danger] { color: var(--js-fg-danger); }
  .search-actions__option[data-danger][aria-selected='true'] {
    background: var(--js-fill-danger);
    border-color: var(--js-stroke-danger);
  }
  .search-actions__option[data-danger][data-confirming] {
    background: var(--js-fill-danger-hover);
    font-weight: var(--js-weight-semibold);
  }
  .search-actions__label {
    flex: 1 1 auto;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .search-actions__option kbd {
    background: var(--js-color-surface-overlay);
    border: 1px solid var(--js-stroke);
    border-radius: var(--js-radius-sm);
    color: var(--js-fg-muted);
    flex: 0 0 auto;
    font: var(--js-type-caption);
    padding: 0 var(--js-space-1);
  }
  /* Stays rendered while empty so the live region exists before its first message. */
  .search-actions__status {
    color: var(--js-fg-muted);
    flex: 0 0 auto;
    font: var(--js-type-caption);
    overflow-wrap: anywhere;
  }
  .search-actions__status:not(:empty) {
    border-top: 1px solid var(--js-stroke-soft);
    padding: var(--js-space-1-5) var(--js-space-3);
  }
  .search-actions__status[data-failed] { color: var(--js-fg-danger); }

  @keyframes search-actions-in {
    from { opacity: 0; transform: translateY(4px) scale(0.98); }
  }

  @media (forced-colors: active) {
    .search-actions,
    .search-actions__option kbd { border-color: CanvasText; }
    .search-actions__option:hover { border-color: Highlight; }
    .search-actions__option[aria-selected='true'],
    .search-actions__option[data-danger][aria-selected='true'] {
      background: Highlight;
      border-color: Highlight;
      color: HighlightText;
      forced-color-adjust: none;
    }
    .search-actions__option[aria-selected='true'] kbd {
      background: transparent;
      border-color: HighlightText;
      color: HighlightText;
    }
    .search-actions__option[data-danger][data-confirming] { outline: 2px solid HighlightText; outline-offset: -4px; }
  }
</style>
