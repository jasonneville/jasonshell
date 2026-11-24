<script lang="ts">
  import { Button } from '../../ui';
  import StackConfirmDialog from '../../components/StackConfirmDialog.svelte';
  import type { ExitController } from './powerExitControllers.svelte';

  let { exit }: { exit: ExitController } = $props();
</script>

<section class="settings-section settings-exit" data-js-theme-scope aria-labelledby="jasonshell-exit-heading">
  <h2 id="jasonshell-exit-heading">JasonShell</h2>
  <p class="settings-help">Exit JasonShell without turning off this PC.</p>
  <Button variant="danger" disabled={exit.exiting} onclick={exit.open}>Exit JasonShell</Button>
  {#if exit.exiting}<p role="status">Exiting JasonShell…</p>{/if}
  {#if exit.error}<p class="settings-error" role="alert">{exit.error}</p>{/if}
</section>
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
