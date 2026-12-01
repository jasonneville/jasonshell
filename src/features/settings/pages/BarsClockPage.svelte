<script lang="ts">
  import ClockSection from '../ClockSection.svelte';
  import ShellBarsSection from '../ShellBarsSection.svelte';
  import SettingsPage from '../frame/SettingsPage.svelte';
  import type { ShellSettingsController } from '../shellSettingsController.svelte';

  let { shell, active }: { shell: ShellSettingsController; active: boolean } = $props();
</script>

<SettingsPage id="bars-clock" label="Bars & clock" {active}>
  <ClockSection {shell} />
  <ShellBarsSection {shell} />
</SettingsPage>
