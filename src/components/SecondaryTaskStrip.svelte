<script lang="ts">
  // The read-only task strip of an opt-in secondary monitor (`secondary-bar-<n>`, PRD-25 / WIN-23).
  // It lists only the windows whose `monitorKey` equals this window's monitor (injected by Rust as
  // `window.__JASONSHELL_MONITOR_KEY__`), activates a window on click and shows a local clock. Nothing else:
  // no launchers, Quick Launch, previews, gallery, context menu, drag, resize, process manager, UI-state or
  // settings writes, and no refresh requests (Rust republishes on its own). The only commands it issues are
  // the feed's and `activate_task_window`.
  import { onMount } from 'svelte';
  import { otherDesktopDescription } from '../features/bottom-bar/taskDesktop';
  import { taskGroupStateLabel } from '../features/bottom-bar/taskbarUxState';
  import { iconSrc, markIconFailed } from '../lib/iconFailures.svelte';
  import { stateFeed } from '../lib/stateFeed.svelte';
  import { buildTaskWindowGroups, type TaskWindowGroup } from '../lib/taskbarGroups';
  import { taskWindowLabel } from '../lib/taskbarUi';
  import { activateTaskWindow, normalizeTaskbarWindow, type TaskbarWindow } from '../lib/taskbarWindows';
  import OverflowTicker from './OverflowTicker.svelte';

  let { monitorKey }: { monitorKey: string } = $props();
  const uid = $props.id();
  const desktopNoteId = (taskWindow: TaskbarWindow) => `${uid}-desktop-${taskWindow.hwnd}`;
  // The same cues as the primary tiles, from data the snapshot already carries.
  const hasVisibleAttention = (taskWindow: TaskbarWindow) => taskWindow.attentionState === 'requested' && !taskWindow.isActive;

  const windowsFeed = stateFeed('taskbar-windows');
  let groups = $state.raw<TaskWindowGroup[]>([]);
  let loaded = $state(false);
  let activatingHwnd = $state<string | null>(null);
  let now = $state(new Date());
  let groupOrder: string[] = [];

  const clockFormat = new Intl.DateTimeFormat(undefined, { hour: 'numeric', minute: '2-digit' });
  const clockText = $derived(clockFormat.format(now));
  const failed = $derived(windowsFeed.error !== null || windowsFeed.status === 'error' || windowsFeed.status === 'closed');
  const fallback = $derived(
    !loaded ? (failed ? 'Open windows unavailable' : 'Loading open windows…') : 'No open task windows'
  );

  /** Exact, case-sensitive device match; an empty key (setting off, or unknown monitor) matches nothing. */
  function onThisMonitor(taskWindow: TaskbarWindow): boolean {
    return monitorKey !== '' && taskWindow.monitorKey === monitorKey;
  }

  function applyWindows(windows: TaskbarWindow[]) {
    const mine = windows.map(normalizeTaskbarWindow).filter(onThisMonitor);
    const next = buildTaskWindowGroups(mine, groupOrder);
    groupOrder = next.map((group) => group.key);
    groups = next;
    loaded = true;
  }

  async function activate(taskWindow: TaskbarWindow) {
    if (activatingHwnd) return;
    activatingHwnd = taskWindow.hwnd;
    try {
      await activateTaskWindow(taskWindow.hwnd, taskWindow.isActive);
    } catch (error) {
      console.error(`Failed to focus task window ${taskWindow.hwnd}`, error);
    } finally {
      activatingHwnd = null;
    }
  }

  function buttonLabel(taskWindow: TaskbarWindow): string {
    const label = taskWindowLabel(taskWindow);
    return label === taskWindow.processName ? label : `${label}, ${taskWindow.processName}`;
  }

  onMount(() => {
    const stopWindows = windowsFeed.onSnapshot((snapshot) => applyWindows(snapshot.windows));
    const releaseWindows = windowsFeed.start();
    // Minute precision: re-render a little after each second boundary, cheaply.
    const clockTimer = window.setInterval(() => {
      now = new Date();
    }, 1000);
    return () => {
      window.clearInterval(clockTimer);
      stopWindows();
      releaseWindows();
    };
  });
</script>

<!-- Read-only: right-click opens nothing (no native menu, no shell menu). -->
<!-- svelte-ignore a11y_no_static_element_interactions -->
<div class="surface bottom-bar secondary-bar" oncontextmenu={(event) => event.preventDefault()}>
  <section class="taskbar-strip secondary-taskbar-strip" aria-label="Taskbar">
    <div class="task-strip" role="toolbar" aria-label="Open windows" aria-orientation="horizontal" tabindex="-1">
      {#if groups.length}
        {#each groups as group (group.key)}
          <div
            class:task-group-active={group.isActive}
            class:task-group-toasted={!group.isActive && group.toastCount > 0}
            class:task-group-busy={group.isBusy}
            class:task-group-minimized={group.isMinimized}
            class="task-group task-group-direct"
            data-task-group-key={group.key}
            data-window-count={group.windows.length}
            role="group"
            aria-label={taskGroupStateLabel(group)}
          >
            {#each group.windows as taskWindow (taskWindow.hwnd)}
              {@const desktopNote = otherDesktopDescription(taskWindow)}
              <button
                class={['task-button', taskWindow.isActive && 'task-button-active', taskWindow.isMinimized && 'task-button-minimized', hasVisibleAttention(taskWindow) && 'task-window-attention']}
                data-other-desktop={desktopNote ? 'true' : undefined}
                aria-describedby={desktopNote ? desktopNoteId(taskWindow) : undefined}
                type="button"
                aria-label={buttonLabel(taskWindow)}
                aria-current={taskWindow.isActive ? true : undefined}
                title={taskWindowLabel(taskWindow)}
                disabled={activatingHwnd === taskWindow.hwnd}
                onclick={() => void activate(taskWindow)}
              >
                <img class="task-icon" src={iconSrc(taskWindow.iconUrl)} alt="" draggable="false" onerror={() => markIconFailed(taskWindow.iconUrl)} />
                <span class="task-label"><OverflowTicker text={taskWindowLabel(taskWindow)} /></span>
              </button>
              {#if desktopNote}<span id={desktopNoteId(taskWindow)} class="task-desktop-note">{desktopNote}</span>{/if}
            {/each}
          </div>
        {/each}
      {:else}
        <div class="strip-fallback">{fallback}</div>
      {/if}
    </div>
  </section>
  <time class="secondary-bar-clock" datetime={now.toISOString()} aria-live="off">{clockText}</time>
</div>

<style>
  /* Tiles, focus rings, attention, busy, other-desktop, forced-colours and reduced-motion cues all come from the
     primary bottom bar (BottomBar.css, loaded by BottomBar.svelte); this only lays out the strip and the clock. */
  .secondary-bar {
    align-items: center;
    display: flex;
    gap: var(--js-space-2);
  }

  .secondary-taskbar-strip {
    flex: 1 1 auto;
    min-width: 0;
  }

  /* Read like the top bar clock (semibold, tabular figures), but plain text: it opens nothing here. */
  .secondary-bar-clock {
    color: var(--js-color-text);
    cursor: default;
    flex: none;
    font-size: var(--js-text-body);
    font-variant-numeric: tabular-nums;
    font-weight: var(--js-weight-semibold);
    letter-spacing: 0;
    padding-inline: var(--js-space-2);
    user-select: none;
    white-space: nowrap;
  }
</style>
