<script lang="ts">
  import { Button } from '../../ui';
  import StackConfirmDialog from '../../components/StackConfirmDialog.svelte';
  import { formatMegabytes, type UpdatesController } from './updatesController.svelte';

  let { updates }: { updates: UpdatesController } = $props();

  const status = $derived(updates.shown);
  const notes = $derived(status?.state === 'available' ? (status.notes?.trim() ?? '') : '');
  const hasActions = $derived(!['reading', 'disabled', 'installing'].includes(updates.phase));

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

<section class="settings-section" aria-labelledby="updates-heading">
  <div class="updates-header">
    <h2 id="updates-heading" bind:this={heading} tabindex="-1">Updates</h2>
    {#if updates.currentVersion}<span>Version {updates.currentVersion}</span>{/if}
  </div>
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
