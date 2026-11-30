<script lang="ts" module>
  // Material Symbols (Outlined, weight 400) glyphs the terminal header needs that the shared
  // icon set does not carry; rendered exactly like MaterialSymbolIcon (same viewBox and sizing).
  const PATHS = {
    history: 'M480-120q-138 0-240.5-91.5T122-440h82q14 104 92.5 172T480-200q117 0 198.5-81.5T760-480q0-117-81.5-198.5T480-760q-69 0-129 32t-101 88h110v80H120v-240h80v94q51-64 124.5-99T480-840q75 0 140.5 28.5t114 77q48.5 48.5 77 114T840-480q0 75-28.5 140.5t-77 114q-48.5 48.5-114 77T480-120Zm112-192L440-464v-216h80v184l128 128-56 56Z',
    expand_more: 'M480-345 240-585l56-56 184 184 184-184 56 56-240 240Z',
    add: 'M440-440H200v-80h240v-240h80v240h240v80H520v240h-80v-240Z',
    ads_click: 'M468-240q-96-5-162-74t-66-166q0-100 70-170t170-70q97 0 166 66t74 162l-84-25q-13-54-56-88.5T480-640q-66 0-113 47t-47 113q0 57 34.5 100t88.5 56l25 84Zm48 158q-9 2-18 2h-18q-83 0-156-31.5T197-197q-54-54-85.5-127T80-480q0-83 31.5-156T197-763q54-54 127-85.5T480-880q83 0 156 31.5T763-763q54 54 85.5 127T880-480v18q0 9-2 18l-78-24v-12q0-134-93-227t-227-93q-134 0-227 93t-93 227q0 134 93 227t227 93h12l24 78Zm305 22L650-231 600-80 480-480l400 120-151 50 171 171-79 79Z'
  } as const;

  export type TerminalHeaderIconName = keyof typeof PATHS;
</script>

<script lang="ts">
  let { name, small = false }: { name: TerminalHeaderIconName; small?: boolean } = $props();
</script>

<svg
  class={['terminal-header-icon', small && 'terminal-header-icon--small']}
  viewBox="0 -960 960 960"
  fill="currentColor"
  focusable="false"
  aria-hidden="true"
  xmlns="http://www.w3.org/2000/svg"
><path d={PATHS[name]} /></svg>
