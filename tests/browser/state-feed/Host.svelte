<script lang="ts">
  import { onMount } from 'svelte';
  import { stateFeed } from '../../../src/lib/stateFeed.svelte';

  const audio = stateFeed('audio');
  let release: (() => void) | null = null;
  let running = $state(false);

  function begin() {
    release ??= audio.start();
    running = true;
  }
  function end() {
    release?.();
    release = null;
    running = false;
  }
  onMount(() => {
    begin();
    return end;
  });
</script>

<main>
  <output aria-label="volume">{audio.value?.masterVolumePercent ?? 'none'}</output>
  <output aria-label="status">{audio.status}</output>
  <output aria-label="stale">{audio.stale ? 'stale' : 'fresh'}</output>
  <output aria-label="error">{audio.error?.code ?? 'none'}</output>
  <button type="button" onclick={running ? end : begin}>{running ? 'Stop following' : 'Follow'}</button>
</main>
