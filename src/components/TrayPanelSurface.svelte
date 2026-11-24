<script lang="ts">
  import './TrayPanelSurface.css';
  import { onMount } from 'svelte';
  import { iconSrc, markIconFailed } from '../lib/iconFailures.svelte';
  import AnchoredPanelCloseButton from './AnchoredPanelCloseButton.svelte';
  import { IconButton, InlineStatus, panelEnter } from '../ui';
  import {
    hideTrayPanel,
    invokeTrayPanelIcon,
    listTrayPanelIcons,
    TRAY_PANEL_OPEN_EVENT,
    type SystemTrayIconSnapshot
  } from '../lib/trayPanel';
  import { listenHere, subscribeAll } from '../ipc/subscriptions';

  let icons = $state.raw<SystemTrayIconSnapshot[]>([]);
  let loading = $state(false);
  let loadError = $state('');
  let invokeError = $state('');
  let activeIconId = $state<string | null>(null);
  let keyboardRelayIconId = $state<string | null>(null);
  let isInvokingTrayIcon = false;
  let disposed = false;
  let openGeneration = 0;
  let latestRead = 0;

  async function loadTrayIcons(keepGrid = false) {
    if (disposed) return;
    const generation = openGeneration;
    const read = ++latestRead;
    const isCurrent = () => !disposed && generation === openGeneration && read === latestRead;
    loading = !keepGrid;
    loadError = '';
    try {
      const nextIcons = await listTrayPanelIcons();
      if (!isCurrent()) return;
      icons = nextIcons;
    } catch (error) {
      if (!isCurrent()) return;
      loadError = 'Notification area is unavailable';
      console.error('Failed to load tray icons', error);
    } finally {
      if (isCurrent()) loading = false;
    }
  }

  async function triggerTrayIcon(icon: SystemTrayIconSnapshot, button: 'left' | 'right', fromFocusedKeyboard = false) {
    if (disposed) return;
    if (isInvokingTrayIcon) {
      return;
    }
    isInvokingTrayIcon = true;
    activeIconId = icon.id;
    keyboardRelayIconId = fromFocusedKeyboard ? icon.id : null;
    const generation = openGeneration;
    invokeError = '';
    try {
      await invokeTrayPanelIcon(icon.id, button);
      if (disposed || generation !== openGeneration) return;
      // Keep keyed rows mounted during keyboard refresh; never reclaim DOM or native focus.
      await loadTrayIcons(fromFocusedKeyboard);
    } catch (error) {
      if (disposed || generation !== openGeneration) return;
      invokeError = 'Tray icon action failed. Notification area remains open.';
      console.error(`Failed to invoke tray icon ${icon.id}`, error);
    } finally {
      if (!disposed) {
        activeIconId = null;
        keyboardRelayIconId = null;
        isInvokingTrayIcon = false;
      }
    }
  }

  function handleTrayContextMenu(event: MouseEvent, icon: SystemTrayIconSnapshot) {
    event.preventDefault();
    void triggerTrayIcon(icon, 'right');
  }

  async function closeTrayPanel() {
    const generation = openGeneration;
    await hideTrayPanel();
    if (disposed || generation !== openGeneration) return;
    openGeneration += 1;
    keyboardRelayIconId = null;
  }

  function handleTrayPanelKeydown(event: KeyboardEvent) {
    if (event.key === 'Escape') {
      event.preventDefault();
      event.stopPropagation();
      void closeTrayPanel();
    }
  }

  function handleTrayIconKeydown(event: KeyboardEvent, icon: SystemTrayIconSnapshot) {
    if (event.key === 'ContextMenu' || (event.shiftKey && event.key === 'F10')) {
      event.preventDefault();
      event.stopPropagation();
      void triggerTrayIcon(icon, 'right', event.currentTarget === document.activeElement);
    }
  }

  onMount(() => {
    disposed = false;
    const unsubscribe = subscribeAll([
      () => listenHere(TRAY_PANEL_OPEN_EVENT, () => {
        if (disposed) return;
        openGeneration += 1;
        keyboardRelayIconId = null;
        invokeError = '';
        void loadTrayIcons();
      })
    ], (error) => {
      if (!disposed) console.error('Failed to register tray panel listener', error);
    });

    return () => {
      disposed = true;
      unsubscribe();
    };
  });
</script>

<svelte:window onkeydown={handleTrayPanelKeydown} />

<div class="tray-panel" {@attach panelEnter()} id="tray-panel" role="dialog" tabindex="-1" aria-label="Notification area icons">
  <header class="tray-header">
    <AnchoredPanelCloseButton label="Close notification area icons" onClick={() => void closeTrayPanel()} />
  </header>
  <div class="tray-main">
    {#if invokeError}
      <InlineStatus tone="error">{invokeError}</InlineStatus>
    {/if}
    {#if loading}
      <InlineStatus tone="loading">Loading notification icons…</InlineStatus>
    {:else if loadError}
      <InlineStatus tone="error">{loadError}</InlineStatus>
    {:else if !icons.length}
      <div class="tray-state" role="status">No notification icons are currently available.</div>
    {:else}
      <div class="tray-content">
        <ul class="tray-grid" role="list">
          {#each icons as icon (icon.id)}
            <li>
              <IconButton
                class="tray-icon-button"
                label={icon.label}
                disabled={Boolean(activeIconId) && keyboardRelayIconId !== icon.id}
                aria-disabled={keyboardRelayIconId === icon.id ? true : undefined}
                onclick={() => void triggerTrayIcon(icon, 'left')}
                oncontextmenu={(event) => handleTrayContextMenu(event, icon)}
                onkeydown={(event) => handleTrayIconKeydown(event, icon)}
              >
                <img src={iconSrc(icon.iconUrl)} alt="" onerror={() => markIconFailed(icon.iconUrl)} />
              </IconButton>
            </li>
          {/each}
        </ul>
      </div>
    {/if}
  </div>
</div>
