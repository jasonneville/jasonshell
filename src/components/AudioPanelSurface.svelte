<script lang="ts">
  import { onMount } from 'svelte';
  import { listenHere, subscribeAll } from '../ipc/subscriptions';
  import { createLatest } from '../lib/latest';
  import {
    AUDIO_PANEL_CLOSED_EVENT,
    AUDIO_PANEL_OPEN_EVENT,
    getAudioState,
    hideAudioPanel,
    normalizeVolumePercent,
    setAppVolume,
    setDefaultAudioInputDevice,
    setDefaultAudioOutputDevice,
    setMasterVolume,
    type AudioRefreshReason,
    type AudioState
  } from '../lib/audio';
  import AnchoredPanelCloseButton from './AnchoredPanelCloseButton.svelte';
  import { Button, InlineStatus, panelEnter, Select, Skeleton } from '../ui';

  const AUDIO_REFRESH_DEBOUNCE_MS = 150;
  const AUDIO_REFRESH_POLL_MS = 2000;

  let audioLoading = $state(false);
  let audioError = $state('');
  let audioState = $state.raw<AudioState | null>(null);
  const audioCommands = createLatest();
  let audioRefreshTimer: ReturnType<typeof setTimeout> | null = null;
  let audioRefreshPollTimer: ReturnType<typeof setInterval> | null = null;
  let audioPanelVisible = false;

  function applyAudioState(nextAudioState: AudioState, options: { clearError?: boolean } = {}) {
    audioState = {
      ...nextAudioState,
      masterVolumePercent: normalizeVolumePercent(nextAudioState.masterVolumePercent),
      sessions: nextAudioState.sessions.map((session) => ({
        ...session,
        volumePercent: normalizeVolumePercent(session.volumePercent)
      }))
    };
    if (options.clearError ?? true) {
      audioError = '';
    }
  }

  async function refreshAudioState(_options: { reason?: AudioRefreshReason } = {}) {
    audioLoading = true;
    try {
      applyAudioState(await getAudioState());
    } catch (error) {
      console.error('Failed to load audio state', error);
      audioError = 'Audio controls unavailable';
    } finally {
      audioLoading = false;
    }
  }

  function scheduleAudioRefresh(reason: AudioRefreshReason) {
    if (!audioPanelVisible) {
      return;
    }
    if (audioRefreshTimer) {
      clearTimeout(audioRefreshTimer);
    }
    audioRefreshTimer = setTimeout(() => {
      audioRefreshTimer = null;
      void refreshAudioState({ reason });
    }, AUDIO_REFRESH_DEBOUNCE_MS);
  }

  function startAudioRefreshPolling() {
    if (audioRefreshPollTimer) {
      return;
    }
    audioRefreshPollTimer = setInterval(() => {
      if (audioPanelVisible) {
        void refreshAudioState({ reason: 'session-changed' });
      }
    }, AUDIO_REFRESH_POLL_MS);
  }

  function stopAudioRefreshPolling() {
    if (audioRefreshPollTimer) {
      clearInterval(audioRefreshPollTimer);
      audioRefreshPollTimer = null;
    }
  }

  function stopPendingAudioRefresh() {
    if (audioRefreshTimer) {
      clearTimeout(audioRefreshTimer);
      audioRefreshTimer = null;
    }
  }

  function closeAudioPanel() {
    audioPanelVisible = false;
    stopPendingAudioRefresh();
    stopAudioRefreshPolling();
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

  function commitAudioCommand(command: Promise<AudioState>) {
    const sequence = audioCommands.begin();
    command.then((nextAudioState) => {
      if (audioCommands.isCurrent(sequence)) {
        applyAudioState(nextAudioState);
      }
    }).catch((error) => {
      if (!audioCommands.isCurrent(sequence)) {
        return;
      }
      console.error('Failed to update audio state', error);
      audioError = 'Audio update failed';
      getAudioState().then((nextAudioState) => {
        if (audioCommands.isCurrent(sequence)) {
          applyAudioState(nextAudioState, { clearError: false });
        }
      }).catch((refreshError) => {
        console.error('Failed to refresh audio state after update failure', refreshError);
      });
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
    if (event.key === 'Escape') {
      closeAudioPanel();
    }
  }

  onMount(() => {
    const unsubscribe = subscribeAll([
      () => listenHere(AUDIO_PANEL_OPEN_EVENT, () => {
        audioPanelVisible = true;
        void refreshAudioState();
        startAudioRefreshPolling();
      }),
      () => listenHere(AUDIO_PANEL_CLOSED_EVENT, () => {
        audioPanelVisible = false;
        stopPendingAudioRefresh();
        stopAudioRefreshPolling();
      })
    ]);
    return () => {
      stopPendingAudioRefresh();
      audioPanelVisible = false;
      stopAudioRefreshPolling();
      unsubscribe();
    };
  });
</script>

<svelte:window onkeydown={handleKeydown} />

<div class="audio-panel surface" {@attach panelEnter()} id="audio-panel" role="dialog" aria-label="Sound controls">
  <div class="sound-panel-header">
    <strong>Sound</strong>
    <div class="sound-panel-actions">
      <Button size="sm" class="sound-refresh" aria-label="Refresh sound devices" onclick={() => void refreshAudioState()}>Refresh</Button>
      <AnchoredPanelCloseButton label="Close sound controls" onClick={closeAudioPanel} />
    </div>
  </div>
  {#if audioError}
    <InlineStatus tone="error" role="status">{audioError}</InlineStatus>
  {:else if audioLoading && !audioState}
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
    background: var(--js-bg-surface);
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
