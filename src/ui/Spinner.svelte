<script lang="ts">
  import type { SVGAttributes } from 'svelte/elements';

  interface Props extends Omit<SVGAttributes<SVGSVGElement>, 'class'> {
    /** Announced by assistive tech; omit inside a control that is already labelled. */
    label?: string;
    size?: 'sm' | 'md' | 'lg';
    class?: string;
  }
  let { label, size = 'sm', class: className, ...rest }: Props = $props();
</script>

<svg
  {...rest}
  class={['js-spinner', className]}
  data-size={size}
  viewBox="0 0 16 16"
  role={label ? 'img' : undefined}
  aria-label={label}
  aria-hidden={label ? undefined : 'true'}
  focusable="false"
>
  <circle class="js-spinner__track" cx="8" cy="8" r="6" />
  <circle class="js-spinner__arc" cx="8" cy="8" r="6" pathLength="100" />
</svg>

<style>
  .js-spinner {
    animation: js-spinner-rotate var(--js-duration-spin) linear infinite;
    display: inline-block;
    fill: none;
    flex: 0 0 auto;
    height: 16px;
    stroke: currentColor;
    stroke-width: 2;
    width: 16px;
  }
  .js-spinner[data-size='md'] { height: 20px; width: 20px; }
  .js-spinner[data-size='lg'] { height: 28px; width: 28px; }
  .js-spinner__track { opacity: 0.25; }
  .js-spinner__arc { stroke-dasharray: 30 70; stroke-linecap: round; }

  @keyframes js-spinner-rotate { to { transform: rotate(360deg); } }

  /* Motion-free form: a still three-dot ring reads as working, not stuck. */
  @media (prefers-reduced-motion: reduce) {
    .js-spinner { animation: none; }
    .js-spinner__arc { stroke-dasharray: 8 25.33; stroke-width: 2.5; }
  }
</style>
