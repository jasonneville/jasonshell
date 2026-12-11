<script lang="ts">
  import './TopBar.css';
  import { onMount } from 'svelte';
  import { subscribeAll } from '../ipc/subscriptions';
  import { reportShellSurfaceRuntimeMetrics } from '../lib/runtimeMetrics';
  import { followShellSettings, type ShellSettings } from '../lib/settings';
  import { ShellBarResizeController } from '../lib/shellBarResizeController.svelte';
  import { LiveAnnouncer } from '../lib/liveAnnouncer.svelte';
  import { ControlOrderController } from '../features/top-bar/topBarControlOrder.svelte';
  import { topBarListeners, type SpeechHotkeyActivation } from '../features/top-bar/topBarEvents';
  import { PanelsController } from '../features/top-bar/topBarPanels.svelte';
  import { PinsController } from '../features/top-bar/topBarPins.svelte';
  import { TopBarRefs, trackRef } from '../features/top-bar/topBarRefs';
  import { SearchController } from '../features/top-bar/topBarSearch.svelte';
  import { SnipController } from '../features/top-bar/topBarSnip.svelte';
  import { followFirstRun } from '../features/top-bar/topBarOnboarding';
  import MaterialSymbolIcon from './icons/MaterialSymbolIcon.svelte';
  import MeltActionButton from './melt/MeltActionButton.svelte';
  import TopBarClock from './TopBarClock.svelte';
  import TopBarControls from './TopBarControls.svelte';
  import TopBarPinRail from './TopBarPinRail.svelte';
  import TopBarIslandPill from './TopBarIslandPill.svelte';
  import TopBarStatusWidgets from './TopBarStatusWidgets.svelte';
  import TopBarDesktopIndicator from './TopBarDesktopIndicator.svelte';
  import TopBarNotificationBell from './TopBarNotificationBell.svelte';

  const refs = new TopBarRefs();
  const resize = new ShellBarResizeController('top');
  const snip = new SnipController(refs);
  // One polite region speaks keyboard reorders of both the controls and the pinned folders.
  const announcer = new LiveAnnouncer();
  const controlOrder = new ControlOrderController(refs, announcer);
  // The controllers reference each other; every cross call happens after construction.
  const panels: PanelsController = new PanelsController({
    refs,
    closeSearch: () => search.close(),
    isSearchOpen: () => search.open,
    reportSearchActionFailure: (message) => search.reportActionFailure(message),
    searchActionErrorMessage: (prefix, error) => search.searchActionErrorMessage(prefix, error),
    firstPinPath: () => pins.stackPins[0]?.path,
    isPinTarget: (target) => pins.isPinTarget(target)
  });
  const search: SearchController = new SearchController({
    refs,
    closeOtherPanels: async () => {
      for (const kind of ['audio', 'tray', 'command', 'terminal'] as const) {
        if (panels.isOpen(kind)) await panels.close(kind);
      }
    },
    revealQuickCommand: (commandId, options) => panels.revealQuickCommand(commandId, options),
    openStackPath: (path) => panels.openStackPath(path, document.querySelector('.stack-browser-button')),
    openSettings: () => panels.openSettings(document.querySelector('.shell-home-button'))
  });
  const pins: PinsController = new PinsController({
    refs,
    openStackPath: (path, target) => panels.openStackPath(path, target),
    announce: (message) => announcer.announce(message)
  });

  let mic = $state<{ toggleSpeech(activation?: SpeechHotkeyActivation): Promise<void> } | null>(null);

  async function applyBarSettings(settings: ShellSettings) {
    search.applySettings(settings);
    await resize.applySettings(settings);
  }

  onMount(() => {
    snip.mount();
    panels.disposed = false;
    pins.mount();
    controlOrder.mount();
    const stopListening = subscribeAll(topBarListeners({
      search,
      panels,
      pins,
      snip,
      refs,
      toggleSpeech: (activation) => void mic?.toggleSpeech(activation),
      isDisposed: () => panels.disposed
    }));
    const runtimeMetricsTimer = window.setTimeout(() => {
      void reportShellSurfaceRuntimeMetrics('top-bar').catch((error) => {
        console.error('Top bar runtime metrics failed', error);
      });
    }, 250);
    const stopWindows = search.followWindows();
    // First run (PRD-55): open Settings on Get started once per boot.
    const stopFirstRun = followFirstRun(() => document.querySelector('.shell-home-button'));
    // The first frame of the `settings` feed is the current settings; every committed write follows it.
    const stopSettings = followShellSettings((settings) => {
      void applyBarSettings(settings).catch((error) => {
        console.error('Failed to apply top bar settings update', error);
      });
    });

    return () => {
      panels.disposed = true;
      snip.dispose();
      window.clearTimeout(runtimeMetricsTimer);
      stopWindows();
      search.dispose();
      pins.dispose();
      controlOrder.dispose();
      panels.hideAllNative();
      stopSettings();
      stopFirstRun();
      stopListening();
    };
  });
</script>

<svelte:window onpointerdown={panels.handleWindowPointerDown} onkeydown={pins.handleWindowKeydown} />

<div class="surface top-bar" class:snip-preparing={snip.preparing !== null} class:stack-browser-docked={panels.stackBrowserOpen} class:search-panel-docked={search.docked} {@attach trackRef(refs, 'root')} style={`--top-bar-height-logical: ${resize.heightLogical}px;`}>
  <MeltActionButton
    class="shell-home-button"
    ariaHaspopup="dialog"
    ariaLabel="Open JasonShell settings"
    tooltip="Open JasonShell settings"
    onPointerDown={panels.handleSettingsPointerDown}
    onClick={panels.handleSettingsClick}
  >
    <MaterialSymbolIcon name="settings" />
  </MeltActionButton>
  <MeltActionButton
    class="stack-browser-button"
    ariaLabel="Toggle Stack Browser"
    ariaHaspopup="dialog"
    ariaExpanded={panels.stackBrowserOpen}
    ariaControls="stack-popup"
    tooltip="Stack Browser"
    onClick={(event) => void panels.toggleStackBrowser(event.currentTarget)}
  >
    <MaterialSymbolIcon name="folder" />
  </MeltActionButton>
  <TopBarPinRail {pins} {snip} {refs} />
  <TopBarIslandPill />
  <TopBarControls order={controlOrder} {panels} {snip} {refs} bind:mic />
  <TopBarStatusWidgets onOpenProcessManager={(target) => panels.openProcessManager(target)} />
  <TopBarDesktopIndicator />
  <TopBarNotificationBell />
  <TopBarClock open={panels.calendarOpen} ontoggle={(target) => void panels.toggle('calendar', target)} onwarm={() => panels.prewarm('calendar')} />
  <div class="search-control" {@attach trackRef(refs, 'search')}>
    <MeltActionButton
      class="search-button"
      ariaLabel="Open search"
      ariaHaspopup="dialog"
      ariaExpanded={search.open}
      tooltip="Search"
      onClick={search.toggleFromButton}
    >
      <MaterialSymbolIcon name="search" />
    </MeltActionButton>
  </div>
  <div class="top-bar-reorder-status" aria-live="polite" aria-atomic="true">{announcer.message}</div>
  {#if !resize.locked}
    <MeltActionButton
      class="bar-resize-handle top-bar-resize-handle"
      ariaLabel="Resize top bar"
      onPointerDown={resize.start}
      onPointerMove={resize.move}
      onPointerUp={resize.finish}
      onPointerCancel={resize.finish}
      onLostPointerCapture={resize.finish}
    ></MeltActionButton>
  {/if}
</div>
