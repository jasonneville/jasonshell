<script lang="ts">
  import './SpeechHistoryPanelSurface.css';
  import { onMount } from 'svelte';
  import { listenHere, subscribeAll } from '../ipc/subscriptions';
  import { createLatest } from '../lib/latest';
  import type { SpeechHistoryEntry } from '../ipc/events';
  import AnchoredPanelCloseButton from './AnchoredPanelCloseButton.svelte';
  import { AssetIcon, IconButton } from '../ui';
  import {
    copySpeechHistoryTranscript,
    getSpeechHistory,
    hideSpeechHistoryPanel,
    SPEECH_HISTORY_PANEL_CLOSED_EVENT,
    SPEECH_HISTORY_PANEL_OPEN_EVENT
  } from '../lib/speech';

  const contentCopyIconUrl = new URL(
    '../assets/icons/content_copy_24dp_E3E3E3_FILL0_wght300_GRAD0_opsz24.svg',
    import.meta.url
  ).href;

  const latest = createLatest();
  let entries = $state.raw<SpeechHistoryEntry[]>([]);
  let loading = $state(false);
  let loadFailed = $state(false);
  let copyingNonce = $state<number | null>(null);
  let copyErrorNonce = $state<number | null>(null);
  let dialogElement = $state<HTMLDivElement>();
  let token = latest.begin();

  function outcomeLabel(outcome: SpeechHistoryEntry['outcome']) {
    return outcome === 'copied'
      ? 'Copied to clipboard'
      : 'Not copied — clipboard unavailable';
  }

  async function loadHistory() {
    const mine = (token = latest.begin());
    loading = true;
    loadFailed = false;
    copyingNonce = null;
    copyErrorNonce = null;
    try {
      const history = await getSpeechHistory();
      if (!latest.isCurrent(mine)) return;
      entries = history.slice(0, 5);
    } catch {
      if (!latest.isCurrent(mine)) return;
      entries = [];
      loadFailed = true;
    } finally {
      if (latest.isCurrent(mine)) loading = false;
    }
  }

  async function copyTranscript(entry: SpeechHistoryEntry) {
    const mine = token;
    copyingNonce = entry.nonce;
    copyErrorNonce = null;
    try {
      await copySpeechHistoryTranscript({ nonce: entry.nonce });
      if (!latest.isCurrent(mine)) return;
      entries = entries.map((candidate) => candidate.nonce === entry.nonce
        ? { ...candidate, outcome: 'copied' }
        : candidate);
    } catch {
      if (!latest.isCurrent(mine)) return;
      copyErrorNonce = entry.nonce;
    } finally {
      if (latest.isCurrent(mine) && copyingNonce === entry.nonce) {
        copyingNonce = null;
      }
    }
  }

  function closePanel() {
    latest.retire();
    void hideSpeechHistoryPanel();
  }

  function handleKeydown(event: KeyboardEvent) {
    if (event.key === 'Escape') {
      event.preventDefault();
      event.stopPropagation();
      closePanel();
    }
  }

  function handleFocusLoss() {
    closePanel();
  }

  onMount(() => {
    const unsubscribe = subscribeAll([
      () => listenHere(SPEECH_HISTORY_PANEL_OPEN_EVENT, () => {
        dialogElement?.focus();
        void loadHistory();
      }),
      () => listenHere(SPEECH_HISTORY_PANEL_CLOSED_EVENT, () => {
        latest.retire();
        entries = [];
        loading = false;
        loadFailed = false;
        copyingNonce = null;
        copyErrorNonce = null;
      })
    ]);
    return () => {
      latest.retire();
      unsubscribe();
    };
  });
</script>

<svelte:window onkeydown={handleKeydown} onblur={handleFocusLoss} />

<div bind:this={dialogElement} class="speech-history-panel" role="dialog" tabindex="-1" aria-labelledby="speech-history-heading">
  <header class="speech-history-header">
    <div class="speech-history-heading-copy">
      <span class="speech-history-kicker">Local session</span>
      <h1 id="speech-history-heading">Speech history</h1>
    </div>
    <AnchoredPanelCloseButton label="Close speech history" onClick={closePanel} />
  </header>

  <div class="speech-history-content">
    {#if loading}
      <p class="speech-history-state" role="status">Loading speech history…</p>
    {:else if loadFailed}
      <p class="speech-history-state">Speech history is unavailable.</p>
    {:else if entries.length === 0}
      <p class="speech-history-state">No speech transcriptions this session.</p>
    {:else}
      <ol aria-label="Recent speech transcriptions">
        {#each entries as entry (entry.nonce)}
          <li>
            <div class="speech-history-row-main">
              <p class="speech-history-transcript">{entry.transcript}</p>
              <IconButton
                class="speech-history-copy"
                label="Copy speech transcription"
                disabled={copyingNonce === entry.nonce}
                onclick={() => copyTranscript(entry)}
              >
                <AssetIcon src={contentCopyIconUrl} />
              </IconButton>
            </div>
            <span class:copied={entry.outcome === 'copied'}>{outcomeLabel(entry.outcome)}</span>
            {#if copyErrorNonce === entry.nonce}
              <p class="speech-history-copy-error">Copy failed. Try again.</p>
            {/if}
          </li>
        {/each}
      </ol>
    {/if}
  </div>
</div>
