<script lang="ts">
  import { Button } from '../../ui';
  import { HOTKEY_ACTION_NAMES, HOTKEY_ACTIONS } from '../../lib/standardHotkeys';
  import CustomHotkeysEditor from './CustomHotkeysEditor.svelte';
  import type { HotkeyController } from './hotkeyController.svelte';

  let { hotkeys, settingsLoaded }: { hotkeys: HotkeyController; settingsLoaded: boolean } = $props();
</script>

<section class="settings-section hotkey-settings" aria-labelledby="hotkeys-heading">
  <h2 id="hotkeys-heading">Keyboard shortcuts</h2>
  <p id="hotkey-help" class="settings-help">Click a shortcut, then press Ctrl or Alt with a letter, number, Space, or Backquote. Changes apply only when saved. Escape stops capture.</p>
  <div class="hotkey-list">
    {#each HOTKEY_ACTIONS as action (action)}
      <div class="hotkey-row">
        <span>{HOTKEY_ACTION_NAMES[action]}</span>
        <button type="button" class="hotkey-capture" data-hotkey-action={action}
          aria-label={`Capture ${HOTKEY_ACTION_NAMES[action]} shortcut`}
          aria-describedby={hotkeys.error ? 'hotkey-error' : 'hotkey-help'}
          aria-pressed={hotkeys.captureAction === action}
          disabled={!settingsLoaded || hotkeys.busy || !hotkeys.listenerReady}
          onclick={() => void hotkeys.startCapture(action)} onblur={hotkeys.stopCapture} onkeydown={hotkeys.captureBinding}>
          <kbd>{hotkeys.draft[action]}</kbd>
        </button>
      </div>
    {/each}
  </div>
  {#each hotkeys.inactiveHotkeys as binding (binding.action)}
    <p class="settings-error" role="status">{HOTKEY_ACTION_NAMES[binding.action]} ({binding.binding}) inactive: {binding.reason ?? 'Shortcut unavailable. Choose another binding and save.'}</p>
  {/each}
  <CustomHotkeysEditor {hotkeys} {settingsLoaded} />
  <p class="settings-help hotkey-status" role="status" aria-live="polite">
    {hotkeys.captureAction ? (hotkeys.capturePending ? 'Preparing safe shortcut capture…' : `Listening for ${hotkeys.captureName}…`) : hotkeys.notice}
  </p>
  {#if hotkeys.draftValidation && !hotkeys.error}
    <p class="settings-error" role="status">{hotkeys.draftValidation}</p>
  {/if}
  {#if hotkeys.error}
    <p id="hotkey-error" class="settings-error" role="alert">{hotkeys.error}</p>
  {/if}
  <Button class="hotkey-reset" disabled={!settingsLoaded || hotkeys.busy} onclick={hotkeys.reset}>Reset shortcuts to defaults</Button>
  <div class="speech-model-actions">
    <Button variant="primary" disabled={!settingsLoaded || hotkeys.busy} onclick={() => void hotkeys.save()}>{hotkeys.busy ? 'Saving shortcuts…' : 'Save shortcuts'}</Button>
    <Button disabled={!settingsLoaded || hotkeys.busy} onclick={hotkeys.cancel}>Cancel</Button>
  </div>
</section>

<style>
  /* Keeps its line when empty: capture ends on blur, and Save must not move between press and release. */
  .hotkey-status { min-height: var(--js-leading-caption); }
</style>
