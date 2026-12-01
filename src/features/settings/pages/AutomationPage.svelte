<script lang="ts">
  import AutomationSection from '../AutomationSection.svelte';
  import SettingsPage from '../frame/SettingsPage.svelte';
  import type { AutomationController } from '../automationController.svelte';

  let { automation, settingsLoaded, active }: { automation: AutomationController; settingsLoaded: boolean; active: boolean } = $props();
</script>

<SettingsPage id="automation" label="Automation" {active}>
  <AutomationSection {automation} {settingsLoaded} />
</SettingsPage>
