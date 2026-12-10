<script lang="ts" module>
  // Stroke icons of the island News tab (24x24 grid, drawn with currentColor). Decorative: the control carries the name.
  const PATHS = {
    left: 'M15 6l-6 6 6 6',
    right: 'M9 6l6 6-6 6',
    down: 'M6 9l6 6 6-6',
    kebab: 'M12 5h.01M12 12h.01M12 19h.01',
    layers: 'M12 3 3 8l9 5 9-5-9-5zM3 13l9 5 9-5',
    plus: 'M12 5v14M5 12h14',
    minus: 'M5 12h14',
    eyeoff: 'M3 3l18 18M10.6 6.1A9.8 9.8 0 0 1 12 6c5 0 9 6 9 6a17 17 0 0 1-3 3.6M6.6 6.6C4.3 8.2 3 12 3 12s4 6 9 6a9 9 0 0 0 4-.9',
    link: 'M10 14a4 4 0 0 0 5.7 0l3-3a4 4 0 0 0-5.7-5.7l-1 1M14 10a4 4 0 0 0-5.7 0l-3 3a4 4 0 0 0 5.7 5.7l1-1',
    refresh: 'M20 11a8 8 0 1 0-2.3 5.7M20 4v7h-7',
    ext: 'M14 4h6v6M20 4l-9 9M18 14v5a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1V7a1 1 0 0 1 1-1h5',
    check: 'M5 12l5 5 9-10',
    compass: 'M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zM15.5 8.5l-2 5-5 2 2-5z',
    news: 'M4 5h13v14H6a2 2 0 0 1-2-2zM17 9h3v8a2 2 0 0 1-2 2M7 9h7M7 13h7M7 16h4',
    wifioff: 'M3 3l18 18M8.5 16.5a5 5 0 0 1 7 0M5 13a10 10 0 0 1 5-2.7M2 9.3A15 15 0 0 1 6.5 6.6M22 9.3A15 15 0 0 0 11 5.1M12 20h.01',
    lock: 'M6 11h12v9H6zM8 11V8a4 4 0 0 1 8 0v3',
    doc: 'M6 3h8l4 4v14H6zM14 3v4h4M9 13h6M9 17h6',
    filter: 'M4 5h16l-6 8v6l-4-2v-4z',
    alert: 'M12 4 2.5 20h19L12 4zM12 10v4M12 17h.01',
    tech: 'M4 6h16v10H4zM8 20h8M12 16v4',
    science: 'M9 3h6M10 3v6L5 18a2 2 0 0 0 1.7 3h10.6a2 2 0 0 0 1.7-3l-5-9V3',
    space: 'M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18M3.5 9.5c4 1 13 4 17 7',
    world: 'M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18M3 12h18M12 3c3 3 3 15 0 18M12 3c-3 3-3 15 0 18',
    business: 'M4 19V9M10 19V5M16 19v-7M22 19H2',
    sports: 'M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18M5 6c3 2 4 6 3 9M19 6c-3 2-4 6-3 9',
    climate: 'M5 19c0-8 6-14 15-14 0 9-6 15-14 15M5 19l7-7',
    health: 'M12 20s-7-4.4-7-10a4 4 0 0 1 7-2.6A4 4 0 0 1 19 10c0 5.6-7 10-7 10z',
    local: 'M12 21s-6-5.4-6-11a6 6 0 0 1 12 0c0 5.6-6 11-6 11zM12 8.5a1.5 1.5 0 1 0 0 3 1.5 1.5 0 0 0 0-3'
  } as const;
  export type NewsIconName = keyof typeof PATHS;
  export const isNewsIconName = (name: string): name is NewsIconName => Object.hasOwn(PATHS, name);
</script>

<script lang="ts">
  interface Props {
    name: NewsIconName;
    size?: number;
  }
  let { name, size = 16 }: Props = $props();
</script>

<svg
  class="news-icon"
  width={size}
  height={size}
  viewBox="0 0 24 24"
  fill="none"
  stroke="currentColor"
  stroke-width={name === 'kebab' ? 3 : 1.8}
  stroke-linecap="round"
  stroke-linejoin="round"
  aria-hidden="true"
  focusable="false"><path d={PATHS[name]} /></svg>

<style>
  .news-icon {
    display: block;
    flex: 0 0 auto;
  }
</style>
