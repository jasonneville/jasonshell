<script lang="ts">
  import SearchSection from '../SearchSection.svelte';
  import SettingsPage from '../frame/SettingsPage.svelte';
  import type { SearchPluginsController } from '../searchPluginsController.svelte';
  import type { ShellSettingsController } from '../shellSettingsController.svelte';

  let { shell, plugins, active }: { shell: ShellSettingsController; plugins: SearchPluginsController; active: boolean } = $props();
</script>

<SettingsPage id="search" label="Search" {active}>
  <SearchSection {shell} {plugins} />
</SettingsPage>
