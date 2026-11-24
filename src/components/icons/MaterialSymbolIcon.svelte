<script lang="ts">
  import { MATERIAL_SYMBOL_ICON_PATHS, type MaterialSymbolIconName } from './materialSymbolIcons';

  let { name, decorative = true }: { name: MaterialSymbolIconName; decorative?: boolean } = $props();

  const iconPath = $derived(String(MATERIAL_SYMBOL_ICON_PATHS[name]));
</script>

<svg
  class="material-symbol-icon"
  viewBox="0 -960 960 960"
  fill="currentColor"
  focusable="false"
  role={decorative ? undefined : 'img'}
  aria-hidden={decorative ? 'true' : undefined}
  aria-label={decorative ? undefined : name}
  xmlns="http://www.w3.org/2000/svg"
>
  <path d={iconPath} />
</svg>

<style>
  .material-symbol-icon {
    display: inline-block;
    flex: 0 0 auto;
    width: 1rem;
    height: 1rem;
    vertical-align: middle;
    line-height: 0;
    pointer-events: none;
  }
</style>
