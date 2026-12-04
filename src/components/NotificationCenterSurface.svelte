<script lang="ts">
  import { onMount, tick } from 'svelte';
  import { IPC_COMMANDS } from '../ipc/commands';
  import { EVENTS } from '../ipc/events';
  import { invoke } from '../ipc/invoke';
  import { listenHere, subscribeAll } from '../ipc/subscriptions';
  import { stateFeed } from '../lib/stateFeed.svelte';
  import {
    focusAssistLabel,
    groupByApp,
    parseNotificationCenterSnapshot,
    relativeTime,
    type NotificationCenterSnapshot
  } from '../features/notifications/notificationCenter';
  import { Button, EmptyState, IconButton, InlineStatus, Skeleton, Switch, panelEnter, panelExit } from '../ui';

  // PRD-32 notification center flyout (window `notification-center`). Rust owns every piece of state: the surface follows
  // the `notification-center` feed while it is open (the open event subscribes afresh, the closed event releases), and
  // every action is a command whose effect shows up in the next frame (no optimistic state). Notification text is
  // untrusted app content and is only ever rendered as text. No timers: relative times are computed per frame.
  const ACCESS_NOTE = 'Windows notifications need notification access; JasonShell notifications still appear here';

  const feed = stateFeed('notification-center');
  let releaseFeed: (() => void) | null = null;
  let isOpen = false;

  const failed = $derived(feed.error !== null || feed.status === 'error');
  const snapshot: NotificationCenterSnapshot | null = $derived(parseNotificationCenterSnapshot(feed.value));
  // Read alongside each frame so "5m ago" is as fresh as the latest snapshot.
  const now = $derived(snapshot ? Date.now() : 0);
  const groups = $derived(groupByApp(snapshot?.entries ?? []));
  const hasEntries = $derived(groups.length > 0);
  const accessMissing = $derived(snapshot !== null && (snapshot.access === 'denied' || snapshot.access === 'unavailable'));

  function call(command: string, args: Record<string, unknown> | undefined, what: string) {
    void invoke(command, args).catch((error) => console.error(`Notification center: ${what} failed`, error));
  }

  let dialog: HTMLElement | undefined = $state();

  function follow() {
    isOpen = true;
    lastMarked = '';
    pendingFocus = null;
    releaseFeed?.();
    releaseFeed = feed.start();
    // Focus lands on the dialog itself so it announces "Notifications, dialog"; Tab then reaches the switch first.
    dialog?.focus({ preventScroll: true });
  }

  const dndSwitch = () => dialog?.querySelector<HTMLElement>('.notification-center-dnd') ?? null;
  const dismissButton = (id: string) =>
    Array.from(dialog?.querySelectorAll<HTMLElement>('[data-dismiss-id]') ?? []).find((button) => button.dataset.dismissId === id) ?? null;

  /**
   * Where focus goes once a focused Dismiss (or Clear all) has done its work: the next entry's Dismiss, else the
   * previous one, else the Do not disturb switch. Entries leave only with the next frame, so this waits for one that no
   * longer lists the entry.
   */
  let pendingFocus: { id: string | null; candidates: string[] } | null = null;

  function rememberFocus(id: string | null) {
    const active = document.activeElement;
    const focusedHere = id === null ? active?.classList.contains('notification-center-clear') : active instanceof HTMLElement && active.dataset.dismissId === id;
    if (!focusedHere) return;
    const order = groups.flatMap((group) => group.entries.map((entry) => entry.id));
    const at = id === null ? -1 : order.indexOf(id);
    pendingFocus = { id, candidates: id === null ? [] : [order[at + 1], order[at - 1]].filter((candidate): candidate is string => Boolean(candidate)) };
  }

  async function restoreFocus(value: unknown) {
    const pending = pendingFocus;
    const next = parseNotificationCenterSnapshot(value);
    if (!pending || !next) return;
    const ids = new Set(next.entries.map((entry) => entry.id));
    if (pending.id !== null ? ids.has(pending.id) : ids.size > 0) return;
    pendingFocus = null;
    await tick();
    const target = pending.candidates.filter((id) => ids.has(id)).map(dismissButton).find(Boolean) ?? dndSwitch() ?? dialog;
    target?.focus({ preventScroll: false });
  }

  function dismiss(id: string) {
    rememberFocus(id);
    void invoke(IPC_COMMANDS.dismissNotification, { id }).catch((error) => {
      if (pendingFocus?.id === id) pendingFocus = null;
      console.error('Notification center: dismiss failed', error);
    });
  }

  function clearAll() {
    rememberFocus(null);
    void invoke(IPC_COMMANDS.clearNotifications).catch((error) => {
      if (pendingFocus?.id === null) pendingFocus = null;
      console.error('Notification center: clear all failed', error);
    });
  }

  function stopFollowing() {
    isOpen = false;
    releaseFeed?.();
    releaseFeed = null;
  }

  // Mark read once per distinct unread list: one request in flight at a time, and a frame that still reports the
  // same unread entries (an entry stamped later than Rust's read mark, say) does not ask again, so a mark can never
  // turn into a request/frame loop.
  let lastMarked = '';
  let marking = false;
  /** A frame that arrived while a mark was in flight; checked once that mark settles. */
  let deferred: unknown = undefined;
  function markReadIfNeeded(value: unknown) {
    if (marking) {
      deferred = value;
      return;
    }
    const next = parseNotificationCenterSnapshot(value);
    if (!isOpen || !next || next.unreadCount === 0) return;
    const key = `${next.unreadCount}:${next.entries.map((entry) => entry.id).join('\u0000')}`;
    if (key === lastMarked) return;
    lastMarked = key;
    marking = true;
    void invoke(IPC_COMMANDS.markNotificationsRead)
      .catch((error) => console.error('Notification center: mark read failed', error))
      .finally(() => {
        marking = false;
        const pending = deferred;
        deferred = undefined;
        if (pending !== undefined) markReadIfNeeded(pending);
      });
  }

  function handleKeydown(event: KeyboardEvent) {
    if (event.key === 'Escape') call(IPC_COMMANDS.hideNotificationCenter, undefined, 'hide');
  }

  onMount(() => {
    const stopSnapshots = feed.onSnapshot((value) => {
      markReadIfNeeded(value);
      void restoreFocus(value);
    });
    const unsubscribe = subscribeAll([
      () => listenHere(EVENTS.notificationCenterOpen, follow),
      () => listenHere(EVENTS.notificationCenterClosed, stopFollowing)
    ]);
    return () => {
      stopFollowing();
      stopSnapshots();
      unsubscribe();
    };
  });
</script>

<svelte:window onkeydown={handleKeydown} />

<div class="notification-center" id="notification-center" role="dialog" aria-label="Notifications" tabindex="-1" bind:this={dialog} {@attach panelEnter()} {@attach panelExit()}>
  <header class="notification-center-header">
    <h1 class="notification-center-title">Notifications</h1>
    <Switch
      class="notification-center-dnd"
      label="Do not disturb"
      checked={snapshot?.doNotDisturb ?? false}
      disabled={!snapshot}
      onchange={(enabled) => call(IPC_COMMANDS.setDoNotDisturb, { enabled }, 'Do not disturb')}
    />
  </header>
  <div class="notification-center-meta">
    <p class="notification-center-focus">{snapshot ? focusAssistLabel(snapshot.focusAssist) : ''}</p>
    {#if hasEntries && !failed}
      <Button size="sm" variant="ghost" class="notification-center-clear" onclick={clearAll}>Clear all</Button>
    {/if}
  </div>

  {#if failed}
    <InlineStatus tone="error" role="status">Notifications unavailable</InlineStatus>
  {:else if !snapshot}
    <InlineStatus tone="loading">Loading notifications…</InlineStatus>
    <Skeleton lines={3} height="40px" />
  {:else}
    {#if accessMissing}
      <InlineStatus tone="info" class="notification-center-access">{ACCESS_NOTE}</InlineStatus>
    {/if}
    {#if hasEntries}
      <div class="notification-center-list">
        {#each groups as group (group.appName)}
          <section class="notification-group" aria-label={group.appName}>
            <h2 class="notification-group-name">{group.appName}</h2>
            <ul class="notification-group-entries">
              {#each group.entries as entry (entry.id)}
                <li class="notification-entry">
                  <div class="notification-entry-text">
                    <div class="notification-entry-head">
                      <p class="notification-entry-title" title={entry.title}>{entry.title}</p>
                      <span class="notification-entry-time">{relativeTime(entry.arrivedAtMs, now)}</span>
                    </div>
                    {#if entry.body}<p class="notification-entry-body" title={entry.body}>{entry.body}</p>{/if}
                  </div>
                  <IconButton
                    size="sm"
                    class="notification-entry-dismiss"
                    label={`Dismiss ${entry.title}`}
                    tooltip=""
                    icon="close"
                    data-dismiss-id={entry.id}
                    onclick={() => dismiss(entry.id)}
                  />
                </li>
              {/each}
            </ul>
          </section>
        {/each}
      </div>
    {:else}
      <EmptyState class="notification-center-empty" title="No notifications" />
    {/if}
  {/if}
</div>

<style>
  :global(:root) {
    --js-panel-plate: var(--js-surface-raised);
  }

  .notification-center {
    background: var(--js-surface-raised);
    border: 1px solid var(--js-color-border);
    box-shadow: var(--js-elevation-2), var(--js-inset-highlight);
    box-sizing: border-box;
    color: var(--js-fg);
    display: flex;
    flex-direction: column;
    gap: var(--js-space-2);
    height: 100vh;
    min-width: 0;
    overflow: hidden;
    padding: var(--js-space-3);
    width: 100%;
  }

  /* The dialog takes focus only programmatically, on open; its own ring would outline the whole window. */
  .notification-center:focus {
    outline: none;
  }

  .notification-center-header {
    align-items: center;
    display: flex;
    gap: var(--js-space-2);
    justify-content: space-between;
  }

  .notification-center-title {
    color: var(--js-fg-strong);
    font: var(--js-type-subtitle);
    margin: 0;
  }

  .notification-center-header :global(.notification-center-dnd) {
    flex-direction: row-reverse;
    flex: 0 0 auto;
  }

  .notification-center-meta {
    align-items: center;
    border-bottom: 1px solid var(--js-stroke-soft);
    display: flex;
    gap: var(--js-space-2);
    justify-content: space-between;
    min-height: var(--js-control-sm);
    padding-bottom: var(--js-space-2);
  }

  .notification-center-focus {
    color: var(--js-fg-muted);
    font: var(--js-type-caption);
    margin: 0;
  }

  .notification-center-list {
    display: grid;
    flex: 1 1 auto;
    gap: var(--js-space-3);
    align-content: start;
    min-height: 0;
    overflow-x: hidden;
    overflow-y: auto;
    scrollbar-color: var(--js-scrollbar-thumb) var(--js-scrollbar-track);
    scrollbar-width: thin;
  }

  .notification-group {
    display: grid;
    gap: var(--js-space-1);
    min-width: 0;
  }

  .notification-group-name {
    color: var(--js-fg-muted);
    font: var(--js-type-caption);
    font-weight: var(--js-weight-semibold);
    margin: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .notification-group-entries {
    display: grid;
    gap: var(--js-space-1);
    list-style: none;
    margin: 0;
    padding: 0;
  }

  .notification-entry {
    align-items: start;
    background: var(--js-color-surface-overlay);
    border: 1px solid var(--js-stroke-soft);
    border-radius: var(--js-radius-md);
    display: grid;
    gap: var(--js-space-1);
    grid-template-columns: minmax(0, 1fr) auto;
    padding: var(--js-space-2);
  }

  .notification-entry-text {
    display: grid;
    gap: var(--js-space-0-5);
    min-width: 0;
  }

  .notification-entry-head {
    align-items: baseline;
    display: flex;
    gap: var(--js-space-2);
    min-width: 0;
  }

  .notification-entry-title {
    color: var(--js-fg-strong);
    flex: 1 1 auto;
    font: var(--js-type-body-strong);
    margin: 0;
    min-width: 0;
    overflow-wrap: anywhere;
    /* Long titles clamp; the Dismiss button's name still carries the whole title. */
    display: -webkit-box;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 3;
    line-clamp: 3;
    overflow: hidden;
  }

  .notification-entry-time {
    color: var(--js-fg-muted);
    flex: 0 0 auto;
    font: var(--js-type-caption);
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }

  .notification-entry-body {
    color: var(--js-fg);
    font: var(--js-type-body);
    margin: 0;
    overflow-wrap: anywhere;
    display: -webkit-box;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 5;
    line-clamp: 5;
    overflow: hidden;
  }

  .notification-center :global(.notification-center-empty) {
    flex: 1 1 auto;
  }
</style>
