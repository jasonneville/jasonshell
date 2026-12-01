<script lang="ts" module>
  export interface SidebarBadge {
    /** Short visible text; the rail shows a dot instead. */
    short: string;
    /** Full text for assistive tech, read as part of the page button name. */
    text: string;
    tone: 'accent' | 'danger';
  }
</script>

<script lang="ts">
  import type { Snippet } from 'svelte';
  import { Button } from '../../../ui';
  import { SETTINGS_GROUPS, SETTINGS_PAGES, type SettingsPageId } from '../settingsPages';
  import SettingsPageIcon from './SettingsPageIcon.svelte';

  let { active, compact, badges, unsaved, onselect, footer }: {
    active: SettingsPageId;
    compact: boolean;
    badges: Partial<Record<SettingsPageId, SidebarBadge>>;
    unsaved: Partial<Record<SettingsPageId, boolean>>;
    onselect: (id: SettingsPageId, focus?: boolean) => void;
    footer: Snippet;
  } = $props();

  const groups = SETTINGS_GROUPS.map((group) => ({ ...group, pages: SETTINGS_PAGES.filter((page) => page.group === group.id) }));

  // Roving focus over the page buttons: the arrows, Home and End move focus and selection together.
  function handleKeydown(event: KeyboardEvent, index: number) {
    if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
    const last = SETTINGS_PAGES.length - 1;
    const next =
      event.key === 'ArrowDown' ? (index === last ? 0 : index + 1)
        : event.key === 'ArrowUp' ? (index === 0 ? last : index - 1)
          : event.key === 'Home' ? 0
            : event.key === 'End' ? last
              : null;
    if (next === null) return;
    event.preventDefault();
    onselect(SETTINGS_PAGES[next].id, true);
  }
</script>

<nav class={['settings-nav', compact && 'settings-nav--rail']} aria-label="Settings sections">
  <div class="settings-nav-list">
    {#each groups as group (group.id)}
      <div class="settings-nav-group" role="group" aria-labelledby={`settings-nav-${group.id}`}>
        <p class="settings-nav-heading" id={`settings-nav-${group.id}`}>{group.label}</p>
        {#each group.pages as page (page.id)}
          {@const index = SETTINGS_PAGES.indexOf(page)}
          {@const badge = badges[page.id]}
          <Button
            class="settings-nav-item"
            variant="ghost"
            data-settings-nav={page.id}
            aria-current={active === page.id ? 'page' : undefined}
            tabindex={active === page.id ? 0 : -1}
            title={compact ? page.label : undefined}
            onclick={() => onselect(page.id)}
            onkeydown={(event) => handleKeydown(event, index)}
          >
            <SettingsPageIcon name={page.icon} />
            <span class="settings-nav-label">{page.label}</span>
            {#if badge}
              <span class="settings-nav-badge" data-tone={badge.tone}>
                <span class="settings-nav-badge-short" aria-hidden="true">{badge.short}</span>
                <span class="settings-visually-hidden">{badge.text}</span>
              </span>
            {/if}
            {#if unsaved[page.id]}
              <span class="settings-nav-dot"><span class="settings-visually-hidden">Unsaved changes</span></span>
            {/if}
          </Button>
        {/each}
      </div>
    {/each}
  </div>
  <div class="settings-nav-footer">{@render footer()}</div>
</nav>
