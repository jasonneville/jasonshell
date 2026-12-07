<script lang="ts">
  import { sizeTaskGroupGlyph } from '../features/bottom-bar/sizeTaskGroupGlyph';
  import { taskGroupStateLabel, taskWindowStateLabel } from '../features/bottom-bar/taskbarUxState';
  import { capsuleStopId, tileStopId } from '../features/bottom-bar/taskStrip.svelte';
  import type { TaskbarContext } from '../features/bottom-bar/taskbarContext';
  import { otherDesktopDescription } from '../features/bottom-bar/taskDesktop';
  import { iconSrc, markIconFailed } from '../lib/iconFailures.svelte';
  import { taskGroupGalleryItems, type TaskWindowGroup } from '../lib/taskbarGroups';
  import { taskWindowLabel } from '../lib/taskbarUi';
  import type { TaskbarWindow } from '../lib/taskbarWindows';
  import MeltActionButton from './melt/MeltActionButton.svelte';
  import OverflowTicker from './OverflowTicker.svelte';

  let { group, bar }: { group: TaskWindowGroup; bar: TaskbarContext } = $props();
  const { model, strip, preview, gallery, groupDrag, menus } = $derived(bar);

  const hasToast = $derived(!group.isActive && group.toastCount > 0);
  const direct = $derived(strip.display(group) === 'direct');
  const galleryMode = $derived(gallery.mode(group));
  const hasVisibleAttention = (taskWindow: TaskbarWindow) =>
    taskWindow.attentionState === 'requested' && !taskWindow.isActive;
  const uid = $props.id();
  const desktopNoteId = (taskWindow: TaskbarWindow) => `${uid}-desktop-${taskWindow.hwnd}`;
</script>

<div
  class:task-group-active={group.isActive}
  class:task-group-toasted={hasToast}
  class:task-group-busy={group.isBusy}
  class:task-group-minimized={group.isMinimized}
  class:task-group-dragging={groupDrag.isDragging(group.key)}
  class:task-group-drop-target={groupDrag.dropTargetKey === group.key && groupDrag.drag.id !== group.key}
  class={`task-group ${strip.displayClass(group)}`}
  data-task-group-key={group.key}
  data-window-count={group.windows.length}
  role="group"
  aria-label={taskGroupStateLabel(group)}
  style={groupDrag.styleFor(group)}
  onpointerdown={(event) => groupDrag.start(group, event)}
  onpointermove={groupDrag.move}
  onpointerup={groupDrag.finish}
  onpointercancel={groupDrag.cancel}
  onlostpointercapture={groupDrag.handleLostCapture}
>
  {#if direct}
    {#each group.windows as taskWindow (taskWindow.hwnd)}
      {@const desktopNote = otherDesktopDescription(taskWindow)}
      <MeltActionButton
        data={{ 'other-desktop': desktopNote ? 'true' : undefined, 'stop-id': tileStopId(taskWindow.hwnd) }}
        ariaDescribedby={desktopNote ? desktopNoteId(taskWindow) : undefined}
        ariaLabel={taskWindowStateLabel(taskWindow)}
        noTooltip
        ariaBusy={model.activatingHwnd === taskWindow.hwnd ? true : undefined}
        tabindex={strip.tabIndexFor(tileStopId(taskWindow.hwnd))}
        class={`task-button${taskWindow.isActive ? ' task-button-active' : ''}${taskWindow.isMinimized ? ' task-button-minimized' : ''}${hasVisibleAttention(taskWindow) ? ' task-window-attention' : ''}${preview.connector?.hwnd === taskWindow.hwnd ? ' task-button-preview-connected' : ''}`}
        type="button"
        ariaCurrent={taskWindow.isActive ? true : undefined}
        onPointerDown={(event) => groupDrag.handleWindowPointerDown(taskWindow, event)}
        onClick={(event) => groupDrag.handleWindowClick(taskWindow, event)}
        onAuxClick={(event) => groupDrag.handleWindowAuxClick(taskWindow, event)}
        onMouseEnter={(event) => preview.queue(taskWindow, event.currentTarget as HTMLButtonElement | null)}
        onMouseLeave={preview.scheduleHide}
        onFocus={(event) => {
          const button = event.currentTarget as HTMLButtonElement;
          strip.setTabStop(button);
          preview.queueForFocus(taskWindow, button);
        }}
        onBlur={() => preview.handleBlur(taskWindow.hwnd)}
        onKeyDown={(event) => menus.handleTaskKeydown(taskWindow, event)}
        onContextMenu={(event) => void menus.openTaskMenu(taskWindow, event)}
      >
        <img class="task-icon" src={iconSrc(taskWindow.iconUrl)} alt="" draggable="false" onerror={() => markIconFailed(taskWindow.iconUrl)} />
        <span class="task-label"><OverflowTicker text={taskWindowLabel(taskWindow)} /></span>
      </MeltActionButton>
      {#if desktopNote}<span id={desktopNoteId(taskWindow)} class="task-desktop-note">{desktopNote}</span>{/if}
    {/each}
  {:else}
    <MeltActionButton
      class={`task-button task-capsule task-capsule-${galleryMode}${group.isActive ? ' task-button-active' : ''}${group.isMinimized ? ' task-button-minimized' : ''}`}
      type="button"
      data={{ 'stop-id': capsuleStopId(group.key) }}
      tabindex={strip.tabIndexFor(capsuleStopId(group.key))}
      ariaCurrent={group.isActive ? true : undefined}
      ariaExpanded={gallery.openGroupKey === group.key}
      ariaHaspopup="dialog"
      onClick={(event) => groupDrag.handleGalleryClick(group, event)}
      onAuxClick={(event) => groupDrag.handleGroupAuxClick(group, event)}
      onFocus={(event) => strip.setTabStop(event.currentTarget as HTMLElement)}
      onKeyDown={(event) => menus.handleGroupKeydown(group, event)}
      onContextMenu={(event) => void menus.openGroupMenu(group, event)}
      onMouseEnter={(event) => gallery.scheduleOpen(group, event)}
      onMouseLeave={() => gallery.scheduleClose(group.key)}
    >
      <img class="task-icon" src={iconSrc(taskGroupGalleryItems(group)[0]?.iconUrl)} alt="" draggable="false" onerror={() => markIconFailed(taskGroupGalleryItems(group)[0]?.iconUrl ?? '')} />
      <span class="task-label"><OverflowTicker text={group.label} /></span>
      {#if galleryMode === 'matrix'}
        <svg {@attach sizeTaskGroupGlyph} class="task-group-glyph" aria-hidden="true" width="8" height="8" viewBox="0 0 8 8" shape-rendering="crispEdges">
          <rect x="0" y="0" width="3" height="3" />
          <rect x="5" y="0" width="3" height="3" />
          <rect x="0" y="5" width="3" height="3" />
          <rect x="5" y="5" width="3" height="3" />
        </svg>
      {/if}
      <span class="task-count" aria-label={`${group.windows.length} windows`}>{group.windows.length}</span>
      {#if galleryMode === 'ribbon'}
        <span class="task-ribbon-marks" aria-hidden="true">
          {#each group.windows.slice(0, 3) as taskWindow (taskWindow.hwnd)}<i></i>{/each}
        </span>
      {/if}
    </MeltActionButton>
  {/if}
</div>
