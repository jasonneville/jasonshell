<script lang="ts">
  import { Button } from '../../ui';
  import StackConfirmDialog from '../../components/StackConfirmDialog.svelte';
  import { formatMegabytes, type UpdatesController } from './updatesController.svelte';

  let { updates }: { updates: UpdatesController } = $props();

  const status = $derived(updates.shown);
  const notes = $derived(status?.state === 'available' ? (status.notes?.trim() ?? '') : '');
  const hasActions = $derived(!['reading', 'disabled', 'installing'].includes(updates.phase));

  // The update card's phase (contract §6.5): one of six presentation states over the updater's states.
  type CardPhase = 'current' | 'available' | 'downloading' | 'ready' | 'error' | 'disabled';
  const cardPhase = $derived.by((): CardPhase => {
    switch (updates.phase) {
      case 'available': return 'available';
      case 'downloading': return 'downloading';
      case 'readyToInstall':
      case 'installing': return 'ready';
      case 'error':
      case 'unreadable': return 'error';
      case 'disabled': return 'disabled';
      default: return 'current';
    }
  });
  const PHASE_LABELS: Record<CardPhase, string> = {
    current: 'Current',
    available: 'Available',
    downloading: 'Downloading',
    ready: 'Ready',
    error: 'Error',
    disabled: 'Off'
  };
  // Rail steps for an update in flight; decorative, the status line carries the words.
  const STEPS: readonly CardPhase[] = ['available', 'downloading', 'ready'];
  const stepIndex = $derived(STEPS.indexOf(cardPhase));

  let heading = $state<HTMLHeadingElement>();
  let actions = $state<HTMLDivElement>();
  let dialog = $state<HTMLDivElement>();

  // A phase change replaces the buttons. When that removes the focused one, focus goes to the heading: the next
  // control may mean something else, so it must not receive a key that is still held.
  let heldFocus = false;
  $effect.pre(() => {
    void updates.phase;
    const active = document.activeElement;
    heldFocus = Boolean(actions?.contains(active) || dialog?.contains(active));
  });
  $effect(() => {
    void updates.phase;
    if (heldFocus && document.activeElement === document.body) heading?.focus();
  });

  // The dialog handles Escape itself; this also covers focus that left it, before Settings would close.
  function handleEscape(event: KeyboardEvent) {
    if (event.key !== 'Escape' || updates.confirmingVersion === null) return;
    event.preventDefault();
    event.stopPropagation();
    if (!event.repeat) updates.cancelInstall();
  }
</script>

<svelte:window onkeydowncapture={handleEscape} />

<section class="settings-section update-card" data-setting-id="updates-power.updates" data-update-phase={cardPhase} aria-labelledby="updates-heading">
  <div class="updates-header">
    <div class="update-card-heading">
      <h3 id="updates-heading" bind:this={heading} tabindex="-1">Updates</h3>
      <span class="update-phase-pill" aria-hidden="true"><span class="update-phase-dot"></span>{PHASE_LABELS[cardPhase]}</span>
    </div>
    {#if updates.currentVersion}<span>Version {updates.currentVersion}</span>{/if}
  </div>
  {#if stepIndex >= 0}
    <ol class="update-steps" aria-hidden="true">
      {#each STEPS as step, index (step)}
        <li data-state={index < stepIndex ? 'done' : index === stepIndex ? 'now' : 'next'}>{PHASE_LABELS[step]}</li>
      {/each}
    </ol>
  {/if}
  <div class="updates-status" data-phase={updates.phase} role="status" aria-live="polite">
    <p class="updates-title">{updates.title}</p>
    {#if status?.state === 'disabled' || status?.state === 'error'}<p>{status.message}</p>{/if}
  </div>

  {#if status?.state === 'available'}
    {#if status.sizeBytes !== null}<p class="updates-detail">Download size: {formatMegabytes(status.sizeBytes)}</p>{/if}
    {#if notes}
      <!-- svelte-ignore a11y_no_noninteractive_tabindex (a scroll region needs a keyboard stop) -->
      <div class="updates-notes" role="region" aria-label="Release notes for version {status.version}" tabindex="0">{notes}</div>
    {/if}
  {:else if status?.state === 'downloading'}
    {@const total = status.totalBytes}
    {@const received = formatMegabytes(status.downloadedBytes)}
    <div class="updates-progress">
      {#if total}
        <progress max={total} value={status.downloadedBytes} aria-label="Download progress"></progress>
        <span>{received} of {formatMegabytes(total)} ({Math.min(100, Math.floor((status.downloadedBytes / total) * 100))}%)</span>
      {:else}
        <progress aria-label="Download progress"></progress>
        <span>{received} downloaded</span>
      {/if}
    </div>
  {:else if status?.state === 'readyToInstall'}
    <p class="updates-detail">The download passed its signature check. Nothing installs until you confirm. If you leave it, it is discarded after 30 minutes.</p>
  {/if}

  {#if updates.error}<p class="settings-error" role="alert">{updates.error}</p>{/if}

  {#if hasActions}
    <div class="updates-actions" bind:this={actions}>
      {#if updates.phase === 'unreadable'}
        <Button busy={updates.retrying} onclick={updates.retry}>Try again</Button>
      {/if}
      {#if status?.state === 'available' || status?.state === 'downloading'}
        <Button variant="primary" busy={status.state === 'downloading'} onclick={updates.download}>Download update</Button>
      {/if}
      {#if status?.state === 'readyToInstall'}
        <Button variant="primary" busy={updates.installRequested} disabled={updates.cancelling} onclick={updates.openInstall}>Install update</Button>
        <Button busy={updates.cancelling} disabled={updates.installRequested} onclick={updates.cancel}>Discard download</Button>
      {/if}
      {#if status?.state === 'idle' || status?.state === 'checking' || status?.state === 'upToDate' || status?.state === 'available' || status?.state === 'error'}
        <Button busy={status.state === 'checking'} onclick={updates.check}>Check for updates</Button>
      {/if}
      {#if status?.state === 'checking' || status?.state === 'downloading'}
        <Button busy={updates.cancelling} onclick={updates.cancel}>Cancel</Button>
      {/if}
    </div>
  {/if}
</section>
{#if updates.confirmingVersion !== null}
  <div bind:this={dialog}>
    <StackConfirmDialog
      title="Install version {updates.confirmingVersion}?"
      message="JasonShell will close, then start again once the update is installed. Unsaved work will be lost. JasonShell-owned jobs and terminal sessions will stop. Other applications stay open."
      confirmLabel="Close and install"
      initialFocus="cancel"
      dismissOnBackdrop={false}
      returnFocus={updates.origin}
      onCancel={updates.cancelInstall}
      onConfirm={() => void updates.confirmInstall()}
    />
  </div>
{/if}

<style>
  .update-card {
    border-left: 3px solid var(--update-tone, var(--js-color-border-soft));
    padding: var(--js-space-4);
  }

  .update-card[data-update-phase='available'],
  .update-card[data-update-phase='downloading'],
  .update-card[data-update-phase='ready'] {
    --update-tone: var(--js-fill-accent);
  }

  .update-card[data-update-phase='current'] {
    --update-tone: var(--js-fg-success);
  }

  .update-card[data-update-phase='error'] {
    --update-tone: var(--js-stroke-danger);
  }

  .update-card[data-update-phase='disabled'] {
    --update-tone: var(--js-fg-subtle);
  }

  .update-card-heading {
    align-items: center;
    display: flex;
    flex-wrap: wrap;
    gap: var(--js-space-2);
  }

  .update-card-heading h3 {
    color: var(--js-fg-strong);
    font: var(--js-type-subtitle);
    margin: 0;
  }

  .update-card-heading h3:focus:not(:focus-visible) {
    outline: none;
  }

  .update-phase-pill {
    align-items: center;
    border: 1px solid var(--js-stroke-soft);
    border-radius: var(--js-radius-full);
    color: var(--js-fg);
    display: inline-flex;
    font: var(--js-type-caption);
    gap: var(--js-space-1-5);
    padding: 0 var(--js-space-2);
  }

  .update-phase-dot {
    background: var(--update-tone, var(--js-fg-muted));
    border-radius: var(--js-radius-full);
    height: 8px;
    width: 8px;
  }

  .update-steps {
    counter-reset: step;
    display: grid;
    gap: var(--js-space-1);
    grid-template-columns: repeat(3, minmax(0, 1fr));
    list-style: none;
    margin: 0;
    padding: 0;
  }

  .update-steps li {
    border-top: 3px solid var(--js-stroke-soft);
    color: var(--js-fg-muted);
    font: var(--js-type-caption);
    padding-top: var(--js-space-1);
  }

  .update-steps li[data-state='done'] {
    border-top-color: var(--js-fill-accent);
  }

  .update-steps li[data-state='now'] {
    border-top-color: var(--js-fill-accent);
    color: var(--js-fg-strong);
    font-weight: var(--js-weight-semibold);
  }

  @media (forced-colors: active) {
    .update-phase-dot { background: CanvasText; forced-color-adjust: none; }
    .update-steps li[data-state='done'],
    .update-steps li[data-state='now'] { border-top-color: Highlight; }
  }
</style>
