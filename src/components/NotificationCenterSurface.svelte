<script lang="ts">
  import { onMount, tick } from 'svelte';
  import { SvelteSet } from 'svelte/reactivity';
  import { IPC_COMMANDS } from '../ipc/commands';
  import { EVENTS } from '../ipc/events';
  import { invoke } from '../ipc/invoke';
  import { listenHere, subscribeAll } from '../ipc/subscriptions';
  import { stateFeed } from '../lib/stateFeed.svelte';
  import { iconSrc, markIconFailed } from '../lib/iconFailures.svelte';
  import { handlePanelEscape } from '../lib/panelEscape';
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
  // Layout is concept B5 (docs/mockups/notification-bell-and-center-mockups.html): dense one-line rows under per-app
  // headings. A row's main button opens the notification's source (Rust activates, removes the entry and hides the flyout);
  // a small chevron button beside it expands the body in place, and the Dismiss X shows on hover / focus-within at the
  // right edge.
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

  /** Rows the user expanded, by entry id; survives unrelated frames and is pruned when an entry leaves. */
  const expanded = new SvelteSet<string>();
  /**
   * Entries that were unread while this opening of the flyout lasts: the newest `unreadCount` of each frame, collected
   * before mark-read zeroes the count, so the bold emphasis survives the mark-read frame. Reset on every open.
   */
  const unread = new SvelteSet<string>();

  function trackFrame(value: unknown) {
    const next = parseNotificationCenterSnapshot(value);
    if (!isOpen || !next) return;
    const ids = new Set(next.entries.map((entry) => entry.id));
    for (const id of expanded) if (!ids.has(id)) expanded.delete(id);
    for (const id of unread) if (!ids.has(id)) unread.delete(id);
    for (const id of bodyIds.keys()) if (!ids.has(id)) bodyIds.delete(id);
    for (const entry of next.entries.slice(0, next.unreadCount)) unread.add(entry.id);
  }

  /**
   * DOM ids for expanded bodies (`aria-controls` targets). Entry ids carry ':' and arbitrary app id characters, so each
   * entry gets a per-component counter instead; stable while the entry is listed, pruned with it.
   */
  const bodyIdPrefix = $props.id();
  const bodyIds = new Map<string, string>();
  let nextBodyId = 0;
  function bodyId(id: string) {
    let found = bodyIds.get(id);
    if (!found) bodyIds.set(id, (found = `${bodyIdPrefix}-notification-body-${(nextBodyId += 1)}`));
    return found;
  }

  function toggleRow(id: string) {
    if (expanded.has(id)) expanded.delete(id);
    else expanded.add(id);
  }

  /**
   * On a row's open button: ArrowUp / ArrowDown walk the open buttons (no wrap) and never expand or collapse;
   * ArrowRight expands that row and ArrowLeft collapses it. None of them activate.
   */
  function handleRowKeydown(event: KeyboardEvent, id: string) {
    if (event.key === 'ArrowRight' || event.key === 'ArrowLeft') {
      event.preventDefault();
      if (event.key === 'ArrowRight') expanded.add(id);
      else expanded.delete(id);
      return;
    }
    if (event.key !== 'ArrowDown' && event.key !== 'ArrowUp') return;
    const opens = Array.from(dialog?.querySelectorAll<HTMLElement>('.notification-entry-open') ?? []);
    const at = opens.indexOf(event.currentTarget as HTMLElement);
    if (at < 0) return;
    event.preventDefault();
    opens[at + (event.key === 'ArrowDown' ? 1 : -1)]?.focus();
  }

  /** Opening a row is Rust's job end to end: it removes the entry and hides the flyout, so nothing changes here. */
  function activate(id: string) {
    call(IPC_COMMANDS.activateNotification, { id }, 'open');
  }

  const initial = (name: string) => (Array.from(name.trim())[0] ?? '?').toUpperCase();

  function follow() {
    isOpen = true;
    lastMarked = '';
    pendingFocus = null;
    userEmptying = null;
    expanded.clear();
    unread.clear();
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

  /**
   * Set when the user's own Dismiss / Clear all may empty the list: the next frame with no entries then closes the
   * flyout (once). A failed call, a fresh opening, or a non-empty frame that already reflects the action (the dismissed
   * entry is gone, or a new entry arrived) drops it, so an emptying the user did not cause (poller reconcile,
   * activation) never hides. A stale frame from before the action (say a mark-read frame still listing the dismissed
   * entry, with nothing new) keeps it. The empty frame may land before the call settles.
   */
  let userEmptying: { id: string | null; known: Set<string> } | null = null;

  function expectEmptying(id: string | null) {
    userEmptying = { id, known: new Set(groups.flatMap((group) => group.entries.map((entry) => entry.id))) };
  }

  function hideIfUserEmptied(value: unknown) {
    const pending = userEmptying;
    const next = parseNotificationCenterSnapshot(value);
    if (!isOpen || !next || !pending) return;
    if (next.entries.length === 0) {
      userEmptying = null;
      hide();
      return;
    }
    const stale =
      next.entries.every((entry) => pending.known.has(entry.id)) && (pending.id === null || next.entries.some((entry) => entry.id === pending.id));
    if (!stale) userEmptying = null;
  }

  function dismiss(id: string) {
    rememberFocus(id);
    expectEmptying(id);
    void invoke(IPC_COMMANDS.dismissNotification, { id }).catch((error) => {
      userEmptying = null;
      if (pendingFocus?.id === id) pendingFocus = null;
      console.error('Notification center: dismiss failed', error);
    });
  }

  function clearAll() {
    rememberFocus(null);
    expectEmptying(null);
    void invoke(IPC_COMMANDS.clearNotifications).catch((error) => {
      userEmptying = null;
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

  const hide = () => call(IPC_COMMANDS.hideNotificationCenter, undefined, 'hide');

  function handleKeydown(event: KeyboardEvent) {
    handlePanelEscape(event, hide);
  }

  onMount(() => {
    const stopSnapshots = feed.onSnapshot((value) => {
      trackFrame(value);
      markReadIfNeeded(value);
      void restoreFocus(value);
      hideIfUserEmptied(value);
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
    <IconButton class="notification-center-close" icon="close" label="Close notifications" onclick={hide} />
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
    <Skeleton lines={3} height="30px" />
  {:else}
    {#if accessMissing}
      <InlineStatus tone="info" class="notification-center-access">{ACCESS_NOTE}</InlineStatus>
    {/if}
    {#if hasEntries}
      <div class="notification-center-list">
        {#each groups as group (group.appName)}
          <section class="notification-group" aria-label={group.appName}>
            <h2 class="notification-group-name">
              <span class="notification-group-label">{group.appName}</span>
              <span class="notification-group-count" aria-hidden="true">{group.entries.length}</span>
            </h2>
            <ul class="notification-group-entries">
              {#each group.entries as entry (entry.id)}
                {@const isExpanded = expanded.has(entry.id)}
                {@const src = iconSrc(entry.iconUrl)}
                {@const time = relativeTime(entry.arrivedAtMs, now)}
                <li class={['notification-entry', isExpanded && 'is-expanded']} data-unread={unread.has(entry.id) ? '' : undefined}>
                  <button type="button" class="notification-entry-open" onclick={() => activate(entry.id)} onkeydown={(event) => handleRowKeydown(event, entry.id)}>
                    {#if src}
                      <img class="notification-entry-icon" {src} alt="" draggable="false" onerror={() => markIconFailed(entry.iconUrl)} />
                    {:else}
                      <span class="notification-entry-icon notification-entry-icon-fallback" data-notification-icon-fallback aria-hidden="true"
                        >{initial(group.appName)}</span
                      >
                    {/if}
                    <span class="notification-entry-title">{entry.title}</span>
                    {#if entry.body && !isExpanded}<span class="notification-entry-snippet">{entry.body}</span>{/if}
                    <span class="notification-entry-time"
                      >{time.replace(/ ago$/, '')}{#if time.endsWith(' ago')}<span class="notification-entry-sr"> ago</span>{/if}</span
                    >
                  </button>
                  <IconButton
                    size="sm"
                    class="notification-entry-expand"
                    label={`Details for ${entry.title}`}
                    tooltip=""
                    aria-expanded={isExpanded}
                    aria-controls={isExpanded && entry.body ? bodyId(entry.id) : undefined}
                    onclick={() => toggleRow(entry.id)}
                  >
                    <svg class="notification-entry-chevron" viewBox="0 -960 960 960" aria-hidden="true" focusable="false">
                      <path d="M480-345 240-585l56-56 184 184 184-184 56 56-240 240Z" />
                    </svg>
                  </IconButton>
                  <IconButton
                    size="sm"
                    class="notification-entry-dismiss"
                    label={`Dismiss ${entry.title}`}
                    tooltip=""
                    icon="close"
                    data-dismiss-id={entry.id}
                    onclick={() => dismiss(entry.id)}
                  />
                  {#if isExpanded && entry.body}
                    <p class="notification-entry-body" id={bodyId(entry.id)}>{entry.body}</p>
                  {/if}
                </li>
              {/each}
            </ul>
          </section>
        {/each}
      </div>
      <p class="notification-center-keys" aria-hidden="true">
        <kbd>↑</kbd><kbd>↓</kbd> move <kbd>Enter</kbd> open <kbd>→</kbd><kbd>←</kbd> details <kbd>Esc</kbd> close
      </p>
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
    background: var(--js-notification-flyout-bg);
    border: 1px solid var(--js-notification-flyout-border);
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
  }

  .notification-center-title {
    color: var(--js-fg-strong);
    flex: 1 1 auto;
    font: var(--js-type-subtitle);
    margin: 0;
    min-width: 0;
  }

  .notification-center-header :global(.notification-center-dnd) {
    flex-direction: row-reverse;
    flex: 0 0 auto;
  }

  .notification-center-header :global(.notification-center-close) {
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
    align-content: start;
    display: grid;
    flex: 1 1 auto;
    gap: var(--js-space-2);
    min-height: 0;
    overflow-x: hidden;
    overflow-y: auto;
    scrollbar-color: var(--js-scrollbar-thumb) var(--js-scrollbar-track);
    scrollbar-width: thin;
  }

  .notification-group {
    display: grid;
    gap: var(--js-space-0-5);
    min-width: 0;
  }

  .notification-group-name {
    align-items: baseline;
    color: var(--js-fg-muted);
    display: flex;
    font: var(--js-type-caption);
    font-weight: var(--js-weight-semibold);
    gap: var(--js-space-1-5);
    margin: 0;
    min-width: 0;
    padding: var(--js-space-1) var(--js-space-1-5) 0;
  }

  .notification-group-label {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .notification-group-count {
    color: var(--js-fg-subtle);
    flex: 0 0 auto;
    font-variant-numeric: tabular-nums;
    font-weight: var(--js-weight-regular);
  }

  .notification-group-entries {
    display: grid;
    gap: 1px;
    list-style: none;
    margin: 0;
    padding: 0;
  }

  /* B5 dense row: the open button (app icon, title, body excerpt, time), then the Details chevron and the Dismiss X at
     the right edge. Both small buttons are always in the layout, so revealing the X never shifts the row; only its
     opacity changes. DOM order matches visual order: open, details, dismiss. */
  .notification-entry {
    align-items: start;
    border-radius: var(--js-radius-md);
    column-gap: var(--js-space-0-5);
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto auto;
    min-width: 0;
    padding-inline-end: var(--js-space-1);
    transition: background-color var(--js-duration-fast) var(--js-ease-standard);
  }

  .notification-entry:hover,
  .notification-entry:focus-within,
  .notification-entry.is-expanded {
    background: var(--js-color-surface-overlay);
  }

  .notification-entry-open {
    align-items: flex-start;
    appearance: none;
    background: none;
    border: 0;
    border-radius: var(--js-radius-md);
    color: var(--js-fg);
    cursor: pointer;
    display: flex;
    font: var(--js-type-body);
    gap: var(--js-space-2);
    margin: 0;
    min-width: 0;
    padding: var(--js-space-1-5);
    text-align: start;
    width: 100%;
  }

  .notification-entry-open:focus-visible {
    box-shadow: var(--js-focus-ring);
    outline: none;
  }

  /* Every item on the line shares the body line box, so icons and text centre on the first line when a row expands. */
  .notification-entry-open > * {
    flex: 0 0 auto;
    line-height: var(--js-leading-body);
  }

  /* The Details chevron: quiet at rest, full colour on its own hover; points down, flips up while expanded. */
  .notification-entry :global(.notification-entry-expand) {
    color: var(--js-fg-subtle);
    margin-top: calc(var(--js-space-1-5) + (var(--js-leading-body) - var(--js-control-sm)) / 2);
  }

  /* The highlighted row already marks the expanded state; the chevron flip says it, so no selected plate on top. */
  .notification-entry :global(.notification-entry-expand[aria-expanded='true']) {
    background: transparent;
    border-color: transparent;
  }

  .notification-entry :global(.notification-entry-expand:hover) {
    background: var(--js-fill-hover);
  }

  .notification-entry :global(.notification-entry-expand:hover),
  .notification-entry.is-expanded :global(.notification-entry-expand) {
    color: var(--js-fg);
  }

  .notification-entry-chevron {
    fill: currentColor;
    height: 16px;
    transition: transform var(--js-duration-fast) var(--js-ease-standard);
    width: 16px;
  }

  .notification-entry.is-expanded .notification-entry-chevron {
    transform: rotate(180deg);
  }

  .notification-entry-icon {
    border-radius: var(--js-radius-sm);
    height: 18px;
    object-fit: contain;
    width: 18px;
  }

  .notification-entry-icon-fallback {
    align-items: center;
    background: var(--js-fill-control);
    box-shadow: inset 0 0 0 1px var(--js-stroke-soft);
    color: var(--js-fg-strong);
    display: inline-flex;
    font: var(--js-type-caption);
    font-weight: var(--js-weight-bold);
    justify-content: center;
    line-height: 1;
  }

  .notification-entry-title {
    color: var(--js-fg);
    flex: 0 1 auto;
    font-weight: var(--js-weight-regular);
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .notification-entry[data-unread] .notification-entry-title {
    color: var(--js-fg-strong);
    font-weight: var(--js-weight-bold);
  }

  .notification-entry.is-expanded .notification-entry-title {
    flex: 1 1 auto;
    overflow-wrap: anywhere;
    white-space: normal;
  }

  .notification-entry-snippet {
    color: var(--js-fg-subtle);
    flex: 1 1 0;
    font: var(--js-type-caption);
    line-height: var(--js-leading-body);
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .notification-entry-time {
    color: var(--js-fg-muted);
    font: var(--js-type-caption);
    font-variant-numeric: tabular-nums;
    line-height: var(--js-leading-body);
    margin-inline-start: auto;
    white-space: nowrap;
  }

  .notification-entry-sr {
    clip-path: inset(50%);
    height: 1px;
    overflow: hidden;
    position: absolute;
    white-space: nowrap;
    width: 1px;
  }

  /* Hidden at rest, revealed on row hover or keyboard focus anywhere in the row; it centres on the collapsed line. */
  .notification-entry :global(.notification-entry-dismiss) {
    margin-top: calc(var(--js-space-1-5) + (var(--js-leading-body) - var(--js-control-sm)) / 2);
    opacity: 0;
    transition: opacity var(--js-duration-fast) var(--js-ease-standard);
  }

  .notification-entry:hover :global(.notification-entry-dismiss),
  .notification-entry:focus-within :global(.notification-entry-dismiss) {
    opacity: 1;
  }

  /* No hover on touch: keep the X visible so it can be found. */
  @media (hover: none) {
    .notification-entry :global(.notification-entry-dismiss) {
      opacity: 1;
    }
  }

  .notification-entry-body {
    color: var(--js-fg-muted);
    font: var(--js-type-body);
    grid-column: 1 / -1;
    margin: 0;
    overflow-wrap: anywhere;
    padding: 0 var(--js-space-2) var(--js-space-2) calc(var(--js-space-1-5) + 18px + var(--js-space-2));
    white-space: pre-line;
  }

  .notification-center-keys {
    align-items: center;
    border-top: 1px solid var(--js-stroke-soft);
    color: var(--js-fg-muted);
    display: flex;
    flex: 0 0 auto;
    flex-wrap: wrap;
    font: var(--js-type-caption);
    gap: var(--js-space-1);
    margin: 0;
    padding-top: var(--js-space-2);
  }

  .notification-center-keys kbd {
    border: 1px solid var(--js-stroke);
    border-bottom-width: 2px;
    border-radius: var(--js-radius-sm);
    color: var(--js-fg-muted);
    font: var(--js-type-caption);
    font-family: var(--js-font-mono);
    padding: 0 var(--js-space-1);
  }

  .notification-center :global(.notification-center-empty) {
    flex: 1 1 auto;
  }

  @media (prefers-reduced-motion: reduce) {
    .notification-entry,
    .notification-entry-chevron,
    .notification-entry :global(.notification-entry-dismiss) {
      transition: none;
    }
  }

  @media (forced-colors: active) {
    .notification-entry-open:focus-visible {
      outline: 2px solid Highlight;
    }

    .notification-entry :global(.notification-entry-dismiss) {
      opacity: 1;
    }

    .notification-entry :global(.notification-entry-expand[aria-expanded='true']) {
      border-color: ButtonText;
    }
  }
</style>
