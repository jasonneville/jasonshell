<script lang="ts">
  import { onMount, tick } from 'svelte';
  import { IconButton, InlineStatus, Skeleton, Switch } from '../../../ui';
  import type { SearchPluginRow } from '../searchPluginsController.svelte';

  // Bento slide-over for one search plugin (contract §6.4). A modal dialog: it traps Tab, handles its own Escape
  // (the frame yields to [aria-modal="true"]) and the owner returns focus to the row button on close.
  let {
    plugin,
    name,
    enabled,
    disabled,
    loading,
    listError,
    loadErrors,
    onToggle,
    onClose
  }: {
    /** Null when the plugin is no longer listed (for example after a reload). */
    plugin: SearchPluginRow | null;
    /** Name to show even when the row has gone. */
    name: string;
    enabled: boolean;
    disabled: boolean;
    loading: boolean;
    listError: string;
    loadErrors: readonly { file: string; message: string }[];
    onToggle: (on: boolean) => void;
    onClose: () => void;
  } = $props();

  const uid = $props.id();
  let dialog = $state<HTMLDivElement>();
  let closeButton = $state<HTMLButtonElement | null>(null);

  onMount(() => {
    void tick().then(() => closeButton?.focus());
  });

  function entryText(count: number) {
    return count === 1 ? '1 entry' : `${count} entries`;
  }

  function focusables(): HTMLElement[] {
    if (!dialog) return [];
    return [...dialog.querySelectorAll<HTMLElement>('button, [href], input, select, textarea, [tabindex]')].filter(
      (element) => !element.matches(':disabled') && element.tabIndex >= 0 && element.getClientRects().length > 0
    );
  }

  function handleKeydown(event: KeyboardEvent) {
    if (event.key === 'Escape') {
      event.preventDefault();
      event.stopPropagation();
      if (!event.repeat) onClose();
      return;
    }
    if (event.key !== 'Tab') return;
    const items = focusables();
    if (!items.length) {
      event.preventDefault();
      dialog?.focus();
      return;
    }
    const index = items.indexOf(document.activeElement as HTMLElement);
    const next = event.shiftKey
      ? (index <= 0 ? items.length - 1 : index - 1)
      : (index < 0 || index === items.length - 1 ? 0 : index + 1);
    event.preventDefault();
    items[next]?.focus();
  }

  // Modal: focus that lands outside the drawer (a click or script elsewhere) is pulled back to its first control.
  function containFocus(event: FocusEvent) {
    if (!dialog || dialog.contains(event.target as Node)) return;
    (focusables()[0] ?? dialog).focus();
  }

  // Escape with focus outside the drawer (after a click on the scrim's edge, say) still closes only the drawer.
  function handleWindowKeydown(event: KeyboardEvent) {
    if (event.key !== 'Escape' || event.defaultPrevented || dialog?.contains(event.target as Node)) return;
    event.preventDefault();
    if (!event.repeat) onClose();
  }
</script>

<svelte:window onkeydown={handleWindowKeydown} />
<svelte:document onfocusin={containFocus} />

<div class="drawer-layer">
  <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions (pointer-only scrim; Escape and the close button are the keyboard paths) -->
  <div class="drawer-scrim" aria-hidden="true" onclick={onClose}></div>
  <div
    bind:this={dialog}
    class="drawer"
    role="dialog"
    aria-modal="true"
    aria-labelledby={`${uid}-title`}
    aria-describedby={`${uid}-summary`}
    aria-busy={loading}
    tabindex="-1"
    onkeydown={handleKeydown}
  >
    <header class="drawer-head">
      <div class="drawer-heading">
        <span class="drawer-eyebrow">Search plugin</span>
        <h3 id={`${uid}-title`}>{name}</h3>
      </div>
      <IconButton label="Close plugin details" icon="close" tooltip="" bind:element={closeButton} onclick={onClose} />
    </header>

    <div class="drawer-body">
      <p id={`${uid}-summary`} class="drawer-summary">
        {#if !plugin}
          {loading ? 'Loading plugin details.' : 'This plugin is no longer listed. Reload plugins to check the folder again.'}
        {:else if plugin.missing}
          Plugin file not found.{enabled ? ' Turn it off, or fix the file and reload.' : ''}
        {:else}
          {plugin.description ?? 'No description.'}
        {/if}
      </p>

      {#if plugin}
        <div class="drawer-card">
          <Switch
            class="drawer-switch"
            checked={enabled}
            {disabled}
            onchange={onToggle}
          >
            <span class="drawer-switch-label">Enable {name}</span>
          </Switch>
        </div>

        <dl class="drawer-facts">
          <div><dt>Entries</dt><dd>{plugin.missing ? 'None' : entryText(plugin.entryCount)}</dd></div>
          <div><dt>Plugin id</dt><dd><code>{plugin.id}</code></dd></div>
          <div><dt>Status</dt><dd class:danger={plugin.errors.length > 0 || plugin.missing}>
            {plugin.missing ? 'File missing' : plugin.errors.length ? `${plugin.errors.length} ${plugin.errors.length === 1 ? 'problem' : 'problems'}` : 'No problems'}
          </dd></div>
        </dl>

        {#if plugin.errors.length}
          <section class="drawer-problems" aria-labelledby={`${uid}-errors`}>
            <h4 id={`${uid}-errors`}>Problems in this file</h4>
            <ul>
              {#each plugin.errors as error, index (index)}<li>{error}</li>{/each}
            </ul>
          </section>
        {/if}
      {/if}

      {#if loading}
        <div class="drawer-loading" role="status">
          <span class="drawer-visually-hidden">Loading search plugins</span>
          <Skeleton lines={3} height="16px" />
        </div>
      {/if}

      {#if listError}
        <InlineStatus tone="error">{listError}</InlineStatus>
      {/if}

      {#if loadErrors.length}
        <section class="drawer-problems" aria-labelledby={`${uid}-load`}>
          <h4 id={`${uid}-load`}>Files that could not be loaded</h4>
          <ul>
            {#each loadErrors as failure (failure.file)}
              <li><code>{failure.file}</code> {failure.message}</li>
            {/each}
          </ul>
        </section>
      {/if}
    </div>
  </div>
</div>

<style>
  .drawer-layer {
    display: flex;
    inset: 0;
    justify-content: flex-end;
    position: fixed;
    z-index: var(--js-z-dialog);
  }

  .drawer-scrim {
    animation: drawer-fade var(--js-duration-normal) var(--js-ease-standard);
    background: color-mix(in srgb, var(--js-color-bg) 60%, transparent);
    inset: 0;
    position: absolute;
  }

  .drawer {
    animation: drawer-in var(--js-duration-spring-enter) var(--js-ease-spring-enter);
    background: var(--js-surface-flyout);
    border-left: 1px solid var(--js-stroke);
    box-shadow: var(--js-elevation-3);
    color: var(--js-fg);
    display: flex;
    flex-direction: column;
    height: 100%;
    max-width: calc(100% - var(--js-space-8));
    min-width: 0;
    position: relative;
    width: 24rem;
  }

  .drawer:focus {
    outline: none;
  }

  .drawer-head {
    align-items: flex-start;
    border-bottom: 1px solid var(--js-stroke-soft);
    display: flex;
    gap: var(--js-space-2);
    padding: var(--js-space-3) var(--js-space-3) var(--js-space-3) var(--js-space-4);
  }

  .drawer-heading {
    display: grid;
    flex: 1 1 auto;
    gap: var(--js-space-0-5);
    min-width: 0;
  }

  .drawer-eyebrow {
    color: var(--js-fg-muted);
    font: var(--js-type-caption);
  }

  .drawer-heading h3 {
    color: var(--js-fg-strong);
    font: var(--js-type-subtitle);
    margin: 0;
    overflow-wrap: anywhere;
  }

  .drawer-body {
    display: grid;
    align-content: start;
    flex: 1 1 auto;
    gap: var(--js-space-3);
    min-height: 0;
    overflow-y: auto;
    padding: var(--js-space-4);
    scrollbar-color: var(--js-scrollbar-thumb) var(--js-scrollbar-track);
  }

  .drawer-summary {
    color: var(--js-fg-muted);
    font: var(--js-type-body);
    margin: 0;
    overflow-wrap: anywhere;
  }

  .drawer-card {
    background: var(--js-color-surface-overlay);
    border: 1px solid var(--js-color-border-soft);
    border-radius: var(--js-radius-md);
    padding: var(--js-space-1) var(--js-space-2);
  }

  .drawer-card :global(.drawer-switch) {
    flex-direction: row-reverse;
    justify-content: space-between;
    width: 100%;
  }

  .drawer-switch-label {
    color: var(--js-fg-strong);
    font: var(--js-type-body-strong);
  }

  .drawer-facts {
    display: grid;
    gap: var(--js-space-1-5);
    margin: 0;
  }

  .drawer-facts div {
    display: grid;
    gap: var(--js-space-2);
    grid-template-columns: 6rem minmax(0, 1fr);
  }

  .drawer-facts dt {
    color: var(--js-fg-muted);
    font: var(--js-type-caption);
  }

  .drawer-facts dd {
    color: var(--js-fg);
    font: var(--js-type-caption);
    margin: 0;
    overflow-wrap: anywhere;
  }

  .drawer-facts dd.danger {
    color: var(--js-fg-danger);
  }

  .drawer-problems {
    border-left: 2px solid var(--js-stroke-danger);
    display: grid;
    gap: var(--js-space-1);
    padding-left: var(--js-space-2);
  }

  .drawer-problems h4 {
    color: var(--js-fg-danger);
    font: var(--js-type-caption);
    font-weight: var(--js-weight-semibold);
    margin: 0;
  }

  .drawer-problems ul {
    display: grid;
    gap: var(--js-space-1);
    list-style: none;
    margin: 0;
    padding: 0;
  }

  .drawer-problems li {
    color: var(--js-fg);
    font: var(--js-type-caption);
    overflow-wrap: anywhere;
  }

  code {
    color: var(--js-fg);
    font-family: var(--js-font-mono);
    font-size: var(--js-text-caption);
    overflow-wrap: anywhere;
    user-select: text;
  }

  .drawer-visually-hidden {
    clip: rect(0 0 0 0);
    clip-path: inset(50%);
    height: 1px;
    overflow: hidden;
    position: absolute;
    white-space: nowrap;
    width: 1px;
  }

  @keyframes drawer-in {
    from { opacity: 0; transform: translateX(var(--js-space-6)); }
  }

  @keyframes drawer-fade {
    from { opacity: 0; }
  }

  @media (forced-colors: active) {
    .drawer { border-left-color: CanvasText; }
    .drawer-scrim { background: transparent; }
  }
</style>
