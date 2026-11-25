<script lang="ts">
  import { EVENTS } from '../ipc/events';
  import { invoke } from '../ipc/invoke';
  import { iconSrc, markIconFailed } from '../lib/iconFailures.svelte';
  import { listenHere, subscribeAll } from '../ipc/subscriptions';
  import { onMount, tick } from 'svelte';
  import { hideQuickLaunchPanel, runQuickLaunchPanelAsAdmin } from '../lib/quickLaunchPanel';
  import { EmptyState, Menu, MenuItem, panelEnter, panelExit } from '../ui';
  import { type PinnedTaskbarLauncher } from '../lib/taskbarLaunchers';

  const QUICK_LAUNCH_OPEN_EVENT = EVENTS.quickLaunchPanelOpen;
  const QUICK_LAUNCH_CLOSED_EVENT = EVENTS.quickLaunchPanelClosed;

  let launchers = $state.raw<PinnedTaskbarLauncher[]>([]);
  let launcherButtons = $state<HTMLButtonElement[]>([]);
  let focusedIndex = $state(0);
  let disposed = false;
  let quickLaunchNonce: string | null = null;
  let quickLaunchSelectionInFlight = false;
  let suppressNextRowClick = false;
  let contextLauncher = $state.raw<{ launcher: PinnedTaskbarLauncher; origin: HTMLButtonElement; x: number; y: number } | null>(null);

  const sortedLaunchers = $derived([...launchers].sort((a, b) => a.name.localeCompare(b.name)));

  function getLauncherDetail(launcher: PinnedTaskbarLauncher) {
    const source = launcher.targetPath ?? launcher.shortcutPath;
    return source.split(/[\\/]/).pop() ?? source;
  }

  function clampFocusedIndex(index: number, launcherCount: number) {
    if (!launcherCount) return -1;
    return Math.min(Math.max(index, 0), launcherCount - 1);
  }

  async function focusLauncher(index = focusedIndex) {
    const nextIndex = clampFocusedIndex(index, sortedLaunchers.length);
    if (nextIndex < 0) return;
    focusedIndex = nextIndex;
    await tick();
    launcherButtons[nextIndex]?.focus();
  }

  function applyLaunchers(nextLaunchers: PinnedTaskbarLauncher[]) {
    if (disposed) return;
    launchers = nextLaunchers;
    focusedIndex = clampFocusedIndex(0, nextLaunchers.length);
  }

  async function chooseLauncher(launcher: PinnedTaskbarLauncher) {
    if (!quickLaunchNonce) {
      return;
    }
    quickLaunchSelectionInFlight = true;
    try {
      await invoke('select_quick_launch_panel', { args: { nonce: quickLaunchNonce, shortcutPath: launcher.shortcutPath } });
    } catch (error) {
      console.error('Failed to select quick launch row', error);
      quickLaunchSelectionInFlight = false;
    }
  }

  function openQuickLaunchMenu(launcher: PinnedTaskbarLauncher, origin: HTMLButtonElement, x: number, y: number) {
    contextLauncher = { launcher, origin, x, y };
  }

  async function runContextLauncherAsAdmin() {
    const menu = contextLauncher;
    if (!menu || !quickLaunchNonce) return;
    contextLauncher = null;
    try {
      await runQuickLaunchPanelAsAdmin({ nonce: quickLaunchNonce, shortcutPath: menu.launcher.shortcutPath });
    } catch (error) {
      console.error('Failed to run quick launch row as administrator', error);
    }
  }

  function launchFocusedLauncher() {
    if (focusedIndex >= 0) {
      void chooseLauncher(sortedLaunchers[focusedIndex]);
    }
  }

  function handleKeydown(event: KeyboardEvent) {
    if (event.key === 'Escape') {
      event.preventDefault();
      if (event.repeat) return;
      if (contextLauncher) {
        event.stopPropagation();
        const { origin } = contextLauncher;
        contextLauncher = null;
        if (origin.isConnected && !origin.disabled && launcherButtons.includes(origin)) {
          origin.focus({ preventScroll: true });
        }
        return;
      }
      void hideQuickLaunchPanel();
      return;
    }
    // The action menu owns every other key while it is open.
    if (contextLauncher) return;
    if (event.key === 'ContextMenu' || (event.shiftKey && event.key === 'F10')) {
      event.preventDefault();
      event.stopPropagation();
      if (!quickLaunchNonce || focusedIndex < 0 || focusedIndex >= sortedLaunchers.length) {
        return;
      }
      const button = launcherButtons[focusedIndex];
      if (!button) return;
      const rect = button.getBoundingClientRect();
      openQuickLaunchMenu(
        sortedLaunchers[focusedIndex],
        button,
        Math.round(rect.left + rect.width / 2),
        Math.round(rect.top + rect.height / 2)
      );
      return;
    }
    if (!sortedLaunchers.length) return;
    if (event.key === 'ArrowDown') {
      event.preventDefault();
      void focusLauncher(focusedIndex < 0 ? 0 : (focusedIndex + 1) % sortedLaunchers.length);
    } else if (event.key === 'ArrowUp') {
      event.preventDefault();
      void focusLauncher(focusedIndex < 0 ? sortedLaunchers.length - 1 : (focusedIndex - 1 + sortedLaunchers.length) % sortedLaunchers.length);
    } else if (event.key === 'Home') {
      event.preventDefault();
      void focusLauncher(0);
    } else if (event.key === 'End') {
      event.preventDefault();
      void focusLauncher(sortedLaunchers.length - 1);
    } else if (event.key === 'Enter') {
      event.preventDefault();
      launchFocusedLauncher();
    }
  }

  onMount(() => {
    const unsubscribe = subscribeAll([
      () => listenHere<{ nonce: string; rows: PinnedTaskbarLauncher[] }>(QUICK_LAUNCH_OPEN_EVENT, async (event) => {
        contextLauncher = null;
        quickLaunchNonce = event.payload.nonce;
        applyLaunchers([...event.payload.rows].sort((a, b) => a.name.localeCompare(b.name)));
        await tick();
        launcherButtons[focusedIndex]?.focus();
      }),
      () => listenHere<{ nonce: string | null }>(QUICK_LAUNCH_CLOSED_EVENT, (event) => {
        if (event.payload.nonce !== null && event.payload.nonce !== quickLaunchNonce) {
          return;
        }
        contextLauncher = null;
        focusedIndex = 0;
        launchers = [];
        quickLaunchNonce = null;
        quickLaunchSelectionInFlight = false;
      })
    ]);
    return () => {
      disposed = true;
      unsubscribe();
    };
  });

  function handleWindowBlur() {
    if (quickLaunchSelectionInFlight) return;
    invoke('hide_quick_launch_panel_on_focus_loss').catch((error) => {
      console.error('Failed to hide quick launch panel on focus loss', error);
    });
  }
</script>

<svelte:window onkeydown={handleKeydown} onblur={handleWindowBlur} />

<div class="quick-launch-panel surface" {@attach panelEnter('bottom')} {@attach panelExit('bottom')} aria-labelledby="quick-launch-title" aria-describedby="quick-launch-desc" role="dialog" aria-modal="true" tabindex="-1">
  <header class="quick-launch-panel-header">
    <div class="quick-launch-panel-copy">
      <span id="quick-launch-title">Quick Launch</span>
    </div>
    <kbd>↑↓ Enter Esc</kbd>
  </header>
  <div class="rows" class:empty={!sortedLaunchers.length} role="listbox" aria-label="Pinned Explorer launchers">
    {#if sortedLaunchers.length}
      {#each sortedLaunchers as launcher, index (launcher.shortcutPath)}
        <div class="launcher-row" role="none">
          <!-- svelte-ignore a11y_role_supports_aria_props -->
          <button
            bind:this={launcherButtons[index]}
            class:focused={index === focusedIndex}
            tabindex={index === focusedIndex ? 0 : -1}
            title={launcher.targetPath ?? launcher.shortcutPath}
            type="button"
            role="option"
            aria-selected={index === focusedIndex}
            aria-haspopup="menu"
            onclick={() => {
              if (suppressNextRowClick) {
                suppressNextRowClick = false;
                return;
              }
              void chooseLauncher(launcher);
            }}
            oncontextmenu={(event) => {
              event.preventDefault();
              event.stopPropagation();
              openQuickLaunchMenu(launcher, event.currentTarget, event.clientX, event.clientY);
            }}
            onfocus={() => (focusedIndex = index)}
          >
            <span class="launcher-icon" aria-hidden="true">
              <img src={iconSrc(launcher.iconUrl)} alt="" onerror={() => markIconFailed(launcher.iconUrl)} />
            </span>
            <span class="launcher-copy">
              <strong>{launcher.name}</strong>
              <small>{getLauncherDetail(launcher)}</small>
            </span>
          </button>
        </div>
      {/each}
    {:else}
      <EmptyState class="quick-launch-empty" title="No pinned Explorer launchers." />
    {/if}
  </div>
  {#if contextLauncher}
    {#key contextLauncher}
      <Menu
        label={`${contextLauncher.launcher.name} actions`}
        anchor={{ x: contextLauncher.x, y: contextLauncher.y }}
        returnFocus={contextLauncher.origin}
        onclose={() => (contextLauncher = null)}
      >
        <MenuItem aria-label="Run as administrator" onclick={() => void runContextLauncherAsAdmin()}>Run as administrator</MenuItem>
      </Menu>
    {/key}
  {/if}
</div>

<style>
  .quick-launch-panel {
    background: var(--js-bg-surface-backdrop, var(--js-bg-surface));
    border: 1px solid var(--js-color-border);
    box-sizing: border-box;
    color: var(--js-color-text);
    display: flex;
    flex-direction: column;
    font-family: var(--js-font-sans);
    gap: var(--js-space-2);
    height: 100%;
    min-height: 0;
    overflow: hidden;
    padding: var(--js-space-2);
    width: 100%;
  }

  .quick-launch-panel-header {
    align-items: flex-end;
    border-bottom: 1px solid var(--js-color-border-soft);
    display: flex;
    flex: 0 0 auto;
    gap: var(--js-space-2);
    justify-content: space-between;
    padding-bottom: var(--js-space-1-5);
  }

  .quick-launch-panel-copy {
    display: grid;
    gap: var(--js-space-0-5);
    min-width: 0;
  }

  .quick-launch-panel-copy span {
    color: var(--js-color-text-muted);
    font: var(--js-type-body-strong);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .quick-launch-panel-header kbd {
    background: var(--js-color-surface-overlay);
    border: 1px solid var(--js-color-border);
    border-radius: var(--js-radius-sm);
    color: var(--js-color-text-muted);
    font-size: var(--js-text-caption);
    font-weight: var(--js-weight-semibold);
    line-height: 1;
    padding: var(--js-space-0-5) var(--js-space-1-5);
    white-space: nowrap;
  }

  .rows {
    align-content: start;
    display: grid;
    flex: 1 1 auto;
    gap: var(--js-space-1-5);
    min-height: 0;
    overflow: auto;
    padding-right: var(--js-space-0-5);
    scrollbar-color: var(--js-scrollbar-thumb) var(--js-scrollbar-track);
  }

  .rows.empty {
    align-content: center;
  }

  .launcher-row {
    position: relative;
  }

  .rows button {
    font: inherit;
    align-items: center;
    background: transparent;
    border: 1px solid transparent;

    border-radius: var(--js-radius-md);
    color: inherit;
    cursor: pointer;
    display: grid;
    gap: var(--js-space-2);
    grid-template-columns: 1.6rem minmax(0, 1fr);
    min-width: 0;
    min-height: 2.35rem;
    padding: var(--js-space-1) var(--js-space-1-5);
    text-align: left;
    width: 100%;
  }

  .rows button:hover,
  .rows button.focused {
    background: var(--js-color-selected);
  }

  .rows button:focus-visible {
    background: var(--js-color-selected);
    outline: 2px solid var(--js-focus-color);
    outline-offset: -2px;
  }

  .launcher-icon {
    align-items: center;
    background: transparent;
    border: none;
    border-radius: var(--js-radius-sm);
    display: grid;
    height: 1.6rem;
    justify-items: center;
    overflow: hidden;
    width: 1.6rem;
  }

  .launcher-icon img {
    display: block;
    height: 1rem;
    width: 1rem;
  }

  .launcher-copy {
    display: grid;
    gap: 0.04rem;
    min-width: 0;
  }

  .launcher-copy strong,
  .launcher-copy small {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .launcher-copy strong {
    font: var(--js-type-body);
    font-weight: var(--js-weight-semibold);
  }

  .launcher-copy small {
    color: var(--js-color-text-muted);
    font: var(--js-type-caption);
  }

  @media (max-width: 420px) {
    .quick-launch-panel {
      gap: var(--js-space-1-5);
      padding: var(--js-space-1-5);
    }

    .quick-launch-panel-header {
      align-items: center;
    }

    .quick-launch-panel-header kbd,
    .launcher-copy small {
      display: none;
    }

    .rows button {
      grid-template-columns: 1.45rem minmax(0, 1fr);
      min-height: 2.2rem;
    }

    .launcher-icon {
      height: 1.45rem;
      width: 1.45rem;
    }

    .launcher-icon img {
      height: 0.9rem;
      width: 0.9rem;
    }
  }
</style>
