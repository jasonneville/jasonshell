<script lang="ts">
  import JsonSettingsSection from '../JsonSettingsSection.svelte';
  import SettingsPage from '../frame/SettingsPage.svelte';
  import type { ShellSettingsController } from '../shellSettingsController.svelte';

  let { shell, active }: { shell: ShellSettingsController; active: boolean } = $props();
</script>

<SettingsPage id="advanced" label="Advanced" {active}>
  <JsonSettingsSection {shell} />
</SettingsPage>
