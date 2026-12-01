<script lang="ts">
  import { Button } from '../../ui';
  import type { SpeechModelController } from './speechModelController.svelte';

  let { speech }: { speech: SpeechModelController } = $props();
</script>

<section class="settings-section" aria-labelledby="speech-model-heading">
  <h3 id="speech-model-heading" class="speech-heading">Speech model</h3>
  <p class="settings-help">
     Choose a trusted Parakeet v2 int8 .tar, .tar.gz, .tgz, or folder once. JasonShell copies the model for offline use, including after restart. Archives need no manual extraction.
  </p>
  <div class="speech-model-actions" aria-busy={speech.busy}>
    <Button data-setting-id="speech.import-speech-model" disabled={speech.busy} onclick={speech.importArchive}>
      {speech.busy ? 'Installing speech model…' : 'Import speech model'}
    </Button>
    <Button data-setting-id="speech.import-speech-model-folder" disabled={speech.busy} onclick={speech.importFolder}>
      Import speech model folder
    </Button>
  </div>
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
</style>
