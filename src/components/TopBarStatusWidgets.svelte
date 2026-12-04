<script lang="ts">
  import { onMount, untrack } from 'svelte';
  import { Tooltip } from 'melt/builders';
  import {
    batteryAriaLabel,
    batteryLevel,
    batteryText,
    cpuAriaLabel,
    cpuText,
    diskAriaLabel,
    diskText,
    memoryAriaLabel,
    memoryText,
    networkAriaLabel,
    type Battery,
    type BatteryLevel,
    type Network
  } from '../features/top-bar/systemStatus';
  import { StatusWidgetsController } from '../features/top-bar/topBarStatusWidgets.svelte';
  import StatusGlyph, { type StatusGlyphName } from './icons/StatusGlyph.svelte';
  import MeltActionButton from './melt/MeltActionButton.svelte';

  // PRD-34: battery, network, CPU, memory and disk between the reorderable controls and the clock. A fixed group
  // (never part of the control order). Battery and network are read-only readouts; CPU, memory and disk open the
  // Process Manager under the widget. A widget whose value is null (desktop battery, first CPU sample, unreadable
  // disk) is simply absent.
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
  const cpu = $derived(widgets.cpu ? status?.cpuPercent ?? null : null);
  const memory = $derived(widgets.memory ? status?.memoryPercent ?? null : null);
  const disk = $derived(widgets.disk ? status?.disk ?? null : null);
  const visible = $derived(battery !== null || network !== null || cpu !== null || memory !== null || disk !== null);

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
  const networkTip = new Tooltip(tooltipOptions);
  const readout = (tip: Tooltip) => ({ ...tip.trigger, 'aria-describedby': undefined });

  const showProcessManager = (event: MouseEvent) => void onOpenProcessManager(event.currentTarget);
</script>

{#if visible}
  <div class="top-bar-widget-group top-bar-status" role="group" aria-label="System status">
    {#if cpu !== null}
      <MeltActionButton class="top-bar-widget top-bar-widget-action top-bar-widget-cpu" ariaLabel={cpuAriaLabel(cpu)} ariaHaspopup="dialog" tooltip="Process Manager" onClick={showProcessManager}>
        <span class="top-bar-widget-text">{cpuText(cpu)}</span>
      </MeltActionButton>
    {/if}
    {#if memory !== null}
      <MeltActionButton class="top-bar-widget top-bar-widget-action top-bar-widget-memory" ariaLabel={memoryAriaLabel(memory)} ariaHaspopup="dialog" tooltip="Process Manager" onClick={showProcessManager}>
        <span class="top-bar-widget-text">{memoryText(memory)}</span>
      </MeltActionButton>
    {/if}
    {#if disk !== null}
      <MeltActionButton class="top-bar-widget top-bar-widget-action top-bar-widget-disk" ariaLabel={diskAriaLabel(disk)} ariaHaspopup="dialog" tooltip="Process Manager" onClick={showProcessManager}>
        <span class="top-bar-widget-text">{diskText(disk)}</span>
      </MeltActionButton>
    {/if}
    {#if network !== null}
      <span
        {...readout(networkTip)}
        class={['top-bar-widget', 'top-bar-widget-readout', 'top-bar-widget-network', network.state !== 'connected' && 'is-offline']}
        role="img"
        aria-label={networkAriaLabel(network)}
      >
        <StatusGlyph name={networkIcon(network)} />
      </span>
      <div {...networkTip.content} class="melt-action-button-tooltip top-bar-widget-tooltip">{networkAriaLabel(network)}</div>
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
