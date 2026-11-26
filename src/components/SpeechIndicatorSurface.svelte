<script lang="ts">
  import { onMount } from 'svelte';
  import SpeechIndicatorOrb from './SpeechIndicatorOrb.svelte';
  import { subscribeAll } from '../ipc/subscriptions';
  import { listenSpeechVoiceLevel } from '../lib/speech';
  import { stateFeed } from '../lib/stateFeed.svelte';
  import { createSpeechIndicatorMeter, type SpeechIndicatorMeterSnapshot } from '../lib/speechIndicatorMeter';
  import { createSpeechIndicatorFill } from '../lib/speechIndicatorFill';

  const micIconUrl = new URL(
    '../assets/icons/mic_24dp_E3E3E3_FILL1_wght300_GRAD0_opsz24.svg',
    import.meta.url
  ).href;
  // Exact path from the packaged artwork above, used only for its internal
  // keyline. The original asset remains the actual alpha mask for all paint.
  const micOutlinePath = 'M409.04-449.04Q380-478.08 380-520v-240q0-41.92 29.04-70.96Q438.08-860 480-860q41.92 0 70.96 29.04Q580-801.92 580-760v240q0 41.92-29.04 70.96Q521.92-420 480-420q-41.92 0-70.96-29.04ZM450-130v-131.85q-99-11.31-164.5-84.92Q220-420.39 220-520h60q0 83 58.5 141.5T480-320q83 0 141.5-58.5T680-520h60q0 99.61-65.5 173.23Q609-273.16 510-261.85V-130h-60Z';

  // The pure meter owns the 0.035 speech threshold and 300ms word-gap hold.
  const holdMs = 300;
  // How long the outcome of a voice command stays up.
  const feedbackMs = 2500;
  // Outcome only: Rust never sends what was said, and a label comes from the command grammar.
  type CommandFeedback = { kind: string; label?: string | null };
  const feedbackText: Record<string, string> = {
    denied: 'Voice changes are off. Turn them on in Settings > Automation.',
    ambiguous: 'Heard something ambiguous',
    noMatch: "Didn't match a command",
    busy: 'Busy. Try again in a moment.',
    timeout: 'Timed out. Try again.',
    error: "The command didn't run"
  };
  // Visual full scale only: raw 0.5 fills the mic; speech detection is unchanged.
  const visualFullScale = 0.5;
  // Window visibility is owned by native; this surface only renders capture feedback.
  let activeNonce = $state<number | null>(null);
  const meter = createSpeechIndicatorMeter();
  let meterSnapshot: SpeechIndicatorMeterSnapshot = { showBars: false, level: 0 };
  let releaseTimer: ReturnType<typeof setTimeout> | undefined;
  let disposed = false;
  // The status is the Rust `speech-status` feed (the latest transition; this window alone also sees the busy
  // notice). Frames that repeat the payload already applied (a notify that changed nothing here) are skipped so a
  // feedback line's timer is not restarted by them.
  const statusFeed = stateFeed('speech-status');
  let lastApplied = '';
  let micLevel = $state(0);
  let feedback = $state.raw<{ ok: boolean; text: string } | null>(null);
  let feedbackTimer: ReturnType<typeof setTimeout> | undefined;
  let fill: ReturnType<typeof createSpeechIndicatorFill> | undefined;

  // Window visibility is owned by the native speech indicator controller: the
  // capability for this surface grants no window show/hide, so the renderer only
  // tracks the session nonce and resets its meter. This transparent,
  // pointer-ignoring surface never manages popup, overlay, or panel focus.
  function hideSpeechIndicator() {
    activeNonce = null;
    resetMeter();
  }

  function showSpeechIndicator(nonce: number) {
    if (activeNonce !== nonce) resetMeter();
    activeNonce = nonce;
  }

  function applyVoiceLevel(level: number) {
    const wasAudible = meter.update(level, performance.now());
    syncMeter();
    if (!meterSnapshot.showBars) {
      if (releaseTimer) clearTimeout(releaseTimer);
      releaseTimer = undefined;
      return;
    }
    if (!wasAudible) return;
    if (releaseTimer) clearTimeout(releaseTimer);
    releaseTimer = setTimeout(() => {
      syncMeter();
      releaseTimer = undefined;
    }, holdMs);
  }

  function syncMeter() {
    meterSnapshot = meter.snapshot(performance.now());
    fill?.setTarget(Math.min(1, meterSnapshot.level / visualFullScale));
  }

  function resetMeter() {
    meter.reset();
    meterSnapshot = { showBars: false, level: 0 };
    fill?.reset();
    if (releaseTimer) clearTimeout(releaseTimer);
    releaseTimer = undefined;
  }

  function describeFeedback(command: CommandFeedback): { ok: boolean; text: string } | null {
    if (command.kind === 'ran') return { ok: true, text: command.label ? `Ran ${command.label}` : 'Done' };
    const text = feedbackText[command.kind];
    return text ? { ok: false, text } : null;
  }

  function clearFeedback() {
    clearTimeout(feedbackTimer);
    feedbackTimer = undefined;
    feedback = null;
  }

  function showFeedback(command: CommandFeedback) {
    clearFeedback();
    feedback = describeFeedback(command);
    if (feedback) feedbackTimer = setTimeout(clearFeedback, feedbackMs);
  }

  type StatusUpdate = { status: string; nonce: number | null; command?: CommandFeedback | null };

  // A refused shortcut repeats the current status only to carry the notice: the session is untouched.
  function isBusyNotice(event: StatusUpdate) {
    return event.command?.kind === 'busy' && event.status !== 'commandDone';
  }

  function applySpeechStatus(event: StatusUpdate) {
    if (event.command && (event.status === 'commandDone' || isBusyNotice(event))) showFeedback(event.command);
    // Idle follows a finished command at once; the line outlives it and ends on its own timer.
    else if (event.status !== 'idle') clearFeedback();
    if (isBusyNotice(event)) return;
    if (event.status === 'recording' && event.nonce !== null) {
      showSpeechIndicator(event.nonce);
      return;
    }
    hideSpeechIndicator();
  }

  $effect(() => {
    // A feed that cannot deliver fails closed: no capture feedback stays up.
    if (statusFeed.status === 'error') hideSpeechIndicator();
  });

  onMount(() => {
    disposed = false;
    lastApplied = '';
    fill = createSpeechIndicatorFill((level) => { micLevel = level; });

    const stopStatus = statusFeed.onSnapshot((event) => {
      if (disposed) return;
      const key = JSON.stringify(event);
      if (key === lastApplied) return;
      lastApplied = key;
      // idle, transcribing, copied, commandDone, and error always end visible capture feedback.
      // Recording and meter updates remain nonce-scoped; terminal state must fail closed.
      applySpeechStatus(event);
    });
    const releaseStatus = statusFeed.start();
    // A value another start already held replays to this listener.
    if (statusFeed.value) {
      lastApplied = JSON.stringify(statusFeed.value);
      applySpeechStatus(statusFeed.value);
    }

    const unsubscribe = subscribeAll([
      () => listenSpeechVoiceLevel((event) => {
        if (!disposed && event.nonce === activeNonce) applyVoiceLevel(event.level);
      })
    ]);

    return () => {
      disposed = true;
      stopStatus();
      releaseStatus();
      resetMeter();
      clearFeedback();
      fill?.dispose();
      unsubscribe();
    };
  });

  // --mic-level is displayed paint, not the meter's unchanged raw snapshot.
</script>

<main class="speech-indicator" class:behind-feedback={feedback !== null} aria-hidden="true">
  <div class="mic-shell">
    <SpeechIndicatorOrb active={activeNonce !== null} />
    <span class="mic-glyph" style:--mic-level={micLevel} style:mask-image={`url("${micIconUrl}")`}>
      <svg class="mic-keyline" viewBox="0 -960 960 960" aria-hidden="true"><path d={micOutlinePath} /></svg>
    </span>
  </div>
</main>
<div class="command-feedback" role="status">
  {#if feedback}
    <p class="feedback-line" data-ok={feedback.ok ? '' : undefined}><span>{feedback.text}</span></p>
  {/if}
</div>

<style>
  :global(html), :global(body) { background: transparent; margin: 0; overflow: hidden; }
  .speech-indicator { align-items: center; display: flex; height: 100%; justify-content: center; pointer-events: none; width: 100%; }
  .behind-feedback { opacity: 0; }
  .command-feedback {
    align-items: center;
    display: flex;
    inset: 0;
    justify-content: center;
    pointer-events: none;
    position: fixed;
  }
  .feedback-line {
    align-items: center;
    background: var(--js-surface-flyout);
    border: 1px solid var(--js-stroke);
    border-radius: var(--js-radius-md);
    box-sizing: border-box;
    color: var(--js-fg);
    display: flex;
    font: var(--js-type-caption);
    gap: var(--js-space-2);
    margin: 0;
    max-height: 100%;
    max-width: 100%;
    padding: var(--js-space-0-5) var(--js-space-3);
  }
  .feedback-line::before {
    background: var(--js-fg-muted);
    border-radius: var(--js-radius-full);
    content: '';
    flex: 0 0 auto;
    height: 8px;
    width: 8px;
  }
  .feedback-line[data-ok]::before { background: var(--js-fg-success); }
  .feedback-line span {
    display: -webkit-box;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    overflow: hidden;
    overflow-wrap: anywhere;
  }
  .mic-shell {
    align-items: center;
    background: var(--js-color-accent, #c0d8e7);
    border-radius: 50%;
    box-sizing: border-box;
    display: flex;
    height: 40px;
    justify-content: center;
    padding: 8px;
    position: relative;
    overflow: hidden;
    isolation: isolate;
    width: 40px;
  }
  .mic-keyline { display: block; height: 100%; width: 100%; fill: none; stroke: var(--js-speech-orb-navy); stroke-width: 40; stroke-linejoin: round; }
  .mic-glyph {
    flex-shrink: 0;
    height: 24px;
    width: 24px;
    position: relative;
    z-index: 1;
    /* Paint within the asset's original y=100..830 path bounds. At .5,
       the stop positions match Cool alloy's selected 0 / .45 / .52 / 1. */
    background: linear-gradient(to bottom, var(--js-speech-orb-navy) 0%, #335371 calc((1 - var(--mic-level)) * (1 - 0.2 * var(--mic-level)) * 100%), #a3c2e0 calc((1 - var(--mic-level)) * (1 + 0.08 * var(--mic-level)) * 100%), #d7ebfa 100%);
    background-size: 100% 18.25px;
    background-position: center 2.5px;
    background-repeat: no-repeat;
    mask-size: contain;
    mask-position: center;
    mask-repeat: no-repeat;
  }
  /* The same navy ink/internal keyline remains legible on theme accents when
     WebGL is unavailable; no lighter fallback-only ink or backing disk. */
  @media (forced-colors: active) {
    .feedback-line::before,
    .feedback-line[data-ok]::before { background: CanvasText; forced-color-adjust: none; }
    .mic-shell { background: Canvas; outline: 1px solid CanvasText; outline-offset: -1px; forced-color-adjust: none; }
    .mic-glyph { background: CanvasText; }
    .mic-keyline { display: none; }
    .mic-shell:has(:global(canvas[style*="visibility: hidden"])) .mic-glyph { background: CanvasText; }
  }
</style>
