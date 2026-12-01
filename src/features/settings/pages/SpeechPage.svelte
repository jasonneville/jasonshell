<script lang="ts">
  import SpeechSection from '../SpeechSection.svelte';
  import SettingsPage from '../frame/SettingsPage.svelte';
  import type { SpeechModelController } from '../speechModelController.svelte';

  let { speech, active }: { speech: SpeechModelController; active: boolean } = $props();
</script>

<SettingsPage id="speech" label="Speech" {active}>
  <SpeechSection {speech} />
</SettingsPage>
