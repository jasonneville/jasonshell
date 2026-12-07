<script lang="ts">
  import { onMount, untrack } from 'svelte';
  import { Tooltip } from 'melt/builders';
  import {
    batteryAriaLabel,
    batteryLevel,
    batteryText,
    diskAriaLabel,
    diskText,
    networkAriaLabel,
    networkCardModel,
    type Battery,
    type NetworkCardModel,
    type BatteryLevel,
    type Network
  } from '../features/top-bar/systemStatus';
  import {
    NetworkCardHover,
    NetworkDetailsController,
    StatusWidgetsController,
    type NetworkCardRequest
  } from '../features/top-bar/topBarStatusWidgets.svelte';
  import { EVENTS } from '../ipc/events';
  import { listenHere, subscribeAll } from '../ipc/subscriptions';
  import StatusGlyph, { type StatusGlyphName } from './icons/StatusGlyph.svelte';
  import MeltActionButton from './melt/MeltActionButton.svelte';

  // PRD-34: battery, network and disk between the reorderable controls and the clock. A fixed group (never part of
  // the control order). Battery and network are read-only readouts; disk opens the Process Manager under the widget.
  // A widget whose value is null (desktop battery, unreadable disk) is simply absent. CPU and memory moved into the
  // island pill and its panel: their saved flags still parse but no longer render a chip.
  // Opens the Process Manager through the top bar's one launcher path (PanelsController).
  let { onOpenProcessManager }: { onOpenProcessManager: (target: EventTarget | null) => unknown } = $props();
  const controller = new StatusWidgetsController();

  onMount(() => controller.followPreferences());
  // Hold the feed only while a widget is on; the cleanup releases it on the last disable and on unmount.
  $effect(() => {
    if (!controller.anyEnabled) return;
    return untrack(() => controller.retain());
  });

  const widgets = $derived(controller.widgets);
  const status = $derived(controller.status);
  const battery = $derived(widgets.battery ? status?.battery ?? null : null);
  const network = $derived(widgets.network ? status?.network ?? null : null);
  const disk = $derived(widgets.disk ? status?.disk ?? null : null);
  const visible = $derived(battery !== null || network !== null || disk !== null);

  const BATTERY_ICONS: Record<BatteryLevel, StatusGlyphName> = {
    critical: 'battery_000',
    low: 'battery_020',
    medium: 'battery_050',
    high: 'battery_075',
    full: 'battery_100'
  };
  const batteryIcon = (value: Battery): StatusGlyphName => (value.charging ? 'battery_charging' : BATTERY_ICONS[batteryLevel(value)]);

  function networkIcon(value: Network): StatusGlyphName {
    if (value.state !== 'connected') return 'wifi_off';
    if (value.kind === 'wifi') return 'wifi';
    if (value.kind === 'cellular') return 'signal_cellular';
    return 'lan';
  }

  // Read-only readouts get the same hover tooltip as the bar buttons. The label already names the element, so the
  // tooltip is not wired as its description (it would be read twice).
  const tooltipOptions = { closeOnPointerDown: true, openDelay: 500, closeDelay: 40, floatingConfig: { computePosition: { placement: 'bottom' as const } } };
  const batteryTip = new Tooltip(tooltipOptions);
  const readout = (tip: Tooltip) => ({ ...tip.trigger, 'aria-describedby': undefined });

  // Network hover card ("Spec sheet"): a hoverable, non-activating native window (`network-card`) the bar drives; the bar keeps
  // the data (details reads, observed transitions, the finished card model) and the hover/focus timing.
  const netDetails = new NetworkDetailsController();
  const networkKey = $derived(network === null ? null : `${network.state}:${network.kind}`);
  // One read per feed {state, kind} change (and on mount); CPU/RAM/battery-only frames keep the same key.
  $effect(() => {
    if (networkKey === null) return;
    untrack(() => netDetails.networkChanged(network!));
  });
  const card = $derived(network === null ? null : networkCardModel(network, netDetails.details, netDetails.observed));

  let networkReadout = $state<HTMLElement | null>(null);
  function cardRequest(): NetworkCardRequest | null {
    if (card === null || networkReadout === null) return null;
    const rect = networkReadout.getBoundingClientRect();
    return { anchorLeft: rect.left, anchorWidth: rect.width, card: $state.snapshot(card) as NetworkCardModel };
  }
  const cardHover = new NetworkCardHover(cardRequest);
  // Refresh details only while the card is shown, and re-send the card whenever its model changes while shown.
  $effect(() => {
    if (cardHover.state !== 'open') return;
    return untrack(() => netDetails.refreshWhileOpen());
  });
  $effect(() => {
    if (cardHover.state !== 'open' || card === null) return;
    untrack(() => cardHover.sync());
  });
  // The widget switched off, or the feed failed: the readout is gone, so is the card.
  $effect(() => {
    if (network === null) untrack(() => cardHover.hide());
  });
  onMount(() => {
    const unsubscribe = subscribeAll([
      () => listenHere(EVENTS.networkCardClosed, () => cardHover.closedByRust()),
      () =>
        listenHere<unknown>(EVENTS.networkCardHover, (event) => {
          const payload = event.payload;
          const state = typeof payload === 'object' && payload !== null ? (payload as { state?: unknown }).state : undefined;
          if (state === 'enter' || state === 'leave') cardHover.cardHover(state);
        })
    ]);
    return () => {
      unsubscribe();
      cardHover.hide();
    };
  });

  const uid = $props.id();
  const networkDescriptionId = `${uid}-network-card-text`;
  const hasRows = $derived(card !== null && card.rows.length > 0);
  const onNetworkPointerEnter = (event: PointerEvent) => {
    if (event.pointerType !== 'touch') cardHover.enter();
  };
  const onNetworkPointerLeave = (event: PointerEvent) => {
    if (event.pointerType !== 'touch') cardHover.leave();
  };
  const onNetworkKeydown = (event: KeyboardEvent) => {
    if (event.key !== 'Escape' || cardHover.state === 'closed') return;
    event.preventDefault();
    cardHover.hide();
  };

  const showProcessManager = (event: MouseEvent) => void onOpenProcessManager(event.currentTarget);
</script>

<svelte:window onblur={() => cardHover.hide()} />

{#if visible}
  <div class="top-bar-widget-group top-bar-status" role="group" aria-label="System status">
    {#if disk !== null}
      <MeltActionButton class="top-bar-widget top-bar-widget-action top-bar-widget-disk" ariaLabel={diskAriaLabel(disk)} ariaHaspopup="dialog" tooltip="Process Manager" onClick={showProcessManager}>
        <span class="top-bar-widget-text">{diskText(disk)}</span>
      </MeltActionButton>
    {/if}
    {#if network !== null}
      <!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
      <span
        bind:this={networkReadout}
        class={['top-bar-widget', 'top-bar-widget-readout', 'top-bar-widget-network', network.state !== 'connected' && 'is-offline']}
        role="img"
        tabindex="0"
        aria-label={networkAriaLabel(network)}
        aria-describedby={hasRows ? networkDescriptionId : undefined}
        onpointerenter={onNetworkPointerEnter}
        onpointerleave={onNetworkPointerLeave}
        onfocus={() => cardHover.enter()}
        onblur={() => cardHover.hide()}
        onkeydown={onNetworkKeydown}
      >
        <StatusGlyph name={networkIcon(network)} />
      </span>
      <!-- The card's text for assistive tech: the card window itself is aria-hidden and never focused. -->
      {#if card !== null && hasRows}
        <span class="top-bar-network-description" id={networkDescriptionId}>
          <span>{card.title}.</span>
          <span>{card.subtitle}.</span>
          {#if card.chip !== null}<span>{card.chip.text}.</span>{/if}
          {#each card.rows as row, index (index)}
            <span>{row.label}: {row.value}.</span>
          {/each}
        </span>
      {/if}
    {/if}
    {#if battery !== null}
      <span
        {...readout(batteryTip)}
        class={['top-bar-widget', 'top-bar-widget-readout', 'top-bar-widget-battery', `battery-${batteryLevel(battery)}`, battery.charging && 'is-charging']}
        role="img"
        aria-label={batteryAriaLabel(battery)}
      >
        <StatusGlyph name={batteryIcon(battery)} />
        <span class="top-bar-widget-text">{batteryText(battery)}</span>
      </span>
      <div {...batteryTip.content} class="melt-action-button-tooltip top-bar-widget-tooltip">{batteryAriaLabel(battery)}</div>
    {/if}
  </div>
{/if}
