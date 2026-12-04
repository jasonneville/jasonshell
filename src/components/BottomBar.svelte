<script lang="ts">
  import './BottomBar.css';
  import { onMount } from 'svelte';
  import { subscribeAll } from '../ipc/subscriptions';
  import { reportShellSurfaceRuntimeMetrics } from '../lib/runtimeMetrics';
  import { followShellSettings, type ShellSettings } from '../lib/settings';
  import { ShellBarResizeController } from '../lib/shellBarResizeController.svelte';
  import {
    openProcessManager,
    processManagerClick,
    processManagerPointerDown
  } from '../features/bottom-bar/processManagerLauncher';
  import type { TaskbarContext } from '../features/bottom-bar/taskbarContext';
  import { TaskContextMenusController } from '../features/bottom-bar/taskbarContextMenus.svelte';
  import { bottomBarListeners } from '../features/bottom-bar/taskbarEvents';
  import { TaskGalleryController } from '../features/bottom-bar/taskbarGallery.svelte';
  import { TaskbarModel } from '../features/bottom-bar/taskbarModel.svelte';
  import { TaskPreviewController } from '../features/bottom-bar/taskbarPreview.svelte';
  import { QuickLaunchController } from '../features/bottom-bar/taskbarQuickLaunch.svelte';
  import { TaskGroupDragController } from '../features/bottom-bar/taskGroupDrag.svelte';
  import { TaskStripController } from '../features/bottom-bar/taskStrip.svelte';
  import MaterialSymbolIcon from './icons/MaterialSymbolIcon.svelte';
  import MeltActionButton from './melt/MeltActionButton.svelte';
  import SecondaryTaskStrip from './SecondaryTaskStrip.svelte';
  import TaskGroupView from './TaskGroupView.svelte';

  /**
   * `primary` (default): the full taskbar. `secondary`: the read-only strip of an opt-in secondary monitor
   * (`secondary-bar-<n>`), which never starts any of the primary controllers, feeds or writers below.
   */
  let { variant = 'primary' }: { variant?: 'primary' | 'secondary' } = $props();
  // Injected by Rust at window build (JSON-escaped device name); missing or malformed -> matches nothing.
  const readMonitorKey = (): string => {
    const key = (window as unknown as { __JASONSHELL_MONITOR_KEY__?: unknown }).__JASONSHELL_MONITOR_KEY__;
    return typeof key === 'string' ? key : '';
  };
  const secondary = $derived(variant === 'secondary');

  const resize = new ShellBarResizeController('bottom');
  const preview = new TaskPreviewController();
  // The controllers reference each other; every cross call happens after construction.
  const model: TaskbarModel = new TaskbarModel({
    hidePreview: () => preview.hide(),
    updateOverflow: (afterRender) => strip.scheduleUpdate(afterRender),
    windowsChanged: (groups) => gallery.syncAfterSnapshot(groups)
  });
  const strip: TaskStripController = new TaskStripController(model, { isPointerDragActive: () => groupDrag.pointerActive });
  const menus: TaskContextMenusController = new TaskContextMenusController({
    openWindows: () => model.openWindows,
    hidePreview: () => preview.hide(),
    closeGallery: () => gallery.close(),
    cancelGalleryTimers: () => {
      gallery.cancelOpen();
      gallery.cancelClose();
    },
    setMessage: (message) => {
      model.message = message;
    }
  });
  const gallery: TaskGalleryController = new TaskGalleryController({
    group: (key) => model.groups.find((group) => group.key === key),
    isCapsule: (group) => strip.display(group) === 'capsule',
    capsuleElement: (key) => strip.capsuleElement(key),
    latestMenuToken: () => menus.latestToken,
    isDragging: (key) => groupDrag.isDragging(key),
    dragPointerActive: () => groupDrag.pointerActive,
    clearPreviewHideTimer: preview.clearHideTimer
  });
  const groupDrag: TaskGroupDragController = new TaskGroupDragController({ model, strip, gallery, preview });
  const quickLaunch = new QuickLaunchController({ strip, launchers: () => model.launchers });
  const bar: TaskbarContext = { model, strip, preview, gallery, groupDrag, menus };

  let disposed = false;
  const openManager = (target: EventTarget | null) => void openProcessManager(target, () => preview.hide());

  // A capsule whose group stopped being a capsule (windows closed, strip width changed) cannot keep its gallery.
  $effect(() => {
    const openKey = gallery.openGroupKey;
    if (!openKey) return;
    const openGroup = model.groups.find((group) => group.key === openKey);
    if (!openGroup || strip.display(openGroup) !== 'capsule') void gallery.close();
  });

  async function applyBarSettings(settings: ShellSettings) {
    await resize.applySettings(settings);
  }

  function handleGlobalKeydown(event: KeyboardEvent) {
    if (event.key !== 'Escape') return;
    if (quickLaunch.panelOpen) {
      event.preventDefault();
      void quickLaunch.close();
      return;
    }
    if (gallery.openNonce) {
      event.preventDefault();
      void gallery.close();
      return;
    }
    if (groupDrag.pointerActive) {
      event.preventDefault();
      groupDrag.cancel();
    }
  }

  onMount(() => {
    // The secondary strip owns its own (read-only) feed; none of the primary wiring runs.
    if (secondary) return;
    disposed = false;
    const stopListening = subscribeAll(bottomBarListeners({
      bar,
      quickLaunch,
      openProcessManager: () => openManager(preview.root?.querySelector('.process-manager-button') ?? null),
      isDisposed: () => disposed
    }));
    const stopFeeds = model.start();
    // The first frame of the `settings` feed is the current settings; every committed write follows it.
    const stopSettings = followShellSettings((settings) => {
      void applyBarSettings(settings).catch((error) => {
        console.error('Failed to apply bottom bar settings update', error);
      });
    });
    const resizeHandler = () => strip.update();
    window.addEventListener('resize', resizeHandler);
    const runtimeMetricsTimer = window.setTimeout(() => {
      void reportShellSurfaceRuntimeMetrics('bottom-bar').catch((error) => {
        console.error('Bottom bar runtime metrics failed', error);
      });
    }, 250);

    return () => {
      disposed = true;
      preview.dispose();
      quickLaunch.dispose();
      gallery.dispose();
      void preview.hide();
      window.clearTimeout(runtimeMetricsTimer);
      window.removeEventListener('resize', resizeHandler);
      stopSettings();
      stopFeeds();
      stopListening();
    };
  });

  const trackRoot = (node: HTMLElement) => {
    preview.root = node;
    return () => {
      if (preview.root === node) preview.root = null;
    };
  };
  const trackStrip = (node: HTMLElement) => {
    strip.el = node;
    return () => {
      if (strip.el === node) strip.el = null;
    };
  };
  const trackLauncherStrip = (node: HTMLElement) => {
    strip.launcherStrip = node;
    return () => {
      if (strip.launcherStrip === node) strip.launcherStrip = null;
    };
  };
</script>

<svelte:window onkeydown={handleGlobalKeydown} />

{#if secondary}
<SecondaryTaskStrip monitorKey={readMonitorKey()} />
{:else}
<div class="surface bottom-bar" {@attach trackRoot} style={`--bottom-bar-height-logical: ${resize.heightLogical}px; --preview-connector-left: ${preview.connector?.left ?? 0}px; --preview-connector-width: ${preview.connector?.width ?? 0}px; --preview-connector-color: ${preview.connector?.color ?? 'transparent'};`}>
  {#if !resize.locked}
    <MeltActionButton
      class="bar-resize-handle bottom-bar-resize-handle"
      ariaLabel="Resize bottom bar"
      onPointerDown={resize.start}
      onPointerMove={resize.move}
      onPointerUp={resize.finish}
      onPointerCancel={resize.finish}
      onLostPointerCapture={resize.finish}
    ></MeltActionButton>
  {/if}
  <section class="taskbar-strip" aria-label="Taskbar">
    <div class="launcher-strip" aria-label="Pinned Explorer taskbar apps" {@attach trackLauncherStrip}>
      <MeltActionButton class="quick-launch-button" type="button" ariaLabel="Quick Launch" ariaExpanded={quickLaunch.panelOpen} ariaHaspopup="dialog" onPointerDown={quickLaunch.handlePointerDown} onClick={quickLaunch.handleClick}>Quick Launch</MeltActionButton>
      {#if quickLaunch.error}<span class="quick-launch-error" role="alert">{quickLaunch.error}</span>{/if}
    </div>

    <div
      class:task-strip-overflow={strip.overflow.hasOverflow}
      class="task-strip"
      role="toolbar"
      aria-label="Open windows"
      aria-orientation="horizontal"
      aria-describedby="taskbar-overflow-status"
      tabindex="-1"
      {@attach trackStrip}
      onkeydown={strip.handleKeydown}
    >
      {#if model.groups.length}
        {#each model.groups as group (group.key)}
          <TaskGroupView {group} {bar} />
        {/each}
      {:else}
        <div class="strip-fallback">{model.fallbackMessage}</div>
      {/if}
      <div
        id="taskbar-overflow-status"
        class:visible={strip.overflow.hasOverflow}
        class="taskbar-overflow-status"
        role="status"
        aria-live="polite"
      >
        {strip.overflow.summary}
      </div>
    </div>
  </section>
  <div class="taskbar-reorder-status" aria-live="polite" aria-atomic="true">{strip.announcer.message}</div>
  <MeltActionButton
    class="process-manager-button"
    type="button"
    title="Processes"
    ariaLabel="Open process manager"
    onPointerDown={processManagerPointerDown(openManager)}
    onClick={processManagerClick(openManager)}
  >
    <MaterialSymbolIcon name="monitor_heart" />
  </MeltActionButton>
</div>
{/if}
