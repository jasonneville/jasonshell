<script lang="ts">
  // Paints a bundled monochrome SVG in the current text colour, so image assets
  // stay visible in light, dark and forced-colors themes.
  interface Props {
    src: string;
    class?: string;
  }
  let { src, class: className }: Props = $props();
</script>

<span class={['js-asset-icon', className]} style:--js-asset-icon={`url("${src}")`} aria-hidden="true"></span>

<style>
  :global(.js-asset-icon) {
    background: currentColor;
    display: inline-block;
    flex: 0 0 auto;
    height: 16px;
    mask: var(--js-asset-icon) center / contain no-repeat;
    pointer-events: none;
    width: 16px;
  }
  @media (forced-colors: active) {
    :global(.js-asset-icon) { background: ButtonText; forced-color-adjust: none; }
    :global(button:disabled .js-asset-icon) { background: GrayText; }
  }
</style>
