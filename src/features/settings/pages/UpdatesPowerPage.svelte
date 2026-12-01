<script lang="ts">
  import PowerSection from '../PowerSection.svelte';
  import UpdatesSection from '../UpdatesSection.svelte';
  import SettingsPage from '../frame/SettingsPage.svelte';
  import type { PowerController } from '../powerExitControllers.svelte';
  import type { UpdatesController } from '../updatesController.svelte';

  let { updates, power, active }: { updates: UpdatesController; power: PowerController; active: boolean } = $props();
</script>

<SettingsPage id="updates-power" label="Updates & power" {active}>
  <UpdatesSection {updates} />
  <PowerSection {power} />
</SettingsPage>
