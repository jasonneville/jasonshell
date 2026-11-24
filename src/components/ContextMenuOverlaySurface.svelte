<script lang="ts">
  import { onMount, tick } from 'svelte';
  import { listenHere, subscribeAll } from '../ipc/subscriptions';
  import { Typeahead } from '../ui/menuContext';
  import ContextMenu from './ContextMenu.svelte';
  import ContextMenuItem from './ContextMenuItem.svelte';
  import ContextMenuSeparator from './ContextMenuSeparator.svelte';
  import {
    CONTEXT_MENU_OVERLAY_OPEN_EVENT,
    type ContextMenuOverlayRequest,
    dispatchContextMenuOverlaySelection,
    hideContextMenuOverlay
  } from '../lib/contextMenuOverlay';
  import { positionScrollableContextMenuInViewport } from '../lib/contextMenuPosition';

  let request = $state.raw<ContextMenuOverlayRequest | null>(null);
  let menuElement = $state<HTMLDivElement | null>(null);
  const typeahead = new Typeahead();
  const MENU_INSET = 8;
  const FOCUS_GUTTER = 4;
  let placement = $state.raw<{ x: number; y: number; maxHeight?: number }>({ x: MENU_INSET, y: MENU_INSET });
  let positioned = $state(false);

  function enabledMenuItems(): HTMLButtonElement[] {
    return Array.from(menuElement?.querySelectorAll<HTMLButtonElement>('button:not(:disabled).context-menu-item') ?? []);
  }

  function focusMenuItem(index: number) {
    const menu = menuElement;
    const items = enabledMenuItems();
    if (!menu || items.length === 0) return;
    const item = items[(index + items.length) % items.length];
    item.focus({ preventScroll: true });
    if (menu.scrollHeight <= menu.clientHeight) return;

    // offsetTop is relative to the positioned menu, unaffected by its opening animation.
    const top = item.offsetTop - FOCUS_GUTTER;
    const bottom = item.offsetTop + item.offsetHeight + FOCUS_GUTTER;
    if (top < menu.scrollTop) {
      menu.scrollTop = top;
    } else if (bottom > menu.scrollTop + menu.clientHeight) {
      menu.scrollTop = bottom - menu.clientHeight;
    }
  }

  async function positionMenu() {
    const currentRequest = request;
    await tick();
    if (!currentRequest || request !== currentRequest || !menuElement) return;
    const currentMenuElement = menuElement;
    // scrollHeight reflects the full content even when the previous menu was scroll-clamped.
    // offsetWidth is not affected by the shared menu's opening transform.
    const menuHeight = menuElement.scrollHeight + menuElement.offsetHeight - menuElement.clientHeight;
    const menuWidth = menuElement.offsetWidth;
    const source = request.source;
    const anchor = source === 'bottom-bar'
      ? { x: MENU_INSET, y: Math.max(MENU_INSET, window.innerHeight - menuHeight - MENU_INSET) }
      : { x: MENU_INSET, y: MENU_INSET };
    placement = positionScrollableContextMenuInViewport(
      anchor,
      { width: menuWidth, height: menuHeight },
      { width: window.innerWidth, height: window.innerHeight }
    );
    positioned = true;
    await tick();
    if (request !== currentRequest || !menuElement || menuElement !== currentMenuElement) return;
    focusMenuItem(0);
  }

  function dismiss() {
    const source = request?.source;
    request = null;
    typeahead.reset();
    // The native hide command restores origin focus only for dismissal, not selected actions.
    void hideContextMenuOverlay(source, true).catch((error) => console.error('Failed to hide context menu overlay', error));
  }

  function select(action: string) {
    if (!request) return;
    const selection = { source: request.source, kind: request.kind, token: request.token, action };
    request = null;
    void dispatchContextMenuOverlaySelection(selection).catch((error) => {
      console.error('Failed to dispatch context menu action', error);
    });
    void hideContextMenuOverlay().catch((error) => console.error('Failed to hide context menu overlay', error));
  }

  function handleKeydown(event: KeyboardEvent) {
    if (event.key === 'Escape') {
      event.preventDefault();
      dismiss();
      return;
    }
    const items = enabledMenuItems();
    if (items.length === 0) return;
    const activeIndex = items.indexOf(document.activeElement as HTMLButtonElement);
    if (event.key === 'ArrowDown') {
      event.preventDefault();
      focusMenuItem(activeIndex + 1);
    } else if (event.key === 'ArrowUp') {
      event.preventDefault();
      focusMenuItem(activeIndex - 1);
    } else if (event.key === 'Home') {
      event.preventDefault();
      focusMenuItem(0);
    } else if (event.key === 'End') {
      event.preventDefault();
      focusMenuItem(items.length - 1);
    } else if (event.key.length === 1 && event.key !== ' ' && !event.ctrlKey && !event.metaKey && !event.altKey) {
      const match = typeahead.next(items, activeIndex, event.key);
      if (match >= 0) focusMenuItem(match);
    }
  }

  onMount(() => subscribeAll([
    () => listenHere<ContextMenuOverlayRequest>(CONTEXT_MENU_OVERLAY_OPEN_EVENT, (event) => {
      positioned = false;
      typeahead.reset();
      placement = { x: MENU_INSET, y: MENU_INSET };
      request = event.payload;
      void positionMenu();
    })
  ]));
</script>

<svelte:window onkeydown={handleKeydown} onblur={dismiss} onresize={positionMenu} />

{#if request}
  <div class="context-menu-overlay-backdrop" class:positioned onpointerdown={dismiss} role="presentation">
    <ContextMenu
      className="context-menu-overlay"
      ariaLabel="Context menu"
      style={`left:${placement.x}px;top:${placement.y}px;${placement.maxHeight === undefined ? '' : `max-height:${placement.maxHeight}px`}`}
      bind:element={menuElement}
      onclick={(event) => event.stopPropagation()}
      onpointerdown={(event) => event.stopPropagation()}
    >
    {#if request.kind === 'pin'}
      <ContextMenuItem icon="preview" onClick={() => select('open')}>Open</ContextMenuItem>
      <ContextMenuItem icon="code_blocks" onClick={() => select('openInVscode')}>Open in VS Code</ContextMenuItem>
      <ContextMenuSeparator />
      <ContextMenuItem icon="delete" destructive onClick={() => select('unpin')}>Unpin</ContextMenuItem>
    {:else if request.kind === 'task-group'}
      <ContextMenuItem icon="monitor_heart" onClick={() => select('process')} disabled={!request.processId}>Open in Process Manager</ContextMenuItem>
      <ContextMenuItem icon="add_location" onClick={() => select('pin')}>Pin to taskbar</ContextMenuItem>
      <ContextMenuSeparator />
      <ContextMenuItem icon="close" destructive onClick={() => select('closeAll')}>Close all windows</ContextMenuItem>
    {:else if request.kind === 'task-window'}
      <ContextMenuItem icon="preview" onClick={() => select('focus')}>{request.isMinimized ? 'Restore' : 'Switch to'}</ContextMenuItem>
      <ContextMenuItem icon="preview" onClick={() => select('minimize')} disabled={request.isMinimized}>Minimize</ContextMenuItem>
      <ContextMenuItem icon="monitor_heart" onClick={() => select('process')} disabled={!request.processId}>Open in Process Manager</ContextMenuItem>
      <ContextMenuItem icon="add_location" onClick={() => select('pin')}>Pin to taskbar</ContextMenuItem>
      <ContextMenuSeparator />
      <ContextMenuItem icon="close" destructive onClick={() => select('close')}>Close window</ContextMenuItem>
    {/if}
    </ContextMenu>
  </div>
{/if}

<style>
  .context-menu-overlay-backdrop {
    height: 100%;
    inset: 0;
    position: fixed;
    width: 100%;
  }
  .context-menu-overlay-backdrop :global(.context-menu-overlay) {
    overflow-y: auto;
    overscroll-behavior-y: contain;
    scroll-padding-block: 4px;
    visibility: hidden;
  }
  .context-menu-overlay-backdrop.positioned :global(.context-menu-overlay) { visibility: visible; }
</style>
