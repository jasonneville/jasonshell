<script lang="ts">
  import { Button } from '../../ui';
  import type { SpeechModelController } from './speechModelController.svelte';

  let { speech }: { speech: SpeechModelController } = $props();
</script>

<section class="settings-section" aria-labelledby="speech-model-heading">
  <h3 id="speech-model-heading" class="speech-heading">Speech model</h3>
  <p class="settings-help">
    Download the Parakeet v2 speech model once, or choose a trusted Parakeet v2 int8 .tar, .tar.gz, .tgz, or folder yourself. JasonShell keeps a copy for offline use, including after restart. Archives need no manual extraction. Nothing downloads until you ask.
  </p>
  <div class="speech-model-actions" aria-busy={speech.locked}>
    {#if speech.canDownload}
      <Button data-setting-id="speech.download-speech-model" variant="primary" onclick={speech.download}>{speech.downloadLabel}</Button>
    {/if}
    {#if speech.downloading && !speech.verifying}
      <Button disabled={speech.cancelling} onclick={speech.cancelDownload}>Cancel download</Button>
    {/if}
    <Button data-setting-id="speech.import-speech-model" disabled={speech.locked} onclick={speech.importArchive}>
      {speech.busy ? 'Installing speech model…' : 'Import speech model'}
    </Button>
    <Button data-setting-id="speech.import-speech-model-folder" disabled={speech.locked} onclick={speech.importFolder}>
      Import speech model folder
    </Button>
  </div>
  {#if speech.downloading && !speech.verifying}
    <div
      class="speech-progress"
      role="progressbar"
      aria-label="Speech model download progress"
      aria-valuemin="0"
      aria-valuemax="100"
      aria-valuenow={speech.percent}
    >
      <div class="speech-progress-fill" style:width="{speech.percent}%"></div>
    </div>
  {/if}
  <p class:settings-success={speech.model?.state === 'ready'} class="settings-help" role="status" aria-live="polite">
    {speech.busy ? 'Choose an archive or folder; installation and validation may take a minute.' : speech.label}
  </p>
  {#if speech.error}
    <p class="settings-error" role="alert">{speech.error}</p>
  {/if}
</section>

<style>
  .speech-heading {
    color: var(--js-fg-strong);
    font: var(--js-type-body-strong);
    margin: 0;
  }

  .speech-progress {
    background: var(--js-fill-control);
    border-radius: var(--js-radius-full);
    height: 6px;
    overflow: hidden;
  }

  .speech-progress-fill {
    background: var(--js-fill-accent, currentColor);
    height: 100%;
  }
</style>
