<script lang="ts">
  import { onMount, untrack } from 'svelte';
  import type { MediaAction } from '../ipc/bindings';
  import { IPC_COMMANDS } from '../ipc/commands';
  import { invoke } from '../ipc/invoke';
  import { getInitialShellPreferences } from '../lib/shellPreferences';
  import { stateFeed } from '../lib/stateFeed.svelte';
  import { mediaLabel, parseMediaSnapshot, playPauseLabel } from '../features/top-bar/media';
  import { followConfirmedPreferences } from '../features/top-bar/topBarWidgetPreferences';
  import StatusGlyph from './icons/StatusGlyph.svelte';
  import MeltActionButton from './melt/MeltActionButton.svelte';

  // PRD-33: now playing. A fixed group just before "System status" (never a reorderable control): the track label,
  // truncated with the full text as its title, and Previous / Play-or-Pause / Next, each disabled by its capability.
  // The play/pause label follows the next feed frame, never the click. The `media` feed is held only while the
  // `mediaWidget` preference is on, decided from the confirmed preference so a saved "off" never subscribes.
  const feed = stateFeed('media');
  let enabled = $state(getInitialShellPreferences().mediaWidget);
  let ready = $state(false);

  onMount(() => followConfirmedPreferences((preferences) => {
    enabled = preferences.mediaWidget;
    ready = true;
  }, 'Top bar now playing'));
  $effect(() => {
    if (!ready || !enabled) return;
    return untrack(() => feed.start());
  });

  const session = $derived.by(() => {
    if (!ready || !enabled || feed.error !== null || feed.status === 'error') return null;
    return parseMediaSnapshot(feed.value)?.session ?? null;
  });

  const CAPABILITY = { previous: 'canPrevious', playPause: 'canPlayPause', next: 'canNext' } as const;

  async function send(action: MediaAction) {
    // A disabled button sends nothing, even if a synthetic click reaches it.
    if (!session?.[CAPABILITY[action]]) return;
    try {
      await invoke(IPC_COMMANDS.mediaControl, { action });
    } catch (error) {
      console.error(`Media control ${action} failed`, error);
    }
  }
</script>

{#if session}
  {@const label = mediaLabel(session)}
  {@const toggle = playPauseLabel(session.status)}
  <div class="top-bar-widget-group top-bar-media" role="group" aria-label="Now playing">
    <span class="top-bar-widget top-bar-widget-readout top-bar-media-label" title={label}>{label}</span>
    <MeltActionButton class="top-bar-widget top-bar-widget-action top-bar-media-button" ariaLabel="Previous track" disabled={!session.canPrevious} onClick={() => void send('previous')}>
      <StatusGlyph name="skip_previous" />
    </MeltActionButton>
    <MeltActionButton class="top-bar-widget top-bar-widget-action top-bar-media-button" ariaLabel={toggle} disabled={!session.canPlayPause} onClick={() => void send('playPause')}>
      <StatusGlyph name={toggle === 'Pause' ? 'pause' : 'play'} />
    </MeltActionButton>
    <MeltActionButton class="top-bar-widget top-bar-widget-action top-bar-media-button" ariaLabel="Next track" disabled={!session.canNext} onClick={() => void send('next')}>
      <StatusGlyph name="skip_next" />
    </MeltActionButton>
  </div>
{/if}
