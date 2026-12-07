<script lang="ts">
  import { onMount } from 'svelte';
  import { IPC_COMMANDS } from '../ipc/commands';
  import { EVENTS } from '../ipc/events';
  import { invoke } from '../ipc/invoke';
  import { relayShellEvent } from '../ipc/relay';
  import { listenHere, subscribeAll } from '../ipc/subscriptions';
  import StatusGlyph, { type StatusGlyphName } from './icons/StatusGlyph.svelte';
  import './NetworkCardSurface.css';

  // Network card (window `network-card`): a VIEW of the card the top bar built. The window is never activated, so the
  // whole tree is aria-hidden (the bar describes its readout itself) and nothing here is focusable; the pointer may
  // move into it, but a press does nothing: pointer/mouse down are cancelled so a click never focuses the WebView2 host
  // or takes the foreground, and nothing is selectable. `network-card:open { card }` paints or updates the card in place;
  // `network-card:closed` clears it at once (fade in only). A malformed payload is ignored and the previous card stays.
  // Two outgoing calls only (the App shell owns the readiness handshake): the panel's pointer enter/leave is relayed to
  // the top bar (`network-card:hover`), which keeps the card open while the pointer is inside it; and the panel's height
  // is sent to `fit_network_card` so the window is the card's size and "outside the card" is outside the window.
  type Kind = 'wifi' | 'ethernet' | 'cellular' | 'other' | 'offline' | 'unknown';
  type Tone = 'ok' | 'warn' | 'neutral';
  interface Card {
    kind: Kind;
    signalBars: number | null;
    title: string;
    subtitle: string;
    chip: { tone: Tone; text: string; shield: boolean } | null;
    rows: Array<{ label: string; value: string }>;
  }

  const KINDS: readonly string[] = ['wifi', 'ethernet', 'cellular', 'other', 'offline', 'unknown'];
  const TONES: readonly string[] = ['ok', 'warn', 'neutral'];
  const isRecord = (value: unknown): value is Record<string, unknown> =>
    typeof value === 'object' && value !== null && !Array.isArray(value);

  function parseChip(value: unknown): Card['chip'] | undefined {
    if (value === null) return null;
    if (!isRecord(value)) return undefined;
    const { tone, text, shield } = value;
    if (typeof tone !== 'string' || !TONES.includes(tone) || typeof text !== 'string' || typeof shield !== 'boolean') return undefined;
    return { tone: tone as Tone, text, shield };
  }

  function parseCard(payload: unknown): Card | null {
    if (!isRecord(payload) || !isRecord(payload.card)) return null;
    const { kind, signalBars, title, subtitle, chip, rows } = payload.card;
    if (typeof kind !== 'string' || !KINDS.includes(kind)) return null;
    if (typeof title !== 'string' || typeof subtitle !== 'string') return null;
    if (signalBars !== null && !(typeof signalBars === 'number' && Number.isFinite(signalBars))) return null;
    const parsedChip = parseChip(chip);
    if (parsedChip === undefined || !Array.isArray(rows)) return null;
    const parsedRows: Card['rows'] = [];
    for (const row of rows) {
      if (!isRecord(row) || typeof row.label !== 'string' || typeof row.value !== 'string') return null;
      parsedRows.push({ label: row.label, value: row.value });
    }
    return { kind: kind as Kind, signalBars: signalBars as number | null, title, subtitle, chip: parsedChip, rows: parsedRows };
  }

  let card = $state.raw<Card | null>(null);

  const GLYPHS: Record<Kind, StatusGlyphName> = {
    wifi: 'wifi',
    ethernet: 'lan',
    cellular: 'signal_cellular',
    other: 'lan',
    offline: 'wifi_off',
    unknown: 'wifi'
  };
  // Wi-Fi lights 1-4 fan parts; anything out of range is clamped so the glyph is always drawable.
  const bars = (value: Card): number | null =>
    value.kind === 'wifi' && value.signalBars !== null ? Math.min(4, Math.max(1, Math.round(value.signalBars))) : null;

  // The pointer entering/leaving the panel (moves between its children report nothing). A lost report only means the
  // top bar falls back to its own readout timing, so failures are swallowed.
  function relayHover(state: 'enter' | 'leave') {
    void relayShellEvent({ event: EVENTS.networkCardHover, payload: { state } }).catch(() => undefined);
  }

  // Fit the window to the panel while a card is shown: once per distinct rounded height, never a bogus measurement.
  let fittedHeight: number | null = null;
  function fitPanel(panel: HTMLElement) {
    const report = (height: number) => {
      if (!Number.isFinite(height) || height <= 0) return;
      const heightLogical = Math.ceil(height);
      if (heightLogical === fittedHeight) return;
      fittedHeight = heightLogical;
      void invoke(IPC_COMMANDS.fitNetworkCard, { request: { heightLogical } }).catch(() => undefined);
    };
    const observer = new ResizeObserver((entries) => {
      for (const entry of entries) report(entry.borderBoxSize?.[0]?.blockSize ?? entry.target.getBoundingClientRect().height);
    });
    observer.observe(panel);
    return () => {
      observer.disconnect();
      fittedHeight = null;
    };
  }

  onMount(() =>
    subscribeAll([
      () =>
        listenHere<unknown>(EVENTS.networkCardOpen, (event) => {
          const next = parseCard(event.payload);
          if (next === null) {
            console.error('Network card: ignored a malformed open payload');
            return;
          }
          card = next;
        }),
      () =>
        listenHere(EVENTS.networkCardClosed, () => {
          card = null;
        })
    ])
  );
</script>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div
  class="network-card"
  data-testid="network-card"
  data-kind={card?.kind}
  aria-hidden="true"
  onpointerdown={(event) => event.preventDefault()}
  onmousedown={(event) => event.preventDefault()}
>
  {#if card !== null}
    <!-- Hover reporting only, inside an aria-hidden tree: there is nothing to operate here. -->
    <!-- svelte-ignore a11y_no_static_element_interactions -->
    <div
      class="network-card-panel"
      data-testid="network-card-panel"
      onpointerenter={() => relayHover('enter')}
      onpointerleave={() => relayHover('leave')}
      {@attach fitPanel}
    >
      <div class="network-card-head">
        <span class="network-card-kind" data-tone={card.kind === 'offline' ? 'danger' : card.kind === 'unknown' ? 'muted' : 'neutral'} data-testid="network-card-kind">
          <StatusGlyph name={GLYPHS[card.kind]} bars={bars(card)} />
        </span>
        <div class="network-card-heading">
          <div class="network-card-title" data-testid="network-card-title">{card.title}</div>
          <div class="network-card-sub" data-testid="network-card-sub">{card.subtitle}</div>
        </div>
        {#if card.chip !== null}
          <span class="network-card-chip" data-testid="network-card-chip" data-tone={card.chip.tone} data-shield={card.chip.shield ? 'true' : undefined}>
            {#if card.chip.shield}<StatusGlyph name="shield" />{/if}<span class="network-card-chip-text">{card.chip.text}</span>
          </span>
        {/if}
      </div>
      {#if card.rows.length > 0}
        <dl class="network-card-rows">
          {#each card.rows as row, index (index)}
            <dt>{row.label}</dt>
            <dd>{row.value}</dd>
          {/each}
        </dl>
      {/if}
    </div>
  {/if}
</div>
