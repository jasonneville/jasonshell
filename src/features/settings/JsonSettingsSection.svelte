<script lang="ts">
  import { Button, Select } from '../../ui';
  import { DEFAULT_QUICK_COMMAND_COMPLETION_SOUND, QUICK_COMMAND_COMPLETION_SOUND_OPTIONS } from '../../lib/quickCommands';
  import { defaultStackBrowserSettings } from '../../lib/settings';
  import { STACK_TERMINAL_PROFILE_OPTIONS } from '../../lib/stackPopup';
  import type { ShellSettingsController } from './shellSettingsController.svelte';

  let { shell }: { shell: ShellSettingsController } = $props();

  const stackTerminalProfileOptions = STACK_TERMINAL_PROFILE_OPTIONS.map((option) => ({
    value: option.value,
    label: option.label
  }));
  const completionSoundOptions = QUICK_COMMAND_COMPLETION_SOUND_OPTIONS.map((option) => ({ ...option }));
  const DEFAULT_STACK_TERMINAL_PROFILE = defaultStackBrowserSettings().terminalProfile;

  const stackModified = $derived(shell.selectedStackTerminalProfile !== DEFAULT_STACK_TERMINAL_PROFILE);
  const soundModified = $derived(shell.selectedCompletionSound !== DEFAULT_QUICK_COMMAND_COMPLETION_SOUND);
  const modifiedCount = $derived(Number(stackModified) + Number(soundModified));
</script>

<section class="ledger" aria-labelledby="json-shell-heading">
  <div class="ledger-head">
    <h3 id="json-shell-heading">JSON shell settings</h3>
    <span class="ledger-count">{modifiedCount === 0 ? 'All defaults' : `${modifiedCount} modified`}</span>
  </div>
  <fieldset class="ledger-rows" disabled={!shell.loaded}>
    <div class="ledger-row" data-setting-id="advanced.stack-browser-terminal" data-modified={stackModified ? '' : undefined}>
      <div class="ledger-label">
        <span class="ledger-name">Stack Browser terminal</span>
        <code id="ledger-stack-key">stackTerminalProfile</code>
      </div>
      <div class="ledger-control">
        <Select
          aria-label="Stack Browser terminal"
          aria-describedby="ledger-stack-key"
          value={shell.selectedStackTerminalProfile}
          options={stackTerminalProfileOptions}
          onchange={shell.handleStackTerminalProfileChange}
        />
      </div>
      <span class="ledger-marker">{#if stackModified}Modified{/if}</span>
    </div>
    <div class="ledger-row" data-setting-id="advanced.completion-sound" data-modified={soundModified ? '' : undefined}>
      <div class="ledger-label">
        <span class="ledger-name">Completion sound</span>
        <code id="ledger-sound-key">quickCommands.completionSound</code>
      </div>
      <div class="ledger-control">
        <Select
          aria-label="Completion sound"
          aria-describedby="ledger-sound-key"
          value={shell.selectedCompletionSound}
          options={completionSoundOptions}
          onchange={shell.handleCompletionSoundChange}
        />
        <Button size="sm" icon="speaker" onclick={() => void shell.previewCompletionSound()}>Preview</Button>
      </div>
      <span class="ledger-marker">{#if soundModified}Modified{/if}</span>
    </div>
    {#if shell.completionSoundPreviewError}
      <p class="ledger-error" role="status">{shell.completionSoundPreviewError}</p>
    {/if}
  </fieldset>
  {#if shell.settingsError}
    <p class="ledger-error" role="alert">{shell.settingsError}</p>
  {/if}
</section>

<style>
  .ledger {
    background: var(--js-color-surface-overlay);
    border: 1px solid var(--js-color-border-soft);
    border-radius: var(--js-radius-md);
    display: grid;
    min-width: 0;
  }

  .ledger-head {
    align-items: baseline;
    border-bottom: 1px solid var(--js-color-border-soft);
    display: flex;
    flex-wrap: wrap;
    gap: var(--js-space-2);
    justify-content: space-between;
    padding: var(--js-space-2) var(--js-space-3);
  }

  .ledger-head h3 {
    color: var(--js-fg-strong);
    font: var(--js-type-body-strong);
    margin: 0;
  }

  .ledger-count {
    color: var(--js-fg-muted);
    font: var(--js-type-caption);
  }

  .ledger-rows {
    border: 0;
    display: grid;
    margin: 0;
    min-width: 0;
    padding: 0;
  }

  /* Compact row: label over stored key, control, Modified marker. */
  .ledger-row {
    align-items: center;
    border-left: 2px solid transparent;
    column-gap: var(--js-space-3);
    display: grid;
    grid-template-columns: minmax(0, 1fr) minmax(0, 15rem) 4.5rem;
    min-width: 0;
    padding: var(--js-space-2) var(--js-space-3);
  }

  .ledger-row + .ledger-row {
    border-top: 1px solid var(--js-color-border-soft);
  }

  .ledger-row[data-modified] {
    border-left-color: var(--js-fill-accent);
  }

  .ledger-label {
    display: grid;
    gap: var(--js-space-0-5);
    min-width: 0;
  }

  .ledger-name {
    color: var(--js-fg-strong);
    font: var(--js-type-body);
  }

  code {
    color: var(--js-fg-muted);
    font-family: var(--js-font-mono);
    font-size: var(--js-text-caption);
    overflow-wrap: anywhere;
    user-select: text;
  }

  .ledger-control {
    align-items: center;
    display: flex;
    gap: var(--js-space-1-5);
    min-width: 0;
  }

  .ledger-control :global(.melt-select-field) {
    flex: 1 1 auto;
    min-width: 0;
  }

  .ledger-marker {
    color: var(--js-fg-accent);
    font: var(--js-type-caption);
    font-weight: var(--js-weight-semibold);
    justify-self: end;
  }

  .ledger-error {
    color: var(--js-fg-danger);
    font: var(--js-type-caption);
    margin: 0;
    padding: var(--js-space-2) var(--js-space-3);
  }

  @media (max-width: 680px) {
    .ledger-row {
      grid-template-areas: 'label marker' 'control control';
      grid-template-columns: minmax(0, 1fr) auto;
      row-gap: var(--js-space-1-5);
    }

    .ledger-label { grid-area: label; }
    .ledger-control { grid-area: control; }
    .ledger-marker { grid-area: marker; }
  }

  @media (forced-colors: active) {
    .ledger-row[data-modified] { border-left-color: Highlight; }
  }
</style>
