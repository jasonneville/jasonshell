<script lang="ts">
  // Stroke glyphs for the Settings frame (sidebar, rail, browse tiles). The shared Material set has no
  // palette, clock, keyboard, mic, bolt or sliders symbol, so the frame draws its own at the same 16px size.
  // Names: flag, palette, clock, keyboard, mic, search, bolt, refresh, sliders (fallback), exit.
  let { name }: { name: string } = $props();
</script>

<svg class="settings-page-icon" viewBox="0 0 24 24" aria-hidden="true" focusable="false">
  {#if name === 'flag'}
    <path d="M5 21V4M5 4h11l-2 4.5 2 4.5H5" />
  {:else if name === 'palette'}
    <path d="M12 3a9 9 0 1 0 0 18c1.1 0 1.6-.8 1.6-1.6 0-.5-.2-.8-.4-1.1-.3-.3-.4-.6-.4-1 0-.9.7-1.6 1.6-1.6H16a5 5 0 0 0 5-5C21 6.4 17 3 12 3Z" />
    <circle cx="7.5" cy="11" r="1" /><circle cx="10" cy="7" r="1" /><circle cx="15" cy="7.5" r="1" />
  {:else if name === 'clock'}
    <circle cx="12" cy="12" r="9" /><path d="M12 7v5l3 2" />
  {:else if name === 'keyboard'}
    <rect x="2.5" y="6" width="19" height="12" rx="2" /><path d="M6 10h.01M10 10h.01M14 10h.01M18 10h.01M7 14h10" />
  {:else if name === 'mic'}
    <rect x="9" y="3" width="6" height="11" rx="3" /><path d="M5.5 11a6.5 6.5 0 0 0 13 0M12 17.5V21" />
  {:else if name === 'search'}
    <circle cx="11" cy="11" r="6.5" /><path d="m20 20-4.2-4.2" />
  {:else if name === 'bolt'}
    <path d="M13 3 5 13h6l-1 8 8-10h-6l1-8Z" />
  {:else if name === 'refresh'}
    <path d="M20 12a8 8 0 1 1-2.3-5.7M20 4v5h-5" />
  {:else if name === 'exit'}
    <path d="M14 4h4a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2h-4M10 16l-4-4 4-4M6 12h10" />
  {:else}
    <path d="M4 7h10M18 7h2M4 17h4M12 17h8" /><circle cx="16" cy="7" r="2" /><circle cx="10" cy="17" r="2" />
  {/if}
</svg>

<style>
  .settings-page-icon {
    fill: none;
    flex: 0 0 auto;
    height: 1rem;
    pointer-events: none;
    stroke: currentColor;
    stroke-linecap: round;
    stroke-linejoin: round;
    stroke-width: 1.7;
    width: 1rem;
  }
</style>
