<script lang="ts">
  import { onMount } from 'svelte';
  import { IPC_COMMANDS } from '../ipc/commands';
  import { EVENTS } from '../ipc/events';
  import { invoke } from '../ipc/invoke';
  import { listenHere, subscribeAll } from '../ipc/subscriptions';
  import { createLauncherPressGuard } from '../lib/launcherPress';
  import { stateFeed } from '../lib/stateFeed.svelte';
  import { badgeText, bellAriaLabel, parseNotificationCenterSnapshot } from '../features/notifications/notificationCenter';
  import StatusGlyph from './icons/StatusGlyph.svelte';
  import MeltActionButton from './melt/MeltActionButton.svelte';

  // PRD-32: the notification bell, a fixed chip immediately before the clock (never a reorderable control). It follows
  // the `notification-center` feed for the unread count and Do Not Disturb; the flyout itself marks entries read, so
  // opening never clears the badge here. Native owns the flyout: `notification-center:closed` collapses the button.
  const feed = stateFeed('notification-center');
  let open = $state(false);

  const snapshot = $derived(feed.error !== null || feed.status === 'error' ? null : parseNotificationCenterSnapshot(feed.value));
  const label = $derived(bellAriaLabel(snapshot));
  const badge = $derived(badgeText(snapshot?.unreadCount ?? 0));

  onMount(() => {
    const release = feed.start();
    const unsubscribe = subscribeAll([() => listenHere(EVENTS.notificationCenterClosed, () => { open = false; launcherPress.markClosed(); })]);
    return () => {
      release();
      unsubscribe();
    };
  });

  // A press on the open bell closes it at once and swallows the click, so the blur dismissal cannot turn it into a reopen.
  const launcherPress = createLauncherPressGuard({
    isOpen: () => open,
    close: () => {
      open = false;
      void invoke(IPC_COMMANDS.hideNotificationCenter).catch((error) => console.error('Failed to hide notifications', error));
    },
    now: () => performance.now()
  });

  async function toggle(event: MouseEvent) {
    if (launcherPress.consumeClick(event)) return;
    if (open) {
      open = false;
      await invoke(IPC_COMMANDS.hideNotificationCenter).catch((error) => console.error('Failed to hide notifications', error));
      return;
    }
    const target = event.currentTarget instanceof HTMLElement ? event.currentTarget : null;
    const rect = target?.getBoundingClientRect();
    open = true;
    try {
      await invoke(IPC_COMMANDS.showNotificationCenter, {
        request: { anchorLeft: rect?.left ?? 0, anchorWidth: rect?.width ?? 0, toggle: true }
      });
    } catch (error) {
      open = false;
      console.error('Failed to show notifications', error);
    }
  }
</script>

<MeltActionButton
  class={`top-bar-widget top-bar-widget-action top-bar-notification-bell${snapshot?.doNotDisturb ? ' is-dnd' : ''}`}
  ariaLabel={label}
  ariaHaspopup="dialog"
  ariaExpanded={open}
  ariaControls="notification-center"
  tooltip="Notifications"
  onPointerDown={launcherPress.pointerdown}
  onPointerUp={launcherPress.pointerup}
  onClick={(event) => void toggle(event)}
>
  <StatusGlyph name={snapshot?.doNotDisturb ? 'bell_off' : 'bell'} />
  <!-- Concept A1: a dot at rest that opens into the number on hover / keyboard focus (TopBar.css). The badge is an
       absolutely positioned overlay, so the chip never changes width; the count stays in the DOM for the reveal and the
       accessible name (bellAriaLabel) stays the single source of it. -->
  {#if badge}<span class="top-bar-notification-badge" data-notification-badge data-badge-state="dot" aria-hidden="true"
      ><span class="top-bar-notification-badge-count">{badge}</span></span
    >{/if}
</MeltActionButton>
