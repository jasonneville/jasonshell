<script lang="ts">
  import { Button } from '../../ui';
  import StackConfirmDialog from '../../components/StackConfirmDialog.svelte';
  import SettingsPageIcon from './frame/SettingsPageIcon.svelte';
  import type { ExitController } from './powerExitControllers.svelte';

  // Lives in the Settings sidebar footer. In the narrow rail only the icon shows; the name stays for assistive tech.
  let { exit, compact = false }: { exit: ExitController; compact?: boolean } = $props();
</script>

<div class="settings-exit-footer">
  <Button
    class="settings-exit-button"
    variant="danger"
    disabled={exit.exiting}
    title={compact ? 'Exit JasonShell' : undefined}
    onclick={exit.open}
  >
    <SettingsPageIcon name="exit" />
    <span class="settings-exit-label">Exit JasonShell</span>
  </Button>
  {#if exit.exiting}<p class="settings-exit-note" role="status">Exiting JasonShell…</p>{/if}
  {#if exit.error}<p class="settings-error settings-exit-note" role="alert">{exit.error}</p>{/if}
</div>
{#if exit.confirming}
  <div class="settings-exit" data-js-theme-scope>
    <StackConfirmDialog
      title="Exit JasonShell?"
      message="Unsaved work will be lost. JasonShell-owned jobs and terminal sessions will stop. Other applications stay open."
      confirmLabel="Confirm exit"
      initialFocus="cancel"
      dismissOnBackdrop={false}
      returnFocus={exit.origin}
      onCancel={exit.cancel}
      onConfirm={() => void exit.confirm()}
    />
  </div>
{/if}
