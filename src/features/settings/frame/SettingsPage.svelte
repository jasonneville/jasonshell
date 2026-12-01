<script lang="ts">
  import type { Snippet } from 'svelte';
  import type { SettingsPageId } from '../settingsPages';

  // One Settings page. Every page stays mounted (contract §1.3); an inactive one only carries `hidden`.
  let { id, label, active, actions, children }: {
    id: SettingsPageId;
    label: string;
    active: boolean;
    actions?: Snippet;
    children: Snippet;
  } = $props();
</script>

<section class="settings-page" data-settings-page={id} hidden={!active} aria-labelledby={`settings-page-${id}-title`}>
  <div class="settings-page-head">
    <h2 id={`settings-page-${id}-title`} tabindex="-1">{label}</h2>
    {#if actions}<div class="settings-page-actions">{@render actions()}</div>{/if}
  </div>
  {@render children()}
</section>
