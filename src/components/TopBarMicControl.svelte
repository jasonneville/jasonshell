<script lang="ts">
  import { onMount, untrack } from 'svelte';
  import {
    INITIAL_MIC_CONTROL_MODEL,
    MIC_CONTROL_PRESENTATION,
    acceptSpeechStart,
    acceptSpeechStop,
    beginSpeechStart,
    beginSpeechStop,
    failSpeechCommand,
    normalizeSpeechCommandError,
    reduceSpeechEvent,
    settleSpeechCommand,
    speechControlLabel,
    type MicControlModel
  } from '../features/top-bar/micControlState';
  import {
    SPEECH_HISTORY_PANEL_CLOSED_EVENT,
    captureSpeechPasteTarget,
    hideSpeechHistoryPanel,
    showSpeechHistoryPanel,
    startSpeechCapture,
    stopSpeechCapture
  } from '../lib/speech';
  import { listenHere, subscribeAll } from '../ipc/subscriptions';
  import { createLauncherPressGuard } from '../lib/launcherPress';
  import MeltActionButton from './melt/MeltActionButton.svelte';
  import { stateFeed } from '../lib/stateFeed.svelte';

  import type { SpeechHotkeyActivation } from '../ipc/events.js';

  const micIconUrl = new URL(
    '../assets/icons/mic_24dp_E3E3E3_FILL1_wght300_GRAD0_opsz24.svg',
    import.meta.url
  ).href;

  let micModel = $state.raw<MicControlModel>(INITIAL_MIC_CONTROL_MODEL);
  let disposed = false;
  let pasteTargetCapture: Promise<number> | null = null;
  let pendingStopNonce: number | null = null;
  const micPresentation = $derived(MIC_CONTROL_PRESENTATION[micModel.state]);
  const micLabel = $derived(speechControlLabel(micModel));

  // The session state follows the Rust `speech-status` feed (the latest transition; the busy notice is not part of
  // this window's payload). A frame that repeats the payload already applied changes nothing here.
  const statusFeed = stateFeed('speech-status');
  let lastApplied = '';

  $effect(() => {
    if (statusFeed.status !== 'error') return;
    untrack(() => {
      if (!disposed) micModel = failSpeechCommand(micModel);
    });
  });

  onMount(() => {
    disposed = false;
    lastApplied = '';
    const stop = statusFeed.onSnapshot((event) => {
      if (disposed) return;
      const key = JSON.stringify(event);
      if (key === lastApplied) return;
      lastApplied = key;
      micModel = reduceSpeechEvent(micModel, event);
    });
    const release = statusFeed.start();
    // Registered at mount: native reports every dismissal (blur, Escape, toggle) through this event.
    const stopHistoryClosed = subscribeAll([
      () => listenHere(SPEECH_HISTORY_PANEL_CLOSED_EVENT, () => { historyOpen = false; launcherPress.markClosed(); })
    ]);
    return () => {
      disposed = true;
      pendingStopNonce = null;
      stop();
      release();
      stopHistoryClosed();
    };
  });

  export async function toggleSpeech(activation?: SpeechHotkeyActivation) {
    if (activation?.kind === 'stop' && micModel.state === 'starting') {
      pendingStopNonce = activation.nonce;
      return;
    }
    if (activation?.kind === 'stop' && (micModel.state !== 'recording' || activation.nonce !== micModel.nonce)) return;
    if (activation?.kind === 'start' && micModel.state !== 'idle' && !(micModel.state === 'error' && micModel.nonce === null)) return;
    if (micModel.state === 'idle' || (micModel.state === 'error' && micModel.nonce === null)) {
      micModel = beginSpeechStart(micModel);
      // Native hotkeys already prepared their target before this UI callback.
      const targetCapture = activation?.kind === 'start' ? Promise.resolve(activation.reservationId) : (pasteTargetCapture ?? captureSpeechPasteTarget(false));
      pasteTargetCapture = null;
      await settleSpeechCommand(
        targetCapture.then((reservationId) => startSpeechCapture(activation?.kind === 'start' ? { reservationId, intent: activation.intent } : { reservationId })),
        () => disposed,
        (response) => {
          micModel = acceptSpeechStart(micModel, response);
          const deferredNonce = pendingStopNonce;
          pendingStopNonce = null;
          if (deferredNonce !== response.nonce || micModel.state !== 'recording') return;
          const nonce = response.nonce;
          micModel = beginSpeechStop(micModel);
          void settleSpeechCommand(
            stopSpeechCapture({ nonce }),
            () => disposed,
            (stopped) => { micModel = acceptSpeechStop(micModel, stopped); },
            (error) => { micModel = failSpeechCommand(micModel, normalizeSpeechCommandError(error)); }
          );
        },
        (error) => {
          pendingStopNonce = null;
          micModel = failSpeechCommand(micModel, normalizeSpeechCommandError(error));
        }
      );
      return;
    }
    if (micModel.state === 'recording' && micModel.nonce !== null) {
      const nonce = micModel.nonce;
      micModel = beginSpeechStop(micModel);
      await settleSpeechCommand(
        stopSpeechCapture({ nonce }),
        () => disposed,
        (response) => { micModel = acceptSpeechStop(micModel, response); },
        (error) => {
          micModel = failSpeechCommand(micModel, normalizeSpeechCommandError(error));
        }
      );
    }
  }

  // The history flyout opens from the context menu gesture. A right-button press on the open control blurs the flyout
  // and native hides it before the `contextmenu` event arrives: close at once and swallow that event (DISMISS-04).
  let historyOpen = false;
  const launcherPress = createLauncherPressGuard({
    button: 2,
    isOpen: () => historyOpen,
    close: closeSpeechHistory,
    now: () => performance.now()
  });

  function closeSpeechHistory() {
    historyOpen = false;
    void hideSpeechHistoryPanel().catch(() => undefined);
  }

  function toggleSpeechHistory(anchor: HTMLElement) {
    pasteTargetCapture = null;
    if (historyOpen) {
      closeSpeechHistory();
      return;
    }
    const rect = anchor.getBoundingClientRect();
    historyOpen = true;
    void showSpeechHistoryPanel({
      anchorLeft: rect.left,
      anchorWidth: rect.width
    }).catch(() => {
      historyOpen = false;
    });
  }

  function handleMicPointerDown(event: PointerEvent) {
    launcherPress.pointerdown(event);
    capturePasteTargetBeforeMicFocus(event);
  }

  function capturePasteTargetBeforeMicFocus(event: PointerEvent) {
    if (event.button === 0 && event.isPrimary && (micModel.state === 'idle' || (micModel.state === 'error' && micModel.nonce === null))) {
      pasteTargetCapture = captureSpeechPasteTarget();
    }
  }

  function openSpeechHistory(event: MouseEvent) {
    pasteTargetCapture = null;
    event.preventDefault();
    event.stopPropagation();
    if (launcherPress.consumeClick(event)) return;
    toggleSpeechHistory(event.currentTarget as HTMLElement);
  }

  function handleSpeechHistoryKeydown(event: KeyboardEvent) {
    if (event.key === 'ContextMenu' || (event.shiftKey && event.key === 'F10')) {
      event.preventDefault();
      event.stopPropagation();
      toggleSpeechHistory(event.currentTarget as HTMLElement);
    }
  }
</script>

  <div
    class="mic-control"
    style:--mic-icon-url={`url("${micIconUrl}")`}
  >
  <MeltActionButton
    class={`mic-button mic-button--${micModel.state}`}
    ariaLabel={micLabel}
    ariaHaspopup="dialog"
    ariaPressed={micPresentation.pressed}
    disabled={micPresentation.disabled || (micModel.state === 'error' && micModel.nonce !== null)}
    tooltip={micLabel}
    onClick={() => { void toggleSpeech(); }}
    onPointerDown={handleMicPointerDown}
    onPointerUp={launcherPress.pointerup}
    onContextMenu={openSpeechHistory}
    onKeyDown={handleSpeechHistoryKeydown}
  >
    <span class="mic-glyph" aria-hidden="true"></span>
    {#if micModel.state === 'stopping' || micModel.state === 'transcribing'}
      <span class="mic-progress-spinner" aria-hidden="true"></span>
    {/if}
    {#if micModel.state === 'copied'}
      <span class="mic-copy-check" aria-hidden="true">✓</span>
    {/if}
  </MeltActionButton>
  <span class="mic-status" role="status" aria-live="polite">{micModel.announcement}</span>
</div>
