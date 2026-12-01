<script lang="ts">
  import { InlineStatus, Switch } from '../../ui';
  import StackConfirmDialog from '../../components/StackConfirmDialog.svelte';
  import type { AutomationController, AutomationFlag } from './automationController.svelte';

  let { automation, settingsLoaded }: { automation: AutomationController; settingsLoaded: boolean } = $props();

  // Where the confirmation returns focus.
  let origin: HTMLElement | null = null;

  const CONFIRM: Record<AutomationFlag, { title: string; message: string }> = {
    allowMutations: {
      title: 'Allow automation to make changes?',
      message:
        'Any program running under your Windows account will be able to pass --allow-local-automation to run or stop a Quick Command, change volume, theme and window layout, start dictation or voice commands, and open folders. Quick Commands can run programs on this PC.'
    },
    allowVoiceMutations: {
      title: 'Allow voice commands to make changes?',
      message:
        'Anyone your microphone hears while voice command is listening will be able to run or stop a Quick Command, change volume or mute, switch theme and snap windows. Quick Commands can run programs on this PC.'
    }
  };
</script>

<div class="settings-section automation">

  <Switch
    data-setting-id="automation.allow-automation-changes"
    checked={automation.flags.allowMutations}
    label="Allow automation to make changes"
    disabled={!settingsLoaded}
    aria-describedby="automation-mutations-help"
    onclick={(event) => { origin = event.currentTarget; }}
    onchange={(on) => automation.request('allowMutations', on, origin)}
  />
  <p id="automation-mutations-help" class="settings-help">
    Command-line automation always needs <code>--allow-local-automation</code>. While this is off it can only read status
    and open panels. On, it can also run or stop a Quick Command, set volume and mute, switch theme, snap the active
    window, start dictation or voice commands, and open a folder. It can never delete anything or change these settings.
  </p>

  <Switch
    data-setting-id="automation.allow-voice-changes"
    checked={automation.flags.allowVoiceMutations}
    label="Allow voice commands to make changes"
    disabled={!settingsLoaded}
    aria-describedby="automation-voice-help"
    onclick={(event) => { origin = event.currentTarget; }}
    onchange={(on) => automation.request('allowVoiceMutations', on, origin)}
  />
  <p id="automation-voice-help" class="settings-help">
    Voice navigation, such as opening panels and searching, always works. Turn this on to let voice commands also run or
    stop a Quick Command, change volume or mute, switch theme and snap windows.
  </p>

  {#if automation.error}
    <InlineStatus tone="error">{automation.error}</InlineStatus>
  {/if}
</div>
{#if automation.confirming}
  <StackConfirmDialog
    title={CONFIRM[automation.confirming].title}
    message={CONFIRM[automation.confirming].message}
    confirmLabel="Allow changes"
    returnFocus={automation.origin}
    onCancel={automation.cancel}
    onConfirm={automation.confirm}
  />
{/if}

<style>
  code {
    color: var(--js-fg);
    font-family: var(--js-font-mono);
    font-size: var(--js-text-caption);
    overflow-wrap: anywhere;
    user-select: text;
  }
</style>
