<script lang="ts">
  import { tick } from 'svelte';
  import { Button } from '../../ui';
  import type { SystemPowerAction } from '../../lib/settingsPanel';
  import { POWER_ACTION_LABELS, type PowerController } from './powerExitControllers.svelte';

  let { power }: { power: PowerController } = $props();

  // Cancel-first, like the other confirmations: a pending request focuses Cancel (so Escape lands on the
  // confirmation, not the panel), and cancelling returns focus to the power button that asked.
  let cancelButton = $state<HTMLButtonElement | null>(null);
  let origin: HTMLElement | null = null;

  function request(action: SystemPowerAction, event: MouseEvent) {
    origin = event.currentTarget instanceof HTMLElement ? event.currentTarget : null;
    power.request(action);
  }

  $effect(() => {
    if (!power.pending) return;
    void tick().then(() => cancelButton?.focus());
  });

  async function cancel() {
    const returnTo = origin;
    origin = null;
    power.cancel();
    await tick();
    if (returnTo?.isConnected) returnTo.focus();
  }

  // Escape inside the inline confirmation cancels it; it must not reach the panel's close-on-Escape.
  function handleConfirmKeydown(event: KeyboardEvent) {
    if (event.key !== 'Escape') return;
    event.preventDefault();
    event.stopPropagation();
    if (!event.repeat) void cancel();
  }
</script>

<section class="settings-section power-zone" data-setting-id="updates-power.power" data-danger-zone="true" aria-labelledby="power-heading">
  <div class="power-zone-head">
    <svg class="power-zone-icon" viewBox="0 0 24 24" aria-hidden="true" focusable="false"><path d="M12 3v8M6.3 6.3a8 8 0 1 0 11.4 0" /></svg>
    <h3 id="power-heading">Power</h3>
  </div>
  <p class="power-zone-help">System power actions require confirmation before running.</p>
  <div class="settings-power-actions">
    <Button onclick={(event) => request('sleep', event)}>Sleep</Button>
    <Button onclick={(event) => request('restart', event)}>Restart</Button>
    <Button onclick={(event) => request('shutdown', event)}>Turn Off</Button>
  </div>
  {#if power.pending}
    <div
      class="settings-power-confirm"
      role="alertdialog"
      aria-labelledby="power-confirm-heading"
      aria-describedby="power-confirm-description"
      tabindex="-1"
      onkeydown={handleConfirmKeydown}
    >
      <h3 id="power-confirm-heading">Confirm {POWER_ACTION_LABELS[power.pending]}</h3>
      <p id="power-confirm-description">
        This will {POWER_ACTION_LABELS[power.pending].toLowerCase()} this PC.
      </p>
      {#if power.error}
        <p class="settings-power-error" role="alert">{power.error}</p>
      {/if}
      <div class="settings-power-confirm-actions">
        <Button bind:element={cancelButton} onclick={cancel}>Cancel</Button>
        <Button variant="danger" onclick={power.confirm}>
          {power.busy ? 'Working…' : `Confirm ${POWER_ACTION_LABELS[power.pending]}`}
        </Button>
      </div>
    </div>
  {/if}
</section>

<style>
  /* Outline danger zone: a tinted, danger-bordered card set apart from the update card. */
  .power-zone {
    background: color-mix(in srgb, var(--js-status-error) 6%, var(--js-color-surface-overlay));
    border-color: var(--js-stroke-danger);
    margin-top: var(--js-space-3);
    padding: var(--js-space-4);
  }

  .power-zone-head {
    align-items: center;
    display: flex;
    gap: var(--js-space-2);
  }

  .power-zone-icon {
    fill: none;
    height: 16px;
    stroke: var(--js-fg-danger);
    stroke-linecap: round;
    stroke-width: 1.8;
    width: 16px;
  }

  .power-zone-head h3 {
    color: var(--js-fg-strong);
    font: var(--js-type-subtitle);
    margin: 0;
  }

  .power-zone-help {
    color: var(--js-fg-muted);
    font: var(--js-type-caption);
    margin: 0;
  }

  @media (forced-colors: active) {
    .power-zone { border-color: CanvasText; }
    .power-zone-icon { stroke: CanvasText; }
  }
</style>
