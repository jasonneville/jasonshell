<script lang="ts">
  import './SettingsPanelSurface.css';
  import { onMount } from 'svelte';
  import { Button, IconButton, panelEnter, panelExit } from '../ui';
  import ThemeEditor from './ThemeEditor.svelte';
  import { hideSettingsPanel } from '../lib/settingsPanel';
  import AppearanceSection from '../features/settings/AppearanceSection.svelte';
  import AutomationSection from '../features/settings/AutomationSection.svelte';
  import ClockSection from '../features/settings/ClockSection.svelte';
  import ExitSection from '../features/settings/ExitSection.svelte';
  import HotkeysSection from '../features/settings/HotkeysSection.svelte';
  import JsonSettingsSection from '../features/settings/JsonSettingsSection.svelte';
  import PowerSection from '../features/settings/PowerSection.svelte';
  import SearchSection from '../features/settings/SearchSection.svelte';
  import ShellBarsSection from '../features/settings/ShellBarsSection.svelte';
  import SpeechSection from '../features/settings/SpeechSection.svelte';
  import TerminalKeybindingsSection from '../features/settings/TerminalKeybindingsSection.svelte';
  import { AutomationController } from '../features/settings/automationController.svelte';
  import UpdatesSection from '../features/settings/UpdatesSection.svelte';
  import { HotkeyController } from '../features/settings/hotkeyController.svelte';
  import { BackdropController } from '../features/settings/backdropController.svelte';
  import { ExitController, PowerController } from '../features/settings/powerExitControllers.svelte';
  import { ShellSettingsController } from '../features/settings/shellSettingsController.svelte';
  import { SpeechModelController } from '../features/settings/speechModelController.svelte';
  import { UpdatesController } from '../features/settings/updatesController.svelte';

  let themeEditor = $state<ReturnType<typeof ThemeEditor>>();

  // Hotkeys need the loaded shell settings; the shell settings seed the hotkey draft once loaded.
  const shell = new ShellSettingsController({ onLoaded: (settings) => hotkeys.setDraft(settings.hotkeys, settings.customHotkeys ?? []) });
  const hotkeys: HotkeyController = new HotkeyController({
    settingsLoaded: () => shell.loaded,
    currentHotkeys: () => shell.shellSettings.hotkeys,
    currentCustomHotkeys: () => shell.shellSettings.customHotkeys ?? [],
    replaceSettings: (settings) => shell.replaceSettings(settings)
  });
  const automation = new AutomationController(shell);
  const backdrop = new BackdropController(() => shell.preferences);
  const speech = new SpeechModelController();
  const power = new PowerController();
  const exit = new ExitController(() => themeEditor);
  const updates = new UpdatesController(() => themeEditor);

  onMount(() => {
    const disposers = [hotkeys.mount(), shell.mount(), backdrop.mount(), speech.mount(), updates.mount()];
    return () => {
      for (const dispose of disposers) dispose();
    };
  });

  function resetPresentation() {
    shell.resetPresentation();
    themeEditor?.resetPresentationTheme();
  }

  function closePanel() {
    if (exit.confirming || exit.exiting || updates.closing) return;
    hotkeys.stopCapture();
    void hideSettingsPanel().catch((error) => {
      console.error('Failed to hide settings panel', error);
    });
  }

  function handleWindowKeydown(event: KeyboardEvent) {
    if (event.key !== 'Escape') return;
    if (event.defaultPrevented) return;
    if (event.repeat) {
      event.preventDefault();
      return;
    }
    if (exit.confirming) {
      event.preventDefault();
      exit.cancel();
      return;
    }
    if (exit.exiting) {
      event.preventDefault();
      return;
    }
    if (document.querySelector('[aria-modal="true"]')) return;
    event.preventDefault();
    closePanel();
  }

  // A held Escape must not repeat through to nested dialogs before the window handler decides.
  function swallowRepeatedEscape(event: KeyboardEvent) {
    if (event.key === 'Escape' && event.repeat) {
      event.preventDefault();
      event.stopPropagation();
    }
  }
</script>

<svelte:window onblur={hotkeys.stopCapture} onkeydown={handleWindowKeydown} />
<svelte:document
  onvisibilitychange={() => { if (document.hidden) hotkeys.stopCapture(); }}
  onkeydowncapture={swallowRepeatedEscape}
/>

<main class="settings-panel" {@attach panelEnter()} {@attach panelExit()} aria-labelledby="settings-panel-title">
  <header class="settings-panel-header">
    <div>
      <p>JasonShell</p>
      <h1 id="settings-panel-title">Settings</h1>
    </div>
    <IconButton label="Close settings" icon="close" onclick={closePanel} />
  </header>

  <AppearanceSection {shell} {backdrop} bind:themeEditor />
  <ClockSection {shell} />
  <SearchSection {shell} />
  <AutomationSection {automation} settingsLoaded={shell.loaded} />
  <JsonSettingsSection {shell} />
  <SpeechSection {speech} />
  <HotkeysSection {hotkeys} settingsLoaded={shell.loaded} />
  <TerminalKeybindingsSection {shell} />
  <ShellBarsSection {shell} />
  <UpdatesSection {updates} />
  <PowerSection {power} />

  <footer class="settings-panel-footer">
    <Button onclick={resetPresentation}>Reset</Button>
    <Button variant="primary" onclick={closePanel}>Done</Button>
  </footer>
  <ExitSection {exit} />
</main>
