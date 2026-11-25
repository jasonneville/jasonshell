<script lang="ts">
  import { onMount } from 'svelte';
  import { Button, EmptyState, InlineStatus, Skeleton, Switch } from '../../ui';
  import { SearchPluginsController, type SearchPluginRow } from './searchPluginsController.svelte';
  import type { ShellSettingsController } from './shellSettingsController.svelte';

  let { shell }: { shell: ShellSettingsController } = $props();

  const plugins = new SearchPluginsController();
  const enabled = $derived(shell.search.enabledPlugins ?? []);
  const rows = $derived(plugins.rows(enabled));
  const loadErrors = $derived(plugins.list?.loadErrors ?? []);
  const pluginFolder = '%LOCALAPPDATA%\\JasonShell\\search-plugins';

  onMount(() => plugins.mount());

  function setEnabled(plugin: SearchPluginRow, on: boolean) {
    // A row without a file only exists while it is enabled; keep it (and its focus) until the next reload.
    if (plugin.missing) plugins.retain(plugin.id);
    shell.setPluginEnabled(plugin.id, on);
  }

  function entryText(count: number) {
    return count === 1 ? '1 entry' : `${count} entries`;
  }
</script>

<section class="settings-section" aria-labelledby="search-settings-heading">
  <h2 id="search-settings-heading">Search</h2>

  <Switch
    checked={shell.search.clipboardHistory ?? false}
    label="Clipboard history"
    disabled={!shell.loaded}
    aria-describedby="clipboard-history-help"
    onchange={shell.setClipboardHistory}
  />
  <p id="clipboard-history-help" class="settings-help">
    Text only. Keeps the last 25 texts you copy (up to 16 KB each) in memory, never on disk, and skips copies marked
    private. Cleared when you lock Windows, exit JasonShell or turn this off. In search, start with “clip” and a
    space, or pick the Clipboard scope.
  </p>
  {#if shell.searchError}
    <InlineStatus tone="error">{shell.searchError}</InlineStatus>
  {/if}

  <div class="search-plugins" role="group" aria-labelledby="search-plugins-heading" aria-busy={plugins.loading}>
    <div class="search-plugins-header">
      <h3 id="search-plugins-heading">Search plugins</h3>
      <Button size="sm" icon="refresh" busy={plugins.loading} onclick={plugins.reload}>Reload plugins</Button>
    </div>
    <p class="settings-help">
      Links, folders and saved Quick Commands from JSON files in <code>{pluginFolder}</code>. Plugins cannot run code
      and stay off until you turn them on.
    </p>

    {#if plugins.error}
      <InlineStatus tone="error">{plugins.error}</InlineStatus>
    {/if}

    {#if rows.length}
      <ul class="search-plugin-list">
        {#each rows as plugin (plugin.id)}
          {@const detailsId = `search-plugin-${plugin.id}`}
          <li class="search-plugin">
            <Switch
              checked={enabled.includes(plugin.id)}
              disabled={!shell.loaded}
              aria-label={`Enable ${plugin.name}`}
              aria-describedby={detailsId}
              onchange={(on) => setEnabled(plugin, on)}
            >
              <span class="search-plugin-name">{plugin.name}</span>
            </Switch>
            <div id={detailsId} class="search-plugin-details">
              {#if plugin.missing}
                <p class="settings-error">Plugin file not found.{enabled.includes(plugin.id) ? ' Turn it off, or fix the file and reload.' : ''}</p>
              {:else}
                <p>{[plugin.description, entryText(plugin.entryCount)].filter(Boolean).join(' · ')}</p>
              {/if}
              {#each plugin.errors as error, index (index)}
                <p class="settings-error">{error}</p>
              {/each}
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
      <div class="search-plugin-load-errors">
        <p>Files that could not be loaded</p>
        <ul>
          {#each loadErrors as failure (failure.file)}
            <li><code>{failure.file}</code> {failure.message}</li>
          {/each}
        </ul>
      </div>
    {/if}
  </div>
</section>
