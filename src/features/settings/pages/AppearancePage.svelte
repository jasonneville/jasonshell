<script lang="ts">
  import { Button } from '../../../ui';
  import type ThemeEditor from '../../../components/ThemeEditor.svelte';
  import AppearanceSection from '../AppearanceSection.svelte';
  import SettingsPage from '../frame/SettingsPage.svelte';
  import type { BackdropController } from '../backdropController.svelte';
  import type { ShellSettingsController } from '../shellSettingsController.svelte';

  let { shell, backdrop, active, themeEditor = $bindable() }: {
    shell: ShellSettingsController;
    backdrop: BackdropController;
    active: boolean;
    themeEditor?: ReturnType<typeof ThemeEditor>;
  } = $props();

  // The old footer Reset: presentation preferences plus the theme selection.
  function resetPresentation() {
    shell.resetPresentation();
    themeEditor?.resetPresentationTheme();
  }
</script>

<SettingsPage id="appearance" label="Appearance" {active}>
  {#snippet actions()}
    <Button size="sm" icon="refresh" onclick={resetPresentation}>Reset presentation</Button>
  {/snippet}
  <AppearanceSection {shell} {backdrop} bind:themeEditor />
</SettingsPage>
