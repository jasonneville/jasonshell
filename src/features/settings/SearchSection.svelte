<script lang="ts">
  import { onMount, tick } from 'svelte';
  import { Button, EmptyState, InlineStatus, Select, Skeleton, Switch } from '../../ui';
  import PluginDetailsDrawer from './pages-ui/PluginDetailsDrawer.svelte';
  import { SearchPluginsController, type SearchPluginRow } from './searchPluginsController.svelte';
  import { WEB_ENGINE_OPTIONS } from './settingsInlineControls';
  import type { ShellSettingsController } from './shellSettingsController.svelte';

  // The frame owns the plugins controller (its errors drive the sidebar badge); standalone use creates one.
  let { shell, plugins: provided }: { shell: ShellSettingsController; plugins?: SearchPluginsController } = $props();

  // svelte-ignore state_referenced_locally (the controller is fixed for the section's lifetime)
  const plugins = provided ?? new SearchPluginsController();
  // svelte-ignore state_referenced_locally
  const ownsPlugins = !provided;
  const enabled = $derived(shell.search.enabledPlugins ?? []);
  const rows = $derived(plugins.rows(enabled));
  const loadErrors = $derived(plugins.list?.loadErrors ?? []);
  const enabledCount = $derived(rows.filter((row) => enabled.includes(row.id)).length);
  const pluginFolder = '%LOCALAPPDATA%\\JasonShell\\search-plugins';

  // Plugin details drawer: which plugin, its last known name, and the row button that opened it.
  let details = $state<{ id: string; name: string } | null>(null);
  let detailsOrigin: HTMLElement | null = null;
  let reloadButton = $state<HTMLButtonElement | null>(null);
  const detailsRow = $derived(details ? (rows.find((row) => row.id === details!.id) ?? null) : null);

  onMount(() => (ownsPlugins ? plugins.mount() : undefined));

  function setEnabled(plugin: SearchPluginRow, on: boolean) {
    // A row without a file only exists while it is enabled; keep it (and its focus) until the next reload.
    if (plugin.missing) plugins.retain(plugin.id);
    shell.setPluginEnabled(plugin.id, on);
  }

  function openDetails(plugin: SearchPluginRow, event: MouseEvent) {
    detailsOrigin = event.currentTarget instanceof HTMLElement ? event.currentTarget : null;
    details = { id: plugin.id, name: plugin.name };
  }

  async function closeDetails() {
    const origin = detailsOrigin;
    details = null;
    detailsOrigin = null;
    await tick();
    // The row may be gone after a reload: fall back to the list's Reload button.
    (origin?.isConnected ? origin : reloadButton)?.focus();
  }

  function entryText(count: number) {
    return count === 1 ? '1 entry' : `${count} entries`;
  }
</script>

<div class="search-tiles">
  <div class="search-tile">
    <Switch
      class="search-tile-switch"
      data-setting-id="search.clipboard-history"
      checked={shell.search.clipboardHistory ?? false}
      label="Clipboard history"
      disabled={!shell.loaded}
      aria-describedby="clipboard-history-help"
      onchange={shell.setClipboardHistory}
    />
    <p id="clipboard-history-help" class="search-help">
      Text only. Keeps the last 25 texts you copy (up to 16 KB each) in memory, never on disk, and skips copies marked
      private. Cleared when you lock Windows, exit JasonShell or turn this off. In search, start with “clip” and a
      space, or pick the Clipboard scope.
    </p>
    {#if shell.searchError}
      <InlineStatus tone="error">{shell.searchError}</InlineStatus>
    {/if}
  </div>

  <div class="search-tile">
    <fieldset class="search-engine" data-setting-id="search.web-search-engine" disabled={!shell.loaded}>
      <Select
        label="Web search engine"
        value={shell.selectedWebEngine}
        options={WEB_ENGINE_OPTIONS}
        onchange={shell.handleWebEngineChange}
      />
    </fieldset>
    <p class="search-help">Used when a search falls through to the web.</p>
    <!-- Shell settings load and save failures (the engine saves through them); Advanced shows the same message on its own page. -->
    {#if shell.settingsError}
      <p class="search-error" role="alert">{shell.settingsError}</p>
    {/if}
  </div>
</div>

<div class="search-plugins-card" data-setting-id="search.search-plugins" role="group" aria-labelledby="search-plugins-heading" aria-busy={plugins.loading}>
  <div class="plugins-head">
    <div class="plugins-heading">
      <h3 id="search-plugins-heading">Search plugins</h3>
      {#if plugins.list}<span class="plugins-count">{enabledCount} of {rows.length} on</span>{/if}
    </div>
    <Button size="sm" icon="refresh" busy={plugins.loading} bind:element={reloadButton} onclick={plugins.reload}>Reload plugins</Button>
  </div>
  <p class="search-help">
    Links, folders and saved Quick Commands from JSON files in <code>{pluginFolder}</code>. Plugins cannot run code
    and stay off until you turn them on.
  </p>

  {#if plugins.error}
    <InlineStatus tone="error">{plugins.error}</InlineStatus>
  {/if}

  {#if rows.length}
    <ul class="plugin-list">
      {#each rows as plugin (plugin.id)}
        {@const detailsId = `search-plugin-${plugin.id}`}
        {@const problems = plugin.errors.length + (plugin.missing ? 1 : 0)}
        <li class="plugin-row" data-problem={problems ? '' : undefined}>
          <Switch
            class="plugin-switch"
            checked={enabled.includes(plugin.id)}
            disabled={!shell.loaded}
            aria-label={`Enable ${plugin.name}`}
            aria-describedby={detailsId}
            onchange={(on) => setEnabled(plugin, on)}
          >
            <span class="plugin-name">{plugin.name}</span>
          </Switch>
          <div id={detailsId} class="plugin-meta">
            {#if plugin.missing}
              <p class="plugin-error">Plugin file not found.{enabled.includes(plugin.id) ? ' Turn it off, or fix the file and reload.' : ''}</p>
            {:else}
              <p>{[plugin.description, entryText(plugin.entryCount)].filter(Boolean).join(' · ')}</p>
            {/if}
            {#each plugin.errors as error, index (index)}
              <p class="plugin-error">{error}</p>
            {/each}
          </div>
          <div class="plugin-actions">
            {#if problems}<span class="plugin-chip" aria-hidden="true">{problems === 1 ? '1 problem' : `${problems} problems`}</span>{/if}
            <Button size="sm" variant="ghost" aria-label={`Details for ${plugin.name}`} onclick={(event) => openDetails(plugin, event)}>Details</Button>
          </div>
        </li>
      {/each}
    </ul>
  {:else if plugins.list && !plugins.error}
    <EmptyState title="No search plugins" description="Add a JSON file to the search-plugins folder, then reload." />
  {:else if plugins.loading}
    <Skeleton lines={2} height="24px" />
  {/if}

  {#if loadErrors.length}
    <div class="plugin-load-errors">
      <p>Files that could not be loaded</p>
      <ul>
        {#each loadErrors as failure (failure.file)}
          <li><code>{failure.file}</code> {failure.message}</li>
        {/each}
      </ul>
    </div>
  {/if}
</div>

{#if details}
  <PluginDetailsDrawer
    plugin={detailsRow}
    name={detailsRow?.name ?? details.name}
    enabled={enabled.includes(details.id)}
    disabled={!shell.loaded}
    loading={plugins.loading}
    listError={plugins.error}
    {loadErrors}
    onToggle={(on) => { if (detailsRow) setEnabled(detailsRow, on); }}
    onClose={closeDetails}
  />
{/if}

<style>
  .search-tiles {
    display: grid;
    gap: var(--js-space-3);
    grid-template-columns: repeat(auto-fit, minmax(min(100%, 16rem), 1fr));
  }

  .search-tile,
  .search-plugins-card {
    align-content: start;
    background: var(--js-color-surface-overlay);
    border: 1px solid var(--js-color-border-soft);
    border-radius: var(--js-radius-md);
    display: grid;
    gap: var(--js-space-2);
    min-width: 0;
    padding: var(--js-space-3);
  }

  .search-tile :global(.search-tile-switch) {
    flex-direction: row-reverse;
    justify-content: space-between;
    width: 100%;
  }

  .search-tile :global(.search-tile-switch .js-switch__label) {
    color: var(--js-fg-strong);
    font: var(--js-type-body-strong);
  }

  .search-engine {
    border: 0;
    display: grid;
    gap: var(--js-space-2);
    margin: 0;
    min-width: 0;
    padding: 0;
  }

  .search-help {
    color: var(--js-fg-muted);
    font: var(--js-type-caption);
    margin: 0;
  }

  .search-error {
    color: var(--js-fg-danger);
    font: var(--js-type-caption);
    margin: 0;
    overflow-wrap: anywhere;
  }

  code {
    color: var(--js-fg);
    font-family: var(--js-font-mono);
    font-size: var(--js-text-caption);
    overflow-wrap: anywhere;
    user-select: text;
  }

  .plugins-head {
    align-items: center;
    display: flex;
    flex-wrap: wrap;
    gap: var(--js-space-2);
    justify-content: space-between;
  }

  .plugins-heading {
    align-items: baseline;
    display: flex;
    flex-wrap: wrap;
    gap: var(--js-space-2);
  }

  .plugins-heading h3 {
    color: var(--js-fg-strong);
    font: var(--js-type-body-strong);
    margin: 0;
  }

  .plugins-count {
    color: var(--js-fg-muted);
    font: var(--js-type-caption);
  }

  .plugin-list,
  .plugin-load-errors ul {
    display: grid;
    gap: var(--js-space-1-5);
    list-style: none;
    margin: 0;
    min-width: 0;
    padding: 0;
  }

  .plugin-row {
    align-items: center;
    background: var(--js-color-surface-sunken);
    border: 1px solid var(--js-color-border-soft);
    border-radius: var(--js-radius-sm);
    column-gap: var(--js-space-2);
    display: grid;
    grid-template-areas: 'switch actions' 'meta actions';
    grid-template-columns: minmax(0, 1fr) auto;
    min-width: 0;
    padding: var(--js-space-1) var(--js-space-2) var(--js-space-1-5);
  }

  .plugin-row[data-problem] {
    border-color: var(--js-stroke-danger);
  }

  .plugin-row :global(.plugin-switch) {
    grid-area: switch;
    justify-self: start;
  }

  .plugin-name {
    color: var(--js-fg-strong);
  }

  /* Lines up with the switch label: padding, track, gap. */
  .plugin-meta {
    grid-area: meta;
    min-width: 0;
    padding-left: calc(var(--js-space-1) + 32px + var(--js-space-2));
  }

  .plugin-meta p {
    color: var(--js-fg-muted);
    font: var(--js-type-caption);
    margin: 0;
    overflow-wrap: anywhere;
  }

  .plugin-meta .plugin-error {
    color: var(--js-fg-danger);
  }

  .plugin-actions {
    align-items: center;
    display: flex;
    gap: var(--js-space-2);
    grid-area: actions;
  }

  .plugin-chip {
    border: 1px solid var(--js-stroke-danger);
    border-radius: var(--js-radius-full);
    color: var(--js-fg-danger);
    font: var(--js-type-caption);
    padding: 0 var(--js-space-2);
    white-space: nowrap;
  }

  .plugin-load-errors {
    border-left: 2px solid var(--js-stroke-danger);
    color: var(--js-fg-muted);
    display: grid;
    font: var(--js-type-caption);
    gap: var(--js-space-1);
    overflow-wrap: anywhere;
    padding-left: var(--js-space-2);
  }

  .plugin-load-errors p {
    color: var(--js-fg-danger);
    font-weight: var(--js-weight-semibold);
    margin: 0;
  }

  @media (max-width: 520px) {
    .plugin-row {
      grid-template-areas: 'switch' 'meta' 'actions';
      grid-template-columns: minmax(0, 1fr);
    }

    .plugin-actions {
      justify-content: flex-end;
    }
  }
</style>
