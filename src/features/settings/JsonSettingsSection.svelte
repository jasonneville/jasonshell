<script lang="ts">
  import { Button, Select } from '../../ui';
  import { QUICK_COMMAND_COMPLETION_SOUND_OPTIONS } from '../../lib/quickCommands';
  import { WEB_SEARCH_ENGINES, type WebSearchEngine } from '../../lib/searchSettings';
  import { STACK_TERMINAL_PROFILE_OPTIONS } from '../../lib/stackPopup';
  import type { ShellSettingsController } from './shellSettingsController.svelte';

  let { shell }: { shell: ShellSettingsController } = $props();

  const stackTerminalProfileOptions = STACK_TERMINAL_PROFILE_OPTIONS.map((option) => ({
    value: option.value,
    label: option.label
  }));
  const webEngineLabels: Record<WebSearchEngine, string> = { google: 'Google', duckduckgo: 'DuckDuckGo', bing: 'Bing', brave: 'Brave' };
  const webEngineOptions = WEB_SEARCH_ENGINES.map((engine) => ({ value: engine, label: webEngineLabels[engine] }));
  const completionSoundOptions = QUICK_COMMAND_COMPLETION_SOUND_OPTIONS.map((option) => ({ ...option }));
</script>

<section class="settings-section" aria-labelledby="json-shell-heading">
  <h2 id="json-shell-heading">JSON shell settings</h2>
  <fieldset class="settings-select-guard" disabled={!shell.loaded}>
    <Select
      label="Stack Browser terminal"
      value={shell.selectedStackTerminalProfile}
      options={stackTerminalProfileOptions}
      onchange={shell.handleStackTerminalProfileChange}
    />
    <Select
      label="Web search engine"
      value={shell.selectedWebEngine}
      options={webEngineOptions}
      onchange={shell.handleWebEngineChange}
    />
    <Select
      label="Completion sound"
      value={shell.selectedCompletionSound}
      options={completionSoundOptions}
      onchange={shell.handleCompletionSoundChange}
    />
    <Button size="sm" onclick={() => void shell.previewCompletionSound()}>Preview</Button>
    {#if shell.completionSoundPreviewError}
      <p class="settings-error" role="status">{shell.completionSoundPreviewError}</p>
    {/if}
  </fieldset>
  {#if shell.settingsError}
    <p class="settings-error" role="alert">{shell.settingsError}</p>
  {/if}
</section>
