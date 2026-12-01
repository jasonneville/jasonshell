<script lang="ts">
  import { Button } from '../../ui';
  import { HOTKEY_ACTION_NAMES, HOTKEY_ACTIONS } from '../../lib/standardHotkeys';
  import CustomHotkeysEditor from './CustomHotkeysEditor.svelte';
  import type { HotkeyController } from './hotkeyController.svelte';

  let { hotkeys, settingsLoaded, dirty = false }: { hotkeys: HotkeyController; settingsLoaded: boolean; dirty?: boolean } = $props();
</script>

<section class="settings-section hotkey-settings" aria-labelledby="hotkeys-heading">
  <h3 id="hotkeys-heading">Keyboard shortcuts</h3>
  <p id="hotkey-help" class="settings-help">Click a shortcut, then press Ctrl or Alt with a letter, number, Space, or Backquote. Changes apply only when saved. Escape stops capture.</p>
  <div class="hotkey-list" data-setting-id="shortcuts.keyboard-shortcuts">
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
  <!-- Save and Cancel are always here; while the draft is dirty they become the sticky Shortcut draft bar. -->
  <div class="hotkey-actions" data-draft={dirty ? '' : undefined} role={dirty ? 'region' : undefined} aria-label={dirty ? 'Shortcut draft' : undefined}>
    {#if dirty}
      <p class="draft-note"><span class="draft-dot" aria-hidden="true"></span><span class="draft-title">Unsaved shortcut changes.</span> <span class="draft-help">Terminal keybindings save immediately.</span></p>
    {/if}
    <div class="speech-model-actions">
      <Button variant="primary" disabled={!settingsLoaded || hotkeys.busy} onclick={() => void hotkeys.save()}>{hotkeys.busy ? 'Saving shortcuts…' : 'Save shortcuts'}</Button>
      <Button disabled={!settingsLoaded || hotkeys.busy} onclick={hotkeys.cancel}>Cancel</Button>
    </div>
  </div>
</section>

<style>
  /* Keeps its line when empty: capture ends on blur, and Save must not move between press and release. */
  .hotkey-status { min-height: var(--js-leading-caption); }
  h3 { color: var(--js-color-text-strong); font: var(--js-type-body-strong); margin: 0; }

  .hotkey-actions { align-items: center; display: flex; flex-wrap: wrap; gap: var(--js-space-2); justify-content: space-between; }
  .hotkey-actions[data-draft] {
    background: var(--js-surface-raised);
    border: 1px solid var(--js-color-warning-border);
    border-radius: var(--js-radius-md);
    bottom: var(--js-space-2);
    box-shadow: var(--js-elevation-2);
    padding: var(--js-space-2) var(--js-space-2) var(--js-space-2) var(--js-space-3);
    position: sticky;
    z-index: var(--js-z-sticky);
  }
  .hotkey-actions:not([data-draft]) { justify-content: flex-start; }
  .draft-note { align-items: baseline; color: var(--js-color-text); display: flex; flex: 1 1 14rem; flex-wrap: wrap; font: var(--js-type-caption); gap: var(--js-space-1); margin: 0; min-width: 0; }
  .draft-dot { align-self: center; background: var(--js-color-warning-border); border-radius: var(--js-radius-full); flex: none; height: var(--js-space-2); width: var(--js-space-2); }
  .draft-title { color: var(--js-color-text-strong); font-weight: var(--js-weight-semibold); }
  .draft-help { color: var(--js-fg-muted); }
  @media (forced-colors: active) {
    .hotkey-actions[data-draft] { border-color: CanvasText; }
    .draft-dot { background: Mark; }
  }
</style>
