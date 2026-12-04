<script lang="ts">
  import { onMount } from 'svelte';
  import { IPC_COMMANDS } from '../ipc/commands';
  import { invoke } from '../ipc/invoke';
  import { stateFeed } from '../lib/stateFeed.svelte';
  import { indicatorLabel, indicatorText, parseVirtualDesktopSnapshot } from '../features/top-bar/virtualDesktops';
  import MeltActionButton from './melt/MeltActionButton.svelte';

  // PRD-24: the current virtual desktop, driven only by the `virtual-desktops` feed. A fixed chip just before the
  // clock (never a reorderable control), absent with one desktop, no frame, an unknown current desktop or a
  // malformed frame. A click opens Task View. Styled with the shared top-bar widget chips (TopBar.css).
  const feed = stateFeed('virtual-desktops');
  onMount(() => feed.start());

  const snapshot = $derived(feed.error !== null || feed.status === 'error' ? null : parseVirtualDesktopSnapshot(feed.value));
  const label = $derived(indicatorLabel(snapshot));
  const text = $derived(indicatorText(snapshot));
  // indicatorText is "<n>" or "<n> <name>": the number becomes a small desktop badge, the name follows.
  const number = $derived(text?.split(' ', 1)[0] ?? '');
  const name = $derived(text && text.length > number.length ? text.slice(number.length + 1) : '');

  async function openTaskView() {
    try {
      await invoke(IPC_COMMANDS.openTaskView);
    } catch (error) {
      console.error('Failed to open Task View', error);
    }
  }
</script>

{#if label && text}
  <MeltActionButton class="top-bar-widget top-bar-widget-action top-bar-desktop-indicator" ariaLabel={label} tooltip="Task View" onClick={() => void openTaskView()}>
    <span class="top-bar-desktop-number">{number}</span>
    {#if name}<span class="top-bar-desktop-name">{name}</span>{/if}
  </MeltActionButton>
{/if}
