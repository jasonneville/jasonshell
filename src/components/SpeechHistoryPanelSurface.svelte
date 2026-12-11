<script lang="ts">
  import './SpeechHistoryPanelSurface.css';
  import { onMount } from 'svelte';
  import { listenHere, subscribeAll } from '../ipc/subscriptions';
  import { createLatest } from '../lib/latest';
  import { handlePanelEscape } from '../lib/panelEscape';
  import { stateFeed } from '../lib/stateFeed.svelte';
  import type { SpeechHistoryEntry } from '../ipc/events';
  import AnchoredPanelCloseButton from './AnchoredPanelCloseButton.svelte';
  import { AssetIcon, IconButton, panelEnter, panelExit } from '../ui';
  import { MovablePanelChrome, MovablePanelController, PanelGrabDots, PanelStateChip } from '../ui/movablePanel';
  import { listenPanelGeometryPlaced } from '../lib/panelGeometryIpc';
  import {
    copySpeechHistoryTranscript,
    hideSpeechHistoryPanel,
    SPEECH_HISTORY_PANEL_CLOSED_EVENT,
    SPEECH_HISTORY_PANEL_OPEN_EVENT
  } from '../lib/speech';

  const contentCopyIconUrl = new URL(
    '../assets/icons/content_copy_24dp_E3E3E3_FILL0_wght300_GRAD0_opsz24.svg',
    import.meta.url
  ).href;

  // The list is the Rust `speech-history` feed: subscribed while the panel is open (its first snapshot is the list,
  // no pull), refreshed by Rust when a transcription ends, and released on close so no transcript is produced for a
  // closed panel. The renderer forgets the list on close as well.
  const historyFeed = stateFeed('speech-history');
  // The header is the move handle; Rust places the window and remembers the committed spot.
  const movable = new MovablePanelController();
  let releaseFeed: (() => void) | null = null;
  const latest = createLatest();
  let entries = $state.raw<SpeechHistoryEntry[]>([]);
  const loadFailed = $derived(historyFeed.error !== null || historyFeed.status === 'error' || historyFeed.status === 'closed');
  const loading = $derived(historyFeed.status !== 'idle' && historyFeed.value === undefined && !loadFailed);
  let copyingNonce = $state<number | null>(null);
  let copyErrorNonce = $state<number | null>(null);
  let dialogElement = $state<HTMLDivElement>();
  let token = latest.begin();

  function outcomeLabel(outcome: SpeechHistoryEntry['outcome']) {
    return outcome === 'copied'
      ? 'Copied to clipboard'
      : 'Not copied — clipboard unavailable';
  }

  /** An open always subscribes afresh (release, then follow), so a missed closed event cannot leave a stale list. */
  function followHistory() {
    releaseFeed?.();
    releaseFeed = historyFeed.start();
    token = latest.begin();
    copyingNonce = null;
    copyErrorNonce = null;
  }

  function stopFollowingHistory() {
    releaseFeed?.();
    releaseFeed = null;
    historyFeed.discard();
    entries = [];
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
    movable.flush();
    latest.retire();
    stopFollowingHistory();
    void hideSpeechHistoryPanel();
  }

  function handleKeydown(event: KeyboardEvent) {
    if (handlePanelEscape(event, closePanel)) event.stopPropagation();
  }

  function handleFocusLoss() {
    closePanel();
  }

  onMount(() => {
    const unsubscribe = subscribeAll([
      () => listenHere(SPEECH_HISTORY_PANEL_OPEN_EVENT, () => {
        dialogElement?.focus();
        followHistory();
      }),
      () => listenHere(SPEECH_HISTORY_PANEL_CLOSED_EVENT, () => {
        movable.flush();
        latest.retire();
        stopFollowingHistory();
        copyingNonce = null;
        copyErrorNonce = null;
      }),
      () => listenPanelGeometryPlaced((geometry) => movable.applyPlaced(geometry))
    ]);
    const stopSnapshots = historyFeed.onSnapshot((history) => {
      entries = history.slice(0, 5);
    });
    return () => {
      latest.retire();
      stopSnapshots();
      stopFollowingHistory();
      unsubscribe();
    };
  });
</script>

<svelte:window onkeydown={handleKeydown} onblur={handleFocusLoss} />

<div bind:this={dialogElement} class="speech-history-panel" {@attach panelEnter()} {@attach panelExit()} {@attach movable.root} role="dialog" tabindex="-1" aria-labelledby="speech-history-heading">
  <header class="speech-history-header" {@attach movable.handle}>
    <PanelGrabDots />
    <div class="speech-history-heading-copy">
      <span class="speech-history-kicker">Local session</span>
      <h1 id="speech-history-heading">Speech history</h1>
    </div>
    <PanelStateChip controller={movable} />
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
<MovablePanelChrome controller={movable} />
