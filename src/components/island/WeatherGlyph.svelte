<script lang="ts" module>
  export type GlyphName =
    | 'clear' | 'night' | 'partly' | 'partly-night' | 'cloudy' | 'fog' | 'drizzle' | 'rain' | 'snow' | 'storm'
    | 'media' | 'weather' | 'news' | 'chevron-left' | 'chevron-right' | 'star' | 'star-outline' | 'up' | 'down' | 'close'
    | 'search' | 'offline' | 'plus' | 'drop'
    | 'm-temp' | 'm-precip' | 'm-wind' | 'm-uv' | 'm-hum' | 'm-aqi' | 'm-cloud' | 'm-radar';
</script>

<script lang="ts">
  // Small inline glyphs for the island carousel and the Weather tab (16x16 or 24x24 boxes, currentColor first; the sun,
  // rain and snow accents come from custom properties so forced colors can flatten them). Decorative unless `label`.
  let { name, size = 16, label }: { name: GlyphName; size?: number; label?: string } = $props();
  const CONDITIONS = new Set(['clear', 'night', 'partly', 'partly-night', 'cloudy', 'fog', 'drizzle', 'rain', 'snow', 'storm']);
  const box = $derived(CONDITIONS.has(name) ? 24 : 16);
  const CLOUD = 'M7 18h10.2a3.8 3.8 0 0 0 .4-7.58A5.6 5.6 0 0 0 6.9 10.8 3.6 3.6 0 0 0 7 18z';
  const MOON = 'M15.5 3.5a8 8 0 1 0 5 13.9A7 7 0 0 1 15.5 3.5z';
  const rays = (cx: number, cy: number, r: number) =>
    Array.from({ length: 8 }, (_, index) => {
      const angle = (index * Math.PI) / 4;
      return { x1: cx + Math.cos(angle) * (r + 2), y1: cy + Math.sin(angle) * (r + 2), x2: cx + Math.cos(angle) * (r + 4), y2: cy + Math.sin(angle) * (r + 4) };
    });
</script>

<svg
  class="weather-glyph"
  width={size}
  height={size}
  viewBox={`0 0 ${box} ${box}`}
  focusable="false"
  role={label ? 'img' : undefined}
  aria-label={label}
  aria-hidden={label ? undefined : 'true'}
>
  {#if name === 'clear'}
    <circle class="sun" cx="12" cy="12" r="4.5" />
    {#each rays(12, 12, 4.5) as ray, index (index)}<line class="ray" {...ray} />{/each}
  {:else if name === 'night'}
    <path class="moon" d={MOON} />
  {:else if name === 'partly'}
    <g transform="translate(-2 -3) scale(.8)">
      <circle class="sun" cx="10" cy="9" r="3.6" />
      {#each rays(10, 9, 3.6) as ray, index (index)}<line class="ray" {...ray} />{/each}
    </g>
    <path class="cloud" d={CLOUD} transform="translate(0 1)" />
  {:else if name === 'partly-night'}
    <path class="moon" d={MOON} transform="translate(-4 -3) scale(.7)" />
    <path class="cloud" d={CLOUD} transform="translate(0 1)" />
  {:else if name === 'cloudy'}
    <path class="cloud" d={CLOUD} transform="translate(0 -1)" />
  {:else if name === 'fog'}
    <g class="fog"><line x1="4" y1="8" x2="20" y2="8" /><line x1="6" y1="12" x2="18" y2="12" /><line x1="4" y1="16" x2="20" y2="16" /></g>
  {:else if name === 'rain'}
    <path class="cloud" d={CLOUD} transform="translate(0 -3)" />
    <g class="drops"><line x1="8" y1="18" x2="7" y2="21" /><line x1="12" y1="18" x2="11" y2="21" /><line x1="16" y1="18" x2="15" y2="21" /></g>
  {:else if name === 'drizzle'}
    <path class="cloud" d={CLOUD} transform="translate(0 -3)" />
    <g class="dots"><circle cx="8" cy="19.5" r="1" /><circle cx="12" cy="20.5" r="1" /><circle cx="16" cy="19.5" r="1" /></g>
  {:else if name === 'snow'}
    <path class="cloud" d={CLOUD} transform="translate(0 -3)" />
    <g class="flakes"><circle cx="8" cy="19.5" r="1.2" /><circle cx="12" cy="21" r="1.2" /><circle cx="16" cy="19.5" r="1.2" /></g>
  {:else if name === 'storm'}
    <path class="cloud" d={CLOUD} transform="translate(0 -3)" />
    <path class="bolt" d="M12.5 15l-3 4.5h2.5l-1 3.5 3.8-5h-2.6l1.3-3z" />
  {:else if name === 'media'}
    <path class="stroke" d="M6 12.5V4l7-1.5v8" />
    <circle cx="4.5" cy="12.5" r="1.8" fill="currentColor" />
    <circle cx="11.5" cy="11" r="1.8" fill="currentColor" />
  {:else if name === 'news'}
    <path class="stroke" d="M3 3.5h8v9H4.5A1.5 1.5 0 0 1 3 11z" />
    <path class="stroke" d="M11 6h2v5.5a1 1 0 0 1-1 1" />
    <path class="stroke" d="M5 6h4M5 8h4M5 10h2.5" />
  {:else if name === 'weather'}
    <path class="stroke" d="M4.5 13h7.2a2.8 2.8 0 0 0 .3-5.6A4 4 0 0 0 4.4 7.6 2.7 2.7 0 0 0 4.5 13z" />
  {:else if name === 'chevron-left'}
    <path class="stroke" d="M10 4L6 8l4 4" />
  {:else if name === 'chevron-right'}
    <path class="stroke" d="M6 4l4 4-4 4" />
  {:else if name === 'up'}
    <path class="stroke" d="M4 10l4-4 4 4" />
  {:else if name === 'down'}
    <path class="stroke" d="M4 6l4 4 4-4" />
  {:else if name === 'close'}
    <path class="stroke" d="M4 4l8 8M12 4l-8 8" />
  {:else if name === 'plus'}
    <path class="stroke" d="M8 3v10M3 8h10" />
  {:else if name === 'search'}
    <circle class="stroke" cx="7" cy="7" r="4.5" />
    <path class="stroke" d="M10.5 10.5L14 14" />
  {:else if name === 'offline'}
    <path class="stroke" d="M2 2l12 12M5 9.5a4 4 0 0 1 3-1M2.5 6.5A8 8 0 0 1 6 4.6M10 4.8a8 8 0 0 1 3.5 1.7M8 12.5h.01" />
  {:else if name === 'drop'}
    <path class="drop" d="M8 2.5C8 2.5 4 7 4 9.8a4 4 0 0 0 8 0C12 7 8 2.5 8 2.5z" />
  {:else if name === 'm-temp'}
    <path class="stroke" d="M6.5 9.4V3.5a1.5 1.5 0 0 1 3 0v5.9a3 3 0 1 1-3 0z" />
  {:else if name === 'm-precip'}
    <path class="stroke" d="M8 2.5S4 7 4 9.8a4 4 0 0 0 8 0C12 7 8 2.5 8 2.5z" />
  {:else if name === 'm-wind'}
    <path class="stroke" d="M2 6h8a2 2 0 1 0-2-2M2 10h10a2 2 0 1 1-2 2" />
  {:else if name === 'm-uv'}
    <circle class="stroke" cx="8" cy="8" r="3" />
    <path class="stroke" d="M8 1.5v1.5M8 13v1.5M1.5 8H3M13 8h1.5M3.4 3.4l1 1M11.6 11.6l1 1M3.4 12.6l1-1M11.6 4.4l1-1" />
  {:else if name === 'm-hum'}
    <path class="stroke" d="M8 2.5S4 7 4 9.8a4 4 0 0 0 8 0C12 7 8 2.5 8 2.5z" />
    <path class="stroke" d="M6.6 11.2l2.8-2.8" />
  {:else if name === 'm-aqi'}
    <path class="stroke" d="M3 13c0-6 4-9.5 10-10-.5 6-4 10-10 10zM3 13l5-5" />
  {:else if name === 'm-cloud'}
    <path class="stroke" d="M4.5 13h7.2a2.8 2.8 0 0 0 .3-5.6A4 4 0 0 0 4.4 7.6 2.7 2.7 0 0 0 4.5 13z" />
  {:else if name === 'm-radar'}
    <circle class="stroke" cx="8" cy="8" r="6" />
    <path class="stroke" d="M8 8l4.2-4.2M8 4.5a3.5 3.5 0 1 0 3.5 3.5" />
  {:else if name === 'star' || name === 'star-outline'}
    <path class={name === 'star' ? 'star' : 'stroke'} d="M8 2.2l1.75 3.6 3.95.55-2.86 2.77.68 3.93L8 11.2l-3.52 1.85.68-3.93L2.3 6.35l3.95-.55z" />
  {/if}
</svg>

<style>
  .weather-glyph {
    display: block;
    flex: 0 0 auto;
    overflow: visible;
  }

  .stroke {
    fill: none;
    stroke: currentColor;
    stroke-linecap: round;
    stroke-linejoin: round;
    stroke-width: 1.6;
  }

  .sun,
  .bolt,
  .star {
    fill: var(--island-glyph-sun, #ffd54f);
  }

  .ray {
    stroke: var(--island-glyph-sun, #ffd54f);
    stroke-linecap: round;
    stroke-width: 1.6;
  }

  .moon {
    fill: var(--island-glyph-moon, #c9d4ff);
  }

  .cloud {
    fill: currentColor;
    opacity: 0.82;
  }

  .fog line {
    opacity: 0.75;
    stroke: currentColor;
    stroke-linecap: round;
    stroke-width: 1.8;
  }

  .drops line {
    stroke: var(--island-glyph-rain, #8aa7ff);
    stroke-linecap: round;
    stroke-width: 1.7;
  }

  .dots,
  .drop {
    fill: var(--island-glyph-rain, #8aa7ff);
  }

  .flakes {
    fill: currentColor;
  }

  @media (forced-colors: active) {
    .sun,
    .bolt,
    .star,
    .moon,
    .dots,
    .drop {
      fill: CanvasText;
    }

    .ray,
    .drops line {
      stroke: CanvasText;
    }
  }
</style>
