<script lang="ts">
  import { onMount } from 'svelte';
  import { listenHere, subscribeAll } from '../ipc/subscriptions';
  import { createLatest } from '../lib/latest';
  import { handlePanelEscape } from '../lib/panelEscape';
  import type { AudioState as AudioFeedState } from '../ipc/bindings.js';
  import { stateFeed } from '../lib/stateFeed.svelte';
  import {
    AUDIO_PANEL_CLOSED_EVENT,
    AUDIO_PANEL_OPEN_EVENT,
    hideAudioPanel,
    normalizeVolumePercent,
    setAppVolume,
    setDefaultAudioInputDevice,
    setDefaultAudioOutputDevice,
    setMasterVolume,
    type AudioState
  } from '../lib/audio';
  import AnchoredPanelCloseButton from './AnchoredPanelCloseButton.svelte';
  import { Button, InlineStatus, panelEnter, panelExit, Select, Skeleton } from '../ui';

  // The panel follows the Rust `audio` feed while it is visible: the first snapshot is the current state
  // (no pull), Rust polls the endpoints only while subscribed and pushes changes, and every mutation
  // notifies the feed. A hidden panel costs Rust nothing.
  const audioFeed = stateFeed('audio');
  let releaseFeed: (() => void) | null = null;
  let audioError = $state('');
  let audioState = $state.raw<AudioState | null>(null);
  const feedFailed = $derived(audioFeed.error !== null || audioFeed.status === 'error' || audioFeed.status === 'closed');
  const statusMessage = $derived(audioError || (feedFailed && !audioState ? 'Audio controls unavailable' : ''));
  const audioLoading = $derived(!audioState && !feedFailed);
  const audioCommands = createLatest();
  // Optimistic guard: while a slider or device command is in flight the panel keeps its local value.
  // Snapshots that arrived while commands were pending may predate their mutation, so they are never applied.
  // When the last pending command settles the panel resubscribes: the first frame of a subscription is read by
  // Rust after the mutation, so it is authoritative and replaces the local value. A command's own return value
  // is never state; the feed is.
  let pendingCommands = 0;
  // A failed command's message survives the authoritative frame that follows it.
  let keepErrorOnce = false;

  /** An open always subscribes afresh (release, then follow), so a missed closed event cannot leave a stale state. */
  function followAudioState() {
    releaseFeed?.();
    releaseFeed = audioFeed.start();
  }

  function stopFollowingAudioState() {
    releaseFeed?.();
    releaseFeed = null;
  }

  function receiveSnapshot(nextAudioState: AudioFeedState) {
    if (pendingCommands > 0) return;
    applyAudioState(nextAudioState, { clearError: !keepErrorOnce });
    keepErrorOnce = false;
  }

  function applyAudioState(nextAudioState: AudioFeedState, options: { clearError?: boolean } = {}) {
    audioState = {
      ...nextAudioState,
      // The wire carries a non-finite level as null.
      masterVolumePercent: normalizeVolumePercent(nextAudioState.masterVolumePercent ?? 0),
      sessions: nextAudioState.sessions.map((session) => ({
        ...session,
        volumePercent: normalizeVolumePercent(session.volumePercent ?? 0)
      }))
    };
    if (options.clearError ?? true) {
      audioError = '';
    }
  }

  /** Subscribes again: a fresh snapshot arrives (and recovers a feed that ended in an error). */
  function refreshAudioState() {
    stopFollowingAudioState();
    followAudioState();
  }

  function closeAudioPanel() {
    stopFollowingAudioState();
    void hideAudioPanel();
  }

  function audioVolumeLabel(value: number | null | undefined) {
    return `${normalizeVolumePercent(value ?? 0)}%`;
  }

  function updateMasterVolumeLocal(volumePercent: number) {
    audioState = {
      ...(audioState ?? {
        masterVolumePercent: volumePercent,
        inputDevices: [],
        outputDevices: [],
        sessions: []
      }),
      masterVolumePercent: volumePercent
    };
  }

  function updateSessionVolumeLocal(sessionId: string, volumePercent: number) {
    if (!audioState) {
      return;
    }
    audioState = {
      ...audioState,
      sessions: audioState.sessions.map((session) => (
        session.id === sessionId ? { ...session, volumePercent } : session
      ))
    };
  }

  function updateDefaultDeviceLocal(kind: 'input' | 'output', deviceId: string) {
    if (!audioState) {
      return;
    }
    audioState = kind === 'input'
      ? { ...audioState, defaultInputDeviceId: deviceId }
      : { ...audioState, defaultOutputDeviceId: deviceId };
  }

  function commitAudioCommand(command: Promise<unknown>) {
    const sequence = audioCommands.begin();
    pendingCommands += 1;
    command.catch((error) => {
      if (!audioCommands.isCurrent(sequence)) {
        return;
      }
      console.error('Failed to update audio state', error);
      audioError = 'Audio update failed';
      keepErrorOnce = true;
      // Rust kept its state, so nothing is pushed: show the last state the feed delivered.
      const lastKnown = audioFeed.value;
      if (lastKnown) applyAudioState(lastKnown, { clearError: false });
    }).finally(() => {
      pendingCommands -= 1;
      if (pendingCommands === 0) audioFeed.refresh().catch(() => undefined);
    });
  }

  function handleMasterVolumeInput(event: Event) {
    const volumePercent = normalizeVolumePercent(Number((event.currentTarget as HTMLInputElement).value));
    updateMasterVolumeLocal(volumePercent);
    commitAudioCommand(setMasterVolume(volumePercent));
  }

  function handleSessionVolumeInput(sessionId: string, event: Event) {
    const volumePercent = normalizeVolumePercent(Number((event.currentTarget as HTMLInputElement).value));
    updateSessionVolumeLocal(sessionId, volumePercent);
    commitAudioCommand(setAppVolume(sessionId, volumePercent));
  }

  function handleOutputDeviceChange(deviceId: string) {
    updateDefaultDeviceLocal('output', deviceId);
    commitAudioCommand(setDefaultAudioOutputDevice(deviceId));
  }

  function handleInputDeviceChange(deviceId: string) {
    updateDefaultDeviceLocal('input', deviceId);
    commitAudioCommand(setDefaultAudioInputDevice(deviceId));
  }

  function handleKeydown(event: KeyboardEvent) {
    handlePanelEscape(event, closeAudioPanel);
  }

  onMount(() => {
    const stopSnapshots = audioFeed.onSnapshot(receiveSnapshot);
    const unsubscribe = subscribeAll([
      () => listenHere(AUDIO_PANEL_OPEN_EVENT, followAudioState),
      () => listenHere(AUDIO_PANEL_CLOSED_EVENT, stopFollowingAudioState)
    ]);
    // The window may be built hidden ahead of a click (launcher prewarm): one snapshot read now, released as
    // soon as it lands, so the first open already has data and a hidden panel keeps no subscriber in Rust.
    const releaseMountRead = audioFeed.start();
    audioFeed.next().then(releaseMountRead, releaseMountRead);
    return () => {
      releaseMountRead();
      stopFollowingAudioState();
      stopSnapshots();
      unsubscribe();
    };
  });
</script>

<svelte:window onkeydown={handleKeydown} />

<div class="audio-panel surface" {@attach panelEnter()} {@attach panelExit()} id="audio-panel" role="dialog" aria-label="Sound controls">
  <div class="sound-panel-header">
    <strong>Sound</strong>
    <div class="sound-panel-actions">
      <Button size="sm" class="sound-refresh" aria-label="Refresh sound devices" onclick={refreshAudioState}>Refresh</Button>
      <AnchoredPanelCloseButton label="Close sound controls" onClick={closeAudioPanel} />
    </div>
  </div>
  {#if statusMessage}
    <InlineStatus tone="error" role="status">{statusMessage}</InlineStatus>
  {:else if audioLoading}
    <InlineStatus tone="loading">Loading audio controls…</InlineStatus>
    <Skeleton lines={4} height="24px" />
  {:else if audioState}
    <label class="sound-slider">
      <span>Master <strong>{audioVolumeLabel(audioState.masterVolumePercent)}</strong></span>
      <input
        type="range"
        min="0"
        max="100"
        value={audioState.masterVolumePercent}
        aria-label="Master volume"
        oninput={handleMasterVolumeInput}
      />
    </label>
    <Select
      native
      label="Output"
      value={audioState.defaultOutputDeviceId ?? ''}
      options={audioState.outputDevices.map((device) => ({ value: device.id, label: device.name }))}
      aria-label="Output audio device"
      onchange={handleOutputDeviceChange}
    />
    <Select
      native
      label="Input"
      value={audioState.defaultInputDeviceId ?? ''}
      options={audioState.inputDevices.map((device) => ({ value: device.id, label: device.name }))}
      aria-label="Input audio device"
      onchange={handleInputDeviceChange}
    />
    <div class="sound-apps" role="group" aria-label="Application volumes">
      {#if audioState.sessions.length}
        {#each audioState.sessions as session (session.id)}
          <label class="sound-slider app-volume">
            <span>{session.name} <strong>{audioVolumeLabel(session.volumePercent)}</strong></span>
            <input
              type="range"
              min="0"
              max="100"
              value={session.volumePercent}
              aria-label={`${session.name} volume`}
              oninput={(event) => handleSessionVolumeInput(session.id, event)}
            />
          </label>
        {/each}
      {:else}
        <p class="sound-status">No active app audio</p>
      {/if}
    </div>
  {/if}
</div>

<style>
  .audio-panel.surface {
    background: var(--js-bg-surface-backdrop, var(--js-bg-surface));
    border: 1px solid var(--js-color-border);
    box-shadow: var(--js-elevation-2), var(--js-inset-highlight);
    box-sizing: border-box;
    color: var(--js-color-text);
    align-content: start;
    display: grid;
    gap: var(--js-space-2);
    height: 100%;
    overflow: auto;
    padding: var(--js-space-2);
    width: 100%;
  }

  .sound-panel-header {
    align-items: center;
    display: flex;
    gap: var(--js-space-2);
    justify-content: space-between;
  }

  .sound-panel-header strong {
    font: var(--js-type-subtitle);
  }

  .sound-panel-actions {
    align-items: center;
    display: inline-flex;
    gap: var(--js-space-1-5);
  }

  .sound-slider {
    display: grid;
    gap: var(--js-space-1);
  }

  .sound-slider span {
    align-items: center;
    color: var(--js-color-text-muted);
    display: flex;
    font-size: var(--js-text-caption);
    font-weight: var(--js-weight-semibold);
    justify-content: space-between;
    min-width: 0;
  }

  .sound-slider span strong {
    color: var(--js-color-text);
    font-variant-numeric: tabular-nums;
  }

  .sound-slider input[type='range'] {
    accent-color: var(--js-color-accent);
    min-height: var(--js-target-min);
    width: 100%;
  }

  .sound-apps {
    border-top: 1px solid var(--js-color-border-soft);
    display: grid;
    gap: var(--js-space-2);
    grid-template-columns: minmax(0, 1fr);
    max-height: 14rem;
    overflow: auto;
    padding-inline: var(--js-space-1-5);
    padding-bottom: var(--js-space-1-5);
    padding-top: var(--js-space-2);
  }

  .app-volume span {
    overflow-wrap: anywhere;
    text-transform: none;
  }

  .app-volume input[type='range'] {
    margin: 0;
    min-width: 0;
  }

  .sound-status {
    color: var(--js-color-text-muted);
    font-size: var(--js-text-caption);
    margin: 0;
  }
</style>
