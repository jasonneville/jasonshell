<script lang="ts">
  import { Button, Select, Switch } from '../../../ui';
  import { SETTINGS_GROUPS, SETTINGS_PAGES, type SettingsPageId } from '../settingsPages';
  import { SETTINGS_REGISTRY, type SettingsRegistryEntry } from '../settingsRegistry';
  import type { InlineAdapter } from '../settingsInlineControls';
  import SettingsPageIcon from './SettingsPageIcon.svelte';
  import { resultOptionId, type SettingsSearchState } from './settingsSearch.svelte';

  let { search, adapters, listId, element = $bindable(), onactivate, onbrowse }: {
    search: SettingsSearchState;
    adapters: Record<string, InlineAdapter>;
    listId: string;
    element?: HTMLDivElement;
    onactivate: (entry: SettingsRegistryEntry) => void;
    onbrowse: (page: SettingsPageId) => void;
  } = $props();

  const pageById = new Map(SETTINGS_PAGES.map((page) => [page.id, page]));
  const groupLabel = new Map(SETTINGS_GROUPS.map((group) => [group.id, group.label]));
  const settingCount = (page: SettingsPageId) => SETTINGS_REGISTRY.filter((entry) => entry.page === page).length;

  const count = $derived(search.results.length);
  // Padded with spaces so the count stays a separate word wherever the text is read as one run.
  const countText = $derived(` ${count} ${count === 1 ? 'result' : 'results'} `);

  function adapterFor(entry: SettingsRegistryEntry): InlineAdapter | undefined {
    return entry.inline ? adapters[entry.inline.key] : undefined;
  }

  function handleOptionClick(event: MouseEvent, entry: SettingsRegistryEntry) {
    // The inline control saves in place; only the rest of the row jumps.
    if ((event.target as Element | null)?.closest('.settings-result-control')) return;
    onactivate(entry);
  }
</script>

<!-- tabindex -1: a click on plain text in the sheet keeps focus here (so the sheet stays open) without adding a tab stop. -->
<div class="settings-search-sheet" bind:this={element} hidden={!search.open} tabindex="-1">
  {#if !search.trimmed}
    <p class="settings-search-heading" id="settings-browse-heading">Browse</p>
    <div class="settings-search-tiles" role="group" aria-labelledby="settings-browse-heading">
      {#each SETTINGS_PAGES as page (page.id)}
        {@const total = settingCount(page.id)}
        <Button class="settings-search-tile" variant="ghost" aria-label={`${page.label}, ${total} settings`} onclick={() => onbrowse(page.id)}>
          <SettingsPageIcon name={page.icon} />
          <span class="settings-search-tile-label">{page.label}</span>
          <span class="settings-search-tile-meta">{groupLabel.get(page.group)}</span>
        </Button>
      {/each}
    </div>
    <p class="settings-search-hint">Type to search every setting. Press Ctrl+F or / to come back here.</p>
  {:else if count === 0}
    <div class="settings-search-empty" role="status">
      <SettingsPageIcon name="search" />
      <p><strong>No settings match “{search.trimmed}”.</strong> Try a page name, like “clock” or “updates”.</p>
    </div>
  {:else}
    <p class="settings-search-count" role="status">{countText}</p>
    <div class="settings-search-list" id={listId} role="listbox" aria-label="Settings results">
      {#each search.results as result, index (result.entry.id)}
        {@const entry = result.entry}
        {@const page = pageById.get(entry.page)}
        {@const adapter = adapterFor(entry)}
        <div
          id={resultOptionId(entry.id)}
          class="settings-result"
          role="option"
          tabindex="-1"
          aria-selected={index === search.activeIndex}
          onclick={(event) => handleOptionClick(event, entry)}
          onkeydown={(event) => { if (event.key === 'Enter' && event.target === event.currentTarget) onactivate(entry); }}
          onpointermove={() => { search.activeIndex = index; }}
        >
          <span class="settings-result-icon"><SettingsPageIcon name={page?.icon ?? 'sliders'} /></span>
          <span class="settings-result-text">
            <span class="settings-result-label">{entry.label}</span>
            <span class="settings-result-crumb">{result.breadcrumb}</span>
          </span>
          {#if adapter?.control === 'toggle'}
            <span class="settings-result-control">
              <Switch
                aria-label={entry.label}
                checked={adapter.get()}
                disabled={adapter.disabled?.() ?? false}
                onchange={(value) => adapter.set(value)}
              />
            </span>
          {:else if adapter?.control === 'select'}
            <span class="settings-result-control">
              <Select
                native
                aria-label={entry.label}
                value={adapter.get()}
                options={adapter.options()}
                disabled={adapter.disabled?.() ?? false}
                onchange={(value) => adapter.set(value)}
              />
            </span>
          {/if}
        </div>
      {/each}
    </div>
  {/if}
</div>
