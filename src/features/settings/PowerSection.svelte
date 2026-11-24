<script lang="ts">
  import { Button } from '../../ui';
  import { POWER_ACTION_LABELS, type PowerController } from './powerExitControllers.svelte';

  let { power }: { power: PowerController } = $props();
</script>

<section class="settings-section" aria-labelledby="power-heading">
  <h2 id="power-heading">Power</h2>
  <p class="settings-help">System power actions require confirmation before running.</p>
  <div class="settings-power-actions">
    <Button onclick={() => power.request('sleep')}>Sleep</Button>
    <Button onclick={() => power.request('restart')}>Restart</Button>
    <Button onclick={() => power.request('shutdown')}>Turn Off</Button>
  </div>
  {#if power.pending}
    <div
      class="settings-power-confirm"
      role="alertdialog"
      aria-labelledby="power-confirm-heading"
      aria-describedby="power-confirm-description"
    >
      <h3 id="power-confirm-heading">Confirm {POWER_ACTION_LABELS[power.pending]}</h3>
      <p id="power-confirm-description">
        This will {POWER_ACTION_LABELS[power.pending].toLowerCase()} this PC.
      </p>
      {#if power.error}
        <p class="settings-power-error" role="alert">{power.error}</p>
      {/if}
      <div class="settings-power-confirm-actions">
        <Button onclick={power.cancel}>Cancel</Button>
        <Button variant="danger" onclick={power.confirm}>
          {power.busy ? 'Working…' : `Confirm ${POWER_ACTION_LABELS[power.pending]}`}
        </Button>
      </div>
    </div>
  {/if}
</section>
