<script lang="ts">
  import { onMount, tick, untrack } from 'svelte';
  import { IPC_COMMANDS } from '../ipc/commands';
  import { EVENTS } from '../ipc/events';
  import { invoke } from '../ipc/invoke';
  import { listenHere, subscribeAll } from '../ipc/subscriptions';
  import { createLauncherPressGuard } from '../lib/launcherPress';
  import { getInitialShellPreferences } from '../lib/shellPreferences';
  import { stateFeed } from '../lib/stateFeed.svelte';
  import { createWheelStepper, ISLAND_TABS, stepTab, type IslandTab } from '../features/island/carousel';
  import {
    INITIAL_ALERT_TRACK,
    islandAlertText,
    islandAriaLabel,
    islandGlanceSay,
    islandGlanceText,
    islandPageAnnouncement,
    islandPillState,
    nextAlertTrack,
    parseIslandGlance,
    parseIslandMetrics,
    restingPage,
    takeoverActive,
    trackAlert,
    weatherReading,
    type IslandAlertTrack,
    type IslandGlanceContext
  } from '../features/island/island';
  import { followCenterTiers, type IslandTier } from '../features/island/islandCollision';
  import { pillSkyKey, pillWash } from '../features/island/pillWash';
  import { parseMediaSnapshot } from '../features/top-bar/media';
  import { followConfirmedPreferences } from '../features/top-bar/topBarWidgetPreferences';
  import WeatherGlyph from './island/WeatherGlyph.svelte';

  // The island pill, "Pager + Wash": one capsule centered in the bar (outside the reorderable controls and the flex-end
  // row) that shows one hub page at a time (Media, Weather, the panel's tabs) with page pips, over a tinted wash for the
  // page: the art duotone for media, the condition sky for weather, a dark red/amber wash during an alert takeover.
  // The capsule is a plain wrapper around the play/pause button (while a session exists, on every page) and the main
  // button, which pages with the arrow keys and the wheel (each user step writes the shared page through
  // `set_island_page`) and opens the `island-panel` window on the page shown. Prev/Next chevron buttons (mockup
  // direction D) flank the main button outside the minimal tier: siblings, never nested, each click one clamped user
  // step through `goTo` (aria-disabled at the ends, still nudging), never opening or closing the panel. They are
  // revealed on capsule hover/focus by opacity only; their width is always reserved so the cached tier widths never
  // depend on hover.
  // CPU/memory alerts are icons and words, never numbers (the numbers live in the panel rings). The `media`,
  // `system-status` and `island-glance` feeds are held only while the `mediaWidget` preference is on, decided from the
  // confirmed preference.
  const media = stateFeed('media');
  const system = stateFeed('system-status');
  const glanceFeed = stateFeed('island-glance');
  const PAGES = ISLAND_TABS;
  const locale = typeof navigator !== 'undefined' ? navigator.language : 'en-US';

  let enabled = $state(getInitialShellPreferences().mediaWidget);
  let ready = $state(false);
  let open = $state(false);
  let hovered = $state(false);
  /** Width tier from the collision helper; `crowded` hides the pill whole like the other chips on a narrow bar. */
  let tier = $state<IslandTier>('full');
  let crowded = $state(false);
  /** The page the pill shows when it differs from the shared one: a user step (optimistic) or the media lead. */
  let localPage = $state<IslandTab | null>(null);
  let announcement = $state('');
  let nudge = $state<'start' | 'end' | null>(null);
  let clock = $state(Date.now());
  let capsuleElement = $state<HTMLElement>();
  let playButton = $state<HTMLButtonElement>();
  let mainButton = $state<HTMLButtonElement>();

  // The content key is read later, inside the helper's measure (not while attaching), so it never re-runs the attach.
  const watchLayout = (element: HTMLElement) => followCenterTiers(element, (layout) => {
    tier = layout.tier;
    crowded = layout.crowded;
  }, { contentKey: () => [page, text.prefix, text.main, text.secondary, text.short, alert ?? '', takeover, pillState].join('|') });

  onMount(() => {
    const stopPreferences = followConfirmedPreferences((preferences) => {
      enabled = preferences.mediaWidget;
      ready = true;
      // The pill leaves with its expanded state; the panel closes on its own (focus loss).
      if (!enabled) open = false;
    }, 'Top bar island');
    const stopListening = subscribeAll([() => listenHere(EVENTS.islandPanelClosed, () => { open = false; launcherPress.markClosed(); })]);
    return () => {
      stopPreferences();
      stopListening();
      if (nudgeTimer) clearTimeout(nudgeTimer);
    };
  });

  $effect(() => {
    if (!ready || !enabled) return;
    return untrack(() => {
      const releaseMedia = media.start();
      const releaseSystem = system.start();
      const releaseGlance = glanceFeed.start();
      return () => {
        releaseMedia();
        releaseSystem();
        releaseGlance();
      };
    });
  });

  // ---------------------------------------------------------------------------------------------- feeds
  const mediaKnown = $derived(media.value !== undefined && media.error === null && media.status !== 'error');
  const session = $derived.by(() => {
    if (media.error !== null || media.status === 'error') return null;
    return parseMediaSnapshot(media.value)?.session ?? null;
  });
  const status = $derived.by(() => {
    if (system.error !== null || system.status === 'error') return null;
    return parseIslandMetrics(system.value);
  });
  const glance = $derived.by(() => {
    if (glanceFeed.error !== null || glanceFeed.status === 'error') return null;
    return parseIslandGlance(glanceFeed.value, locale);
  });
  const cpu = $derived(status?.cpuPercent ?? null);
  const memory = $derived(status?.memoryPercent ?? null);
  const pillState = $derived(islandPillState(session));
  const idle = $derived(pillState === 'idle');

  // ---------------------------------------------------------------------------------------------- alert + takeover
  // Hysteresis needs the previous track: the derived folds each new reading into it (pure reducer, plain memo).
  let lastTrack: IslandAlertTrack = INITIAL_ALERT_TRACK;
  const track = $derived.by(() => (lastTrack = nextAlertTrack(lastTrack, cpu, memory, Date.now())));
  const alert = $derived(trackAlert(track));
  const takeover = $derived(takeoverActive(track, clock));

  // Re-read the clock when the takeover ends so it settles to the glance (the alert icon stays).
  $effect(() => {
    const until = track.takeoverUntilMs;
    if (until === null) return;
    const wait = until - Date.now();
    if (wait <= 0) {
      if (clock < until) clock = Date.now();
      return;
    }
    const timer = setTimeout(() => { clock = Date.now(); }, wait + 16);
    return () => clearTimeout(timer);
  });

  // ---------------------------------------------------------------------------------------------- pages
  // The last valid shared page (a malformed frame keeps it), default Media until Rust says otherwise.
  let lastShared: IslandTab = 'media';
  const shared = $derived.by(() => {
    const page = glance?.page;
    if (page) lastShared = page;
    return lastShared;
  });
  const page = $derived(localPage ?? restingPage(shared, idle));
  const pageIndex = $derived(PAGES.indexOf(page));

  // User writes not yet confirmed by an `island-glance` frame, oldest first. The hub may coalesce frames (latest snapshot
  // only) and Rust skips a write that changes nothing, so an entry can wait forever: entries expire after
  // PENDING_WRITE_MS and are settled on every frame, not only when the shared page changes.
  const PENDING_WRITE_MS = 1500;
  let pendingPages: Array<{ page: IslandTab; at: number }> = [];

  // Per frame: a frame on a pending write confirms it and every older one (quick media -> weather -> media keeps the
  // local page through the intermediate echo, no flicker back). A frame that moves the shared page to anything else is a
  // foreign change (panel paging, another surface) and wins over the local page. Frames that leave the page alone
  // (a new temperature) never touch the local page (the lead rule's pin stays).
  let lastFrameShared: IslandTab | null = null;
  $effect.pre(() => {
    if (!glance) return;
    untrack(() => {
      const next = shared;
      const changed = next !== lastFrameShared;
      lastFrameShared = next;
      const now = Date.now();
      pendingPages = pendingPages.filter((entry) => now - entry.at < PENDING_WRITE_MS);
      let echoed = -1;
      for (let index = pendingPages.length - 1; index >= 0; index -= 1) {
        if (pendingPages[index].page === next) { echoed = index; break; }
      }
      if (echoed >= 0) {
        pendingPages = pendingPages.slice(echoed + 1);
        return;
      }
      if (!changed) return;
      pendingPages = [];
      if (localPage !== null && localPage !== next) localPage = null;
    });
  });

  // Lead rule: when media starts from idle the pill moves to Media once, unless the user is on it (hover, focus) or the
  // panel is open; then it stays where it is. Going idle drops a local Media so the idle fall-through applies.
  let lastIdle: boolean | null = null;
  $effect.pre(() => {
    const nowIdle = idle;
    const known = mediaKnown;
    untrack(() => {
      if (!known) {
        lastIdle = null;
        return;
      }
      const was = lastIdle;
      lastIdle = nowIdle;
      if (was === null || was === nowIdle) return;
      if (was && !nowIdle) {
        const engaged = hovered || open || hasFocus();
        localPage = engaged ? (localPage ?? restingPage(shared, true)) : 'media';
      } else if (localPage === 'media') {
        localPage = null;
      }
    });
  });

  const hasFocus = () => !!capsuleElement && typeof document !== 'undefined' && capsuleElement.contains(document.activeElement);

  // ---------------------------------------------------------------------------------------------- glance + wash
  const glanceCtx = $derived<IslandGlanceContext>({
    session,
    hasCity: glance?.hasCity ?? false,
    weather: glance?.weather ?? null,
    news: glance?.news ?? null,
    units: glance?.units ?? 'metric'
  });
  const reading = $derived(weatherReading(glanceCtx.weather));
  const say = $derived(islandGlanceSay(page, glanceCtx));
  const text = $derived(islandGlanceText(page, glanceCtx));
  const label = $derived(islandAriaLabel({ page, pages: PAGES, say, alert }));
  const skyGlyph = $derived(reading ? pillSkyKey(reading.weatherCode, reading.isDay) : 'weather');

  const washCtx = $derived({ session, weather: reading, takeover: null });
  const washes = $derived({
    media: pillWash('media', washCtx),
    weather: pillWash('weather', washCtx),
    news: pillWash('news', washCtx),
    takeover: pillWash(page, { ...washCtx, takeover: alert ?? 'cpu' })
  });
  const WASH_KEYS = ['media', 'weather', 'news', 'takeover'] as const;
  const activeWash = $derived<(typeof WASH_KEYS)[number]>(takeover && alert ? 'takeover' : page);
  const accent = $derived(washes[activeWash].accent);

  // ---------------------------------------------------------------------------------------------- user paging
  let nudgeTimer: ReturnType<typeof setTimeout> | null = null;
  function bump(edge: 'start' | 'end') {
    if (nudgeTimer) clearTimeout(nudgeTimer);
    nudge = edge;
    nudgeTimer = setTimeout(() => { nudge = null; nudgeTimer = null; }, 220);
  }

  /** One user page step. A clamp at either end only nudges; no write, no announcement. */
  function goTo(target: IslandTab) {
    if (target === page) {
      bump(pageIndex === 0 ? 'start' : 'end');
      return;
    }
    localPage = target;
    pendingPages = [...pendingPages, { page: target, at: Date.now() }];
    announcement = islandPageAnnouncement(target, PAGES, islandGlanceSay(target, glanceCtx));
    void invoke(IPC_COMMANDS.setIslandPage, { page: target }).catch((error) => {
      console.error('Failed to set the island page', error);
      // The write never reached Rust: forget it, and fall back to the shared page unless the user has moved on since,
      // so the pill and the panel do not disagree.
      const index = pendingPages.findIndex((entry) => entry.page === target);
      if (index >= 0) pendingPages = [...pendingPages.slice(0, index), ...pendingPages.slice(index + 1)];
      if (localPage === target && pendingPages.length === 0) localPage = null;
    });
  }

  function keydown(event: KeyboardEvent) {
    if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
    let target: IslandTab | null = null;
    if (event.key === 'ArrowRight' || event.key === 'ArrowDown') target = stepTab(PAGES, page, 1);
    else if (event.key === 'ArrowLeft' || event.key === 'ArrowUp') target = stepTab(PAGES, page, -1);
    else if (event.key === 'Home') target = PAGES[0];
    else if (event.key === 'End') target = PAGES[PAGES.length - 1];
    if (target === null) return;
    event.preventDefault();
    if (target === page && (event.key === 'Home' || event.key === 'End')) return;
    goTo(target);
  }

  const wheelStep = createWheelStepper(250);
  // Non-passive so the page step can keep the wheel from scrolling anything behind the bar.
  const watchWheel = (element: HTMLElement) => {
    const onWheel = (event: WheelEvent) => {
      const delta = Math.abs(event.deltaY) >= Math.abs(event.deltaX) ? event.deltaY : event.deltaX;
      if (!Number.isFinite(delta) || delta === 0) return;
      event.preventDefault();
      const direction = wheelStep(delta, performance.now());
      if (direction === 0) return;
      goTo(stepTab(PAGES, page, direction));
    };
    element.addEventListener('wheel', onWheel, { passive: false });
    return () => element.removeEventListener('wheel', onWheel);
  };

  // ---------------------------------------------------------------------------------------------- panel + media
  // A press on the open pill closes it at once and swallows the click, so the blur dismissal cannot turn it into a reopen.
  const launcherPress = createLauncherPressGuard({
    isOpen: () => open,
    close: () => {
      open = false;
      void invoke(IPC_COMMANDS.hideIslandPanel).catch((error) => console.error('Failed to hide the island panel', error));
    },
    now: () => performance.now()
  });

  async function toggle(event: MouseEvent) {
    if (launcherPress.consumeClick(event)) return;
    if (open) {
      open = false;
      await invoke(IPC_COMMANDS.hideIslandPanel).catch((error) => console.error('Failed to hide the island panel', error));
      return;
    }
    // The panel centres under the whole capsule (play button included), not only the main button. During a takeover
    // it opens on Media, where the CPU/memory rings live.
    const rect = (capsuleElement ?? (event.currentTarget as HTMLElement)).getBoundingClientRect();
    const tab: IslandTab = takeover ? 'media' : page;
    open = true;
    try {
      await invoke(IPC_COMMANDS.showIslandPanel, { request: { anchorLeft: rect.left, anchorWidth: rect.width, toggle: true, tab } });
    } catch (error) {
      open = false;
      console.error('Failed to show the island panel', error);
    }
  }

  // The play button leaves when the session goes idle; if it held focus, hand focus to the main button instead of
  // dropping it to the document. Runs before the DOM update, while the play button is still focused.
  $effect.pre(() => {
    if (pillState !== 'idle') return;
    untrack(() => {
      if (!playButton || document.activeElement !== playButton) return;
      void tick().then(() => mainButton?.focus());
    });
  });

  function playPause() {
    if (!session?.canPlayPause) return;
    void invoke(IPC_COMMANDS.mediaControl, { action: 'playPause' }).catch((error) => console.error('Island play/pause failed', error));
  }

  // Arrow presses keep focus where it is (no lingering :focus-within reveal after the pointer leaves, no stolen focus
  // from the main button) and a middle press never autoscrolls; keyboard focus and activation stay native.
  function arrowMousedown(event: MouseEvent) {
    if (event.button === 0 || event.button === 1) event.preventDefault();
  }

  function middleClick(event: MouseEvent) {
    if (event.button !== 1) return;
    event.preventDefault();
    playPause();
  }
</script>

{#snippet alertIcons()}
  {#if alert === 'cpu' || alert === 'both'}
    <svg class="top-bar-island-alert-icon" data-kind="cpu" viewBox="0 0 12 12" width="12" height="12" aria-hidden="true" focusable="false">
      <g fill="none" stroke="currentColor" stroke-width="1"><rect x="3.5" y="3.5" width="5" height="5" rx="1" /><path d="M4.5 1v2.5M7.5 1v2.5M4.5 8.5V11M7.5 8.5V11M1 4.5h2.5M1 7.5h2.5M8.5 4.5H11M8.5 7.5H11" /></g>
      <rect x="5" y="5" width="2" height="2" fill="currentColor" />
    </svg>
  {/if}
  {#if alert === 'memory' || alert === 'both'}
    <svg class="top-bar-island-alert-icon" data-kind="memory" viewBox="0 0 12 12" width="12" height="12" aria-hidden="true" focusable="false">
      <rect x="0.5" y="2.5" width="11" height="6" rx="1" fill="none" stroke="currentColor" stroke-width="1" />
      <rect x="2" y="4" width="2" height="3" fill="currentColor" /><rect x="5" y="4" width="2" height="3" fill="currentColor" /><rect x="8" y="4" width="2" height="3" fill="currentColor" />
      <path d="M2.5 8.5v2M4.5 8.5v2M7.5 8.5v2M9.5 8.5v2" stroke="currentColor" stroke-width="1" />
    </svg>
  {/if}
{/snippet}

{#snippet arrow(dir: 'prev' | 'next')}
  {@const atEnd = dir === 'prev' ? pageIndex <= 0 : pageIndex >= PAGES.length - 1}
  <button
    type="button"
    class="top-bar-island-arrow"
    data-dir={dir}
    aria-label={dir === 'prev' ? 'Previous island page' : 'Next island page'}
    aria-disabled={atEnd ? 'true' : undefined}
    onclick={() => goTo(stepTab(PAGES, page, dir === 'prev' ? -1 : 1))}
    onmousedown={arrowMousedown}
  >
    <svg viewBox="0 0 8 8" width="8" height="8" aria-hidden="true" focusable="false">
      <path d={dir === 'prev' ? 'M5 1.5 2.5 4 5 6.5' : 'M3 1.5 5.5 4 3 6.5'} fill="none" stroke="currentColor" />
    </svg>
  </button>
{/snippet}

{#if ready && enabled}
  <!-- Hover only pauses the media lead (a passive signal); the controls are the two buttons inside. -->
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div
    class="top-bar-island-capsule"
    bind:this={capsuleElement}
    data-page={page}
    data-tier={tier}
    data-takeover={(takeover && alert) ? '' : undefined}
    data-alert={alert ?? undefined}
    data-crowded={crowded || undefined}
    style:--island-wash-accent={accent}
    onpointerenter={() => { hovered = true; }}
    onpointerleave={() => { hovered = false; }}
    onmouseenter={() => { hovered = true; }}
    onmouseleave={() => { hovered = false; }}
    {@attach watchLayout}
    {@attach watchWheel}
  >
    <span class="top-bar-island-washes" aria-hidden="true">
      {#each WASH_KEYS as key (key)}
        <i
          class="top-bar-island-wash"
          data-on={key === activeWash || undefined}
          style:--island-wash-hi={washes[key].hi}
          style:--island-wash-lo={washes[key].lo}
        ></i>
      {/each}
    </span>
    {#if pillState !== 'idle'}
      <button
        type="button"
        class="top-bar-island-play"
        bind:this={playButton}
        aria-label={pillState === 'playing' ? 'Pause' : 'Play'}
        disabled={!session?.canPlayPause}
        onclick={playPause}
      >
        <svg viewBox="0 0 12 12" aria-hidden="true" focusable="false">
          {#if pillState === 'playing'}
            <rect x="2.5" y="2" width="2.5" height="8" rx="0.75" />
            <rect x="7" y="2" width="2.5" height="8" rx="0.75" />
          {:else}
            <path d="M3.5 2.2v7.6a.6.6 0 0 0 .9.5l6-3.8a.6.6 0 0 0 0-1L4.4 1.7a.6.6 0 0 0-.9.5Z" />
          {/if}
        </svg>
      </button>
    {/if}
    {#if tier !== 'minimal'}{@render arrow('prev')}{/if}
    <button
      type="button"
      class="top-bar-island"
      bind:this={mainButton}
      data-state={pillState}
      data-alert={alert ?? undefined}
      data-crowded={crowded || undefined}
      data-nudge={nudge ?? undefined}
      aria-haspopup="dialog"
      aria-controls="island-panel"
      aria-expanded={open}
      aria-keyshortcuts="ArrowLeft ArrowRight Home End"
      aria-label={label}
      onpointerdown={launcherPress.pointerdown}
      onpointerup={launcherPress.pointerup}
      onclick={(event) => void toggle(event)}
      onauxclick={middleClick}
      onmousedown={(event) => { if (event.button === 1) event.preventDefault(); }}
      onkeydown={keydown}
    >
      {#if takeover && alert}
        <span class="top-bar-island-glance-row">
          {@render alertIcons()}
          {#if tier !== 'minimal'}<span class="top-bar-island-takeover">{islandAlertText(alert)}</span>{/if}
        </span>
      {:else}
        {#key page}
          <span class="top-bar-island-glance-row" data-page={page}>
            <span class="top-bar-island-glyph" aria-hidden="true">
              <WeatherGlyph name={page === 'media' ? 'media' : page === 'news' ? 'news' : skyGlyph} size={12} />
            </span>
            {#if tier === 'full'}
              <span class="top-bar-island-glance">
                {#if text.prefix}<span class="top-bar-island-glance-quiet">{`${text.prefix} · `}</span>{/if}{#if text.main}<span class="top-bar-island-glance-main">{text.main}</span>{/if}{#if text.secondary}<span class="top-bar-island-glance-quiet">{(text.main ? (page === 'media' ? ' · ' : ' ') : '') + text.secondary}</span>{/if}
              </span>
            {:else if tier === 'compact' && text.short}
              <span class="top-bar-island-glance top-bar-island-glance--short">{text.short}</span>
            {/if}
          </span>
        {/key}
        {@render alertIcons()}
      {/if}
      {#if tier !== 'minimal'}
        <span class="top-bar-island-pips" aria-hidden="true">
          {#each PAGES as entry (entry)}
            <i data-active={entry === page || undefined} data-empty={(entry === 'media' && idle && entry !== page) || undefined}></i>
          {/each}
        </span>
      {/if}
    </button>
    {#if tier !== 'minimal'}{@render arrow('next')}{/if}
    <span class="top-bar-island-live" aria-live="polite">{announcement}</span>
  </div>
{/if}

<style>
  /* Island pill, "Pager + Wash": one near-black capsule absolutely centered in the bar, outside the flex-end row, so the
     controls and the clock never move for it. The capsule owns the position, the wash, the glow and the crowding; the
     wash layers (a hi -> lo tint per page and one for the alert takeover) crossfade by opacity underneath the play
     button and the main button. The wash colours are fixed and dark in every theme (see pillWash.ts), so the glance text
     is a fixed near-white. Hard maximum width 12rem in every state; the glance text truncates. */
  .top-bar-island-capsule {
    --island-glow: transparent;
    --island-glance-text: #f4f7ff;
    --island-glance-quiet: #c8d0e4;
    align-items: center;
    background: color-mix(in oklch, var(--js-color-surface-sunken) 25%, black);
    border: 1px solid var(--js-stroke-soft);
    border-radius: var(--js-radius-full);
    box-shadow: 0 0 0 1px var(--island-glow), 0 0 var(--js-space-2) var(--island-glow);
    box-sizing: border-box;
    color: var(--island-glance-text);
    display: inline-flex;
    font-size: var(--js-text-caption);
    font-weight: 500;
    gap: var(--js-space-0-5);
    height: min(1.4rem, calc(100% - var(--js-space-1)));
    justify-content: center;
    left: 50%;
    line-height: 1;
    max-width: 12rem;
    min-height: 1.25rem;
    min-width: 2.75rem;
    padding: 0 var(--js-space-0-5);
    position: absolute;
    top: 50%;
    transform: translate(-50%, -50%);
    transition: border-color var(--js-duration-fast) var(--js-ease-standard), box-shadow var(--js-duration-normal) var(--js-ease-standard);
    white-space: nowrap;
    z-index: 1;
  }

  .top-bar-island-washes {
    border-radius: inherit;
    inset: 0;
    overflow: hidden;
    pointer-events: none;
    position: absolute;
  }

  .top-bar-island-washes::after {
    border-radius: inherit;
    box-shadow: var(--js-inset-highlight);
    content: '';
    inset: 0;
    position: absolute;
  }

  /* No CSS gradients in the UI (frontendUiPolicy): like the panel's sky, the wash is solid fills shaped by blur only, a
     `lo` base with a blurred `hi` glow on the leading side, so every pixel is a blend of the two stops. */
  .top-bar-island-wash {
    background: var(--island-wash-lo);
    inset: 0;
    opacity: 0;
    overflow: hidden;
    position: absolute;
    transition: opacity var(--js-duration-slow) var(--js-ease-standard);
  }

  .top-bar-island-wash::before {
    background: var(--island-wash-hi);
    border-radius: var(--js-radius-full);
    content: '';
    filter: blur(var(--js-space-3));
    inset: calc(var(--js-space-2) * -1) 30% calc(var(--js-space-2) * -1) calc(var(--js-space-4) * -1);
    position: absolute;
    /* The layer's opacity crossfades; its stops swap instantly (a global pseudo-element transition must not apply). */
    transition: none;
  }

  .top-bar-island-wash[data-on] {
    opacity: 1;
  }

  .top-bar-island-capsule:hover,
  .top-bar-island-capsule:has(.top-bar-island[aria-expanded='true']) {
    border-color: var(--js-stroke-accent);
  }

  .top-bar-island-capsule:is([data-alert='cpu'], [data-alert='both']) {
    --island-glow: color-mix(in srgb, var(--js-status-error) 60%, transparent);
    border-color: var(--island-glow);
  }

  .top-bar-island-capsule[data-alert='memory'] {
    --island-glow: color-mix(in srgb, var(--js-status-warning) 55%, transparent);
    border-color: var(--island-glow);
  }

  .top-bar-island-play,
  .top-bar-island {
    align-items: center;
    background: transparent;
    border: 0;
    border-radius: var(--js-radius-full);
    color: inherit;
    cursor: pointer;
    display: inline-flex;
    flex: 0 0 auto;
    font: inherit;
    justify-content: center;
    margin: 0;
    padding: 0;
    position: relative;
    transition: background-color var(--js-duration-fast) var(--js-ease-standard), box-shadow var(--js-duration-fast) var(--js-ease-standard);
  }

  .top-bar-island-play:focus-visible,
  .top-bar-island:focus-visible {
    box-shadow: var(--js-focus-ring);
    outline: none;
  }

  /* Round hit target at the leading end of the capsule on every page; the glyph takes the active wash's accent. */
  .top-bar-island-play {
    color: var(--island-wash-accent, var(--js-topbar-island-accent));
    height: 1.1rem;
    width: 1.1rem;
  }

  .top-bar-island-play svg {
    fill: currentColor;
    height: 0.7rem;
    width: 0.7rem;
  }

  .top-bar-island-play:hover:not(:disabled) {
    background: rgb(255 255 255 / 0.12);
  }

  .top-bar-island-play:active:not(:disabled) svg {
    transform: scale(0.88);
  }

  .top-bar-island-play:disabled {
    cursor: default;
    opacity: 0.4;
  }

  /* Prev/Next chevrons (mockup direction D): an 8px stroked chevron in a narrow round hit target either side of the main
     button. Revealed on capsule hover or focus-within by opacity only; the box is always laid out (never display,
     visibility or width toggles) so the capsule width, and so the cached tier widths, are the same hovered or not. */
  .top-bar-island-arrow {
    align-items: center;
    background: transparent;
    border: 0;
    border-radius: var(--js-radius-full);
    color: var(--island-glance-quiet);
    cursor: pointer;
    display: inline-flex;
    flex: 0 0 auto;
    height: 1.1rem;
    justify-content: center;
    margin: 0;
    opacity: 0;
    padding: 0;
    position: relative;
    transition-property: opacity;
    transition-duration: var(--js-duration-fast);
    transition-timing-function: var(--js-ease-standard);
    width: 0.75rem;
  }

  .top-bar-island-arrow svg {
    display: block;
    flex: 0 0 auto;
    height: 8px;
    stroke-linecap: round;
    stroke-linejoin: round;
    stroke-width: 1.6;
    width: 8px;
  }

  .top-bar-island-capsule:hover .top-bar-island-arrow,
  .top-bar-island-capsule:focus-within .top-bar-island-arrow {
    opacity: 1;
  }

  /* Keyboard focus shows the pair at once (the focus ring must not fade in); leaving still fades. */
  .top-bar-island-capsule:focus-within .top-bar-island-arrow {
    transition-duration: 0s;
  }

  .top-bar-island-arrow:hover:not([aria-disabled='true']) {
    color: var(--island-glance-text);
  }

  .top-bar-island-arrow:focus-visible {
    box-shadow: var(--js-focus-ring);
    outline: none;
  }

  /* At an end the chevron dims but the button stays enabled: a press only nudges the main button. */
  .top-bar-island-arrow[aria-disabled='true'] {
    cursor: default;
  }

  .top-bar-island-arrow[aria-disabled='true'] svg {
    opacity: 0.35;
  }

  .top-bar-island {
    flex: 1 1 auto;
    gap: var(--js-space-1-5);
    height: 1.1rem;
    min-width: 0;
    overflow: hidden;
    padding: 0 var(--js-space-1-5);
  }

  .top-bar-island-glance-row {
    align-items: center;
    display: inline-flex;
    flex: 0 1 auto;
    gap: var(--js-space-1);
    min-width: 0;
    animation: island-glance-in var(--js-duration-normal) var(--js-ease-standard);
  }

  @keyframes island-glance-in {
    from { opacity: 0; transform: translateY(3px); }
    to { opacity: 1; transform: none; }
  }

  .top-bar-island-glyph {
    color: var(--island-glance-text);
    display: inline-flex;
    flex: 0 0 auto;
  }

  .top-bar-island[data-state='paused'] .top-bar-island-glyph {
    opacity: 0.7;
  }

  .top-bar-island-glance {
    max-width: 6.25rem;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  /* Alert icons borrow width from the glance text so the capsule never passes its hard maximum. */
  .top-bar-island-capsule:is([data-alert='cpu'], [data-alert='memory']) .top-bar-island-glance {
    max-width: 5rem;
  }

  .top-bar-island-capsule[data-alert='both'] .top-bar-island-glance {
    max-width: 4rem;
  }

  .top-bar-island-glance--short {
    font-variant-numeric: tabular-nums;
  }

  .top-bar-island-glance-quiet {
    color: var(--island-glance-quiet);
  }

  .top-bar-island-takeover {
    color: #fff;
    font-weight: 600;
  }

  .top-bar-island-alert-icon {
    display: block;
    flex: 0 0 auto;
    height: 12px;
    width: 12px;
  }

  .top-bar-island-alert-icon[data-kind='cpu'] {
    color: var(--js-status-error);
  }

  .top-bar-island-alert-icon[data-kind='memory'] {
    color: var(--js-status-warning);
  }

  .top-bar-island-alert-icon + .top-bar-island-alert-icon {
    margin-left: calc(var(--js-space-0-5) - var(--js-space-1-5));
  }

  .top-bar-island-glance-row .top-bar-island-alert-icon + .top-bar-island-alert-icon {
    margin-left: calc(var(--js-space-0-5) - var(--js-space-1));
  }

  /* Display-only page pips: the active page is wider, an empty page is a hollow ring. */
  .top-bar-island-pips {
    align-items: center;
    display: inline-flex;
    flex: 0 0 auto;
    gap: 3px;
  }

  .top-bar-island-pips i {
    background: rgb(244 247 255 / 0.38);
    border-radius: var(--js-radius-full);
    display: block;
    height: 4px;
    transition: width var(--js-duration-normal) var(--js-ease-spring-settle), background-color var(--js-duration-fast) var(--js-ease-standard);
    width: 4px;
  }

  .top-bar-island-pips i[data-active] {
    background: var(--island-glance-text);
    width: 10px;
  }

  .top-bar-island-pips i[data-empty] {
    background: transparent;
    box-shadow: inset 0 0 0 1px rgb(244 247 255 / 0.45);
  }

  .top-bar-island-capsule:hover .top-bar-island-pips i:not([data-active], [data-empty]) {
    background: rgb(244 247 255 / 0.6);
  }

  /* A step past either end nudges the main button 2px toward that end. */
  .top-bar-island[data-nudge='start'] { --island-nudge: -2px; animation: island-nudge var(--js-duration-slow) var(--js-ease-standard); }
  .top-bar-island[data-nudge='end'] { --island-nudge: 2px; animation: island-nudge var(--js-duration-slow) var(--js-ease-standard); }

  @keyframes island-nudge {
    0%, 100% { transform: none; }
    40% { transform: translateX(var(--island-nudge)); }
  }

  .top-bar-island-live {
    block-size: 1px;
    clip-path: inset(50%);
    inline-size: 1px;
    overflow: hidden;
    position: absolute;
    white-space: nowrap;
  }

  /* Hidden, not removed: the box keeps its place so the collision check can tell when the bar has room again. */
  .top-bar-island-capsule[data-crowded] {
    visibility: hidden;
  }

  /* Same breakpoint as the widget groups: on a narrow bar the pin rail and controls need the middle. */
  @media (max-width: 600px) {
    /* The main button is hidden too, not only its wrapper, so its own computed style says it is gone. */
    .top-bar-island-capsule,
    .top-bar-island { display: none; }
  }

  @media (prefers-reduced-motion: reduce) {
    .top-bar-island-capsule,
    .top-bar-island-capsule :global(*),
    .top-bar-island-pips i,
    .top-bar-island-arrow,
    .top-bar-island-wash,
    .top-bar-island[data-nudge] {
      animation: none;
      transition: none;
    }

    .top-bar-island-play:active:not(:disabled) svg {
      transform: none;
    }
  }

  @media (forced-colors: active) {
    .top-bar-island-capsule {
      background: ButtonFace;
      border-color: ButtonText;
      box-shadow: none;
      color: ButtonText;
    }

    .top-bar-island-washes,
    .top-bar-island-wash {
      display: none;
    }

    .top-bar-island-capsule[data-alert] {
      border-color: Mark;
      outline: 2px solid Mark;
    }

    .top-bar-island-play,
    .top-bar-island,
    .top-bar-island-glyph,
    .top-bar-island-glance-quiet,
    .top-bar-island-takeover,
    .top-bar-island-alert-icon[data-kind] {
      background: transparent;
      color: ButtonText;
    }

    .top-bar-island-arrow {
      background: transparent;
      color: ButtonText;
    }

    .top-bar-island-arrow[aria-disabled='true'] svg {
      color: GrayText;
      opacity: 1;
    }

    .top-bar-island-play:focus-visible,
    .top-bar-island-arrow:focus-visible,
    .top-bar-island:focus-visible {
      box-shadow: none;
      outline: 2px solid Highlight;
      outline-offset: 1px;
    }

    .top-bar-island-play:disabled {
      color: GrayText;
    }

    .top-bar-island-pips i {
      background: GrayText;
    }

    .top-bar-island-pips i[data-active] {
      background: ButtonText;
    }

    .top-bar-island-pips i[data-empty] {
      background: transparent;
      box-shadow: inset 0 0 0 1px GrayText;
    }
  }
</style>
