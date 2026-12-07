<script lang="ts" module>
  // Top-bar widget glyphs (PRD-34, PRD-33): battery levels, charging, Wi-Fi, offline, wired, cellular and the media
  // transport (previous, play, pause, next). The shared
  // Material registry (materialSymbolIcons.ts) holds only official Material paths, so these geometric shapes are
  // drawn here on the same 960 grid, filled with currentColor and sized like MaterialSymbolIcon (1rem), so they
  // theme and line up with the bar's other icons. Each battery hole winds against its body so the nonzero fill
  // leaves it open.
  const BATTERY = 'M80-720H800V-240H80ZM140-660V-300H740V-660ZM800-580H880V-380H800Z';
  // The Wi-Fi fan in four parts, innermost first (dot, then three arcs), so a signal reading can light 1-4 of them.
  export const WIFI_PARTS = [
    'M480-150L388.1-241.9A130 130 0 0 1 571.9-241.9Z',
    'M260.8-369.2A310 310 0 0 1 699.2-369.2L635.6-305.6A220 220 0 0 0 324.4-305.6Z',
    'M133.5-496.5A490 490 0 0 1 826.5-496.5L762.8-432.8A400 400 0 0 0 197.2-432.8Z',
    'M6.2-623.8A670 670 0 0 1 953.8-623.8L890.1-560.1A580 580 0 0 0 69.9-560.1Z'
  ] as const;
  const WIFI = WIFI_PARTS.join('');

  const BELL =
    'M200-240V-320H260V-520Q260-610 315-683Q370-756 440-776V-800Q440-840 480-840Q520-840 520-800V-776Q590-756 645-683Q700-610 700-520V-320H760V-240ZM400-200H560Q560-120 480-120Q400-120 400-200Z';

  export const STATUS_GLYPH_PATHS = {
    battery_000: BATTERY,
    battery_020: `${BATTERY}M180-620H284V-340H180Z`,
    battery_050: `${BATTERY}M180-620H440V-340H180Z`,
    battery_075: `${BATTERY}M180-620H570V-340H180Z`,
    battery_100: `${BATTERY}M180-620H700V-340H180Z`,
    battery_charging: `${BATTERY}M500-640L340-460H460L420-320L600-500H480Z`,
    wifi: WIFI,
    wifi_off: `${WIFI}M181.8-860.6L861.8-140.6L818.2-99.4L138.2-819.4Z`,
    lan: 'M380-840H580V-640H380ZM450-640H510V-520H450ZM180-520H780V-460H180ZM180-460H240V-320H180ZM720-460H780V-320H720ZM110-320H310V-120H110ZM650-320H850V-120H650Z',
    // Security badge (network hover card): an outlined shield.
    shield: 'M480-860L780-740V-520Q780-310 480-120Q180-310 180-520V-740ZM480-796L240-700V-520Q240-350 480-190Q720-350 720-520V-700Z',
    signal_cellular: 'M160-320H280V-160H160ZM340-480H460V-160H340ZM500-640H620V-160H500ZM660-800H780V-160H660Z',
    // Media transport (PRD-33).
    skip_previous: 'M220-760H320V-200H220ZM760-760V-200L360-480Z',
    play: 'M280-800L800-480L280-160Z',
    pause: 'M240-800H400V-160H240ZM560-800H720V-160H560Z',
    skip_next: 'M200-760L600-480L200-200ZM640-760H740V-200H640Z',
    // Notification bell (PRD-32). The Do Not Disturb slash winds against the bell, so it cuts through the body and
    // fills where it runs past the outline.
    bell: BELL,
    bell_off: `${BELL}M124.8-827.2L794.8-87.2L845.2-132.8L175.2-872.8Z`
  } as const;

  export type StatusGlyphName = keyof typeof STATUS_GLYPH_PATHS;
</script>

<script lang="ts">
  // `bars` (1-4) lights that many parts of the Wi-Fi fan and dims the rest; other glyphs ignore it.
  let { name, bars }: { name: StatusGlyphName; bars?: number | null } = $props();
  const lit = $derived(name === 'wifi' && typeof bars === 'number' ? Math.max(0, Math.min(WIFI_PARTS.length, Math.round(bars))) : null);
</script>

<svg class="status-glyph" viewBox="0 -960 960 960" fill="currentColor" focusable="false" aria-hidden="true" xmlns="http://www.w3.org/2000/svg">
  {#if lit === null}
    <path d={STATUS_GLYPH_PATHS[name]} />
  {:else}
    {#each WIFI_PARTS as part, index (part)}
      <path d={part} class={[index >= lit && 'is-unlit']} />
    {/each}
  {/if}
</svg>

<style>
  .status-glyph {
    display: inline-block;
    flex: 0 0 auto;
    width: 1rem;
    height: 1rem;
    vertical-align: middle;
    line-height: 0;
    pointer-events: none;
  }

  /* Unlit signal parts: the same colour, faded, so they follow the glyph's tone in every theme. */
  .is-unlit {
    fill: color-mix(in srgb, currentColor 28%, transparent);
  }

  @media (forced-colors: active) {
    .is-unlit {
      fill: GrayText;
    }
  }
</style>
