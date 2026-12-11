<script lang="ts">
  import './TrayPanelSurface.css';
  import { onMount } from 'svelte';
  import { iconSrc, markIconFailed } from '../lib/iconFailures.svelte';
  import { handlePanelEscape } from '../lib/panelEscape';
  import AnchoredPanelCloseButton from './AnchoredPanelCloseButton.svelte';
  import { IconButton, InlineStatus, panelEnter, panelExit } from '../ui';
  import {
    hideTrayPanel,
    invokeTrayPanelIcon,
    TRAY_PANEL_CLOSED_EVENT,
    TRAY_PANEL_OPEN_EVENT,
    emitTrayHover,
    type TrayHoverState,
    type SystemTrayIconSnapshot
  } from '../lib/trayPanel';
  import { normalizeTrayIcons } from '../lib/systemTray';
  import { stateFeed } from '../lib/stateFeed.svelte';
  import { listenHere, subscribeAll } from '../ipc/subscriptions';

  // The icon list is the Rust `tray-icons` feed: subscribed while the panel is open (its first snapshot
  // is the list, no pull), refreshed by Rust after every icon invoke, and not read at all while hidden.
  const trayFeed = stateFeed('tray-icons');
  let releaseFeed: (() => void) | null = null;
  const icons = $derived(normalizeTrayIcons(trayFeed.value ?? []));
  const feedFailed = $derived(trayFeed.error !== null || trayFeed.status === 'error' || trayFeed.status === 'closed');
  const loading = $derived(!feedFailed && trayFeed.value === undefined);
  const loadError = $derived(feedFailed ? 'Notification area is unavailable' : '');
  let invokeError = $state('');
  let activeIconId = $state<string | null>(null);
  let keyboardRelayIconId = $state<string | null>(null);
  let isInvokingTrayIcon = false;
  let disposed = false;
  let openGeneration = 0;

  /** An open always subscribes afresh (release, then follow), so a missed closed event cannot leave a stale list. */
  function followTrayIcons() {
    releaseFeed?.();
    releaseFeed = trayFeed.start();
  }

  function stopFollowingTrayIcons() {
    releaseFeed?.();
    releaseFeed = null;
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
      // Rust refreshes the feed after every invoke; keyed rows stay mounted, DOM and native focus are
      // never reclaimed.
      await invokeTrayPanelIcon(icon.id, button);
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
    stopFollowingTrayIcons();
  }

  /** Tells the top bar what the pointer is doing here; a hover preview stays open while it is over the panel. */
  function reportHover(state: TrayHoverState) {
    if (disposed) return;
    void emitTrayHover(state).catch((error) => {
      console.warn(`Failed to report tray panel ${state}`, error);
    });
  }

  function handleTrayPanelPointerLeave() {
    // A focused panel is pinned: leaving it must not start the hover-hide.
    if (!document.hasFocus()) reportHover('leave');
  }

  function handleTrayPanelKeydown(event: KeyboardEvent) {
    if (handlePanelEscape(event, closeTrayPanel)) event.stopPropagation();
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
        followTrayIcons();
      }),
      () => listenHere(TRAY_PANEL_CLOSED_EVENT, () => {
        if (!disposed) stopFollowingTrayIcons();
      })
    ], (error) => {
      if (!disposed) console.error('Failed to register tray panel listener', error);
    });

    return () => {
      disposed = true;
      stopFollowingTrayIcons();
      unsubscribe();
    };
  });
</script>

<svelte:window onkeydown={handleTrayPanelKeydown} onfocus={() => { if (document.hasFocus()) reportHover('pin'); }} />

<div
  class="tray-panel"
  {@attach panelEnter()}
  {@attach panelExit()}
  id="tray-panel"
  role="dialog"
  tabindex="-1"
  aria-label="Notification area icons"
  onpointerenter={() => reportHover('enter')}
  onpointerleave={handleTrayPanelPointerLeave}
  onpointerdowncapture={() => reportHover('pin')}
>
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
