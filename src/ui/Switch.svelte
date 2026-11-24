<script lang="ts">
  import type { Snippet } from 'svelte';
  import type { HTMLButtonAttributes } from 'svelte/elements';

  interface Props extends Omit<HTMLButtonAttributes, 'class' | 'onchange' | 'role' | 'type' | 'value'> {
    label?: string;
    checked?: boolean;
    /** toggle keeps the pressed-button contract of surfaces that predate the kit. */
    semantics?: 'switch' | 'toggle';
    class?: string;
    onchange?: (checked: boolean) => void;
    children?: Snippet;
  }
  let { label, checked = $bindable(false), semantics = 'switch', disabled = false, class: className, onchange, onclick, children, ...rest }: Props = $props();

  function toggle(event: MouseEvent & { currentTarget: EventTarget & HTMLButtonElement }) {
    onclick?.(event);
    if (event.defaultPrevented) return;
    // With onchange the caller owns the state; otherwise write through bind:checked.
    if (onchange) onchange(!checked);
    else checked = !checked;
  }
</script>

<button
  {...rest}
  type="button"
  role={semantics === 'switch' ? 'switch' : undefined}
  aria-checked={semantics === 'switch' ? checked : undefined}
  aria-pressed={semantics === 'toggle' ? checked : undefined}
  class={['js-switch', className]}
  data-checked={checked ? '' : undefined}
  {disabled}
  onclick={toggle}
>
  <span class="js-switch__track" aria-hidden="true"><span class="js-switch__thumb"></span></span>
  <span class="js-switch__label">{#if children}{@render children()}{:else}{label}{/if}</span>
</button>

<style>
  .js-switch {
    align-items: center;
    border-radius: var(--js-radius-sm);
    color: var(--js-fg);
    display: inline-flex;
    font: var(--js-type-body);
    gap: var(--js-space-2);
    min-height: max(var(--js-target-min), var(--js-control-md));
    min-width: 0;
    padding: var(--js-space-1);
    text-align: left;
  }
  .js-switch:hover:not(:disabled) { background: var(--js-fill-hover); }
  .js-switch:active:not(:disabled) { background: var(--js-fill-pressed); }
  .js-switch__track {
    background: var(--js-fill-control);
    border: 1px solid var(--js-fg-muted);
    border-radius: var(--js-radius-full);
    display: inline-flex;
    flex: 0 0 auto;
    height: 18px;
    padding: 3px;
    transition: background-color var(--js-duration-fast) var(--js-ease-standard);
    width: 32px;
  }
  .js-switch__thumb {
    background: var(--js-fg-muted);
    border-radius: var(--js-radius-full);
    height: 10px;
    transition:
      background-color var(--js-duration-fast) var(--js-ease-standard),
      transform var(--js-duration-fast) var(--js-ease-decelerate);
    width: 10px;
  }
  .js-switch[data-checked] .js-switch__track { background: var(--js-fill-accent); border-color: var(--js-fill-accent); }
  .js-switch[data-checked] .js-switch__thumb { background: var(--js-fg-on-accent); transform: translateX(14px); }
  .js-switch__label { min-width: 0; overflow-wrap: anywhere; }
  .js-switch:disabled { cursor: default; opacity: 0.5; }
  @media (prefers-contrast: more), (forced-colors: active) {
    .js-switch:hover:not(:disabled) { color: var(--js-fg-on-hover); }
  }
  @media (forced-colors: active) {
    .js-switch:hover:not(:disabled) { forced-color-adjust: none; }
    .js-switch__track { background: Canvas; border-color: ButtonText; forced-color-adjust: none; }
    .js-switch__thumb { background: ButtonText; forced-color-adjust: none; }
    .js-switch[data-checked] .js-switch__track { background: Highlight; border-color: ButtonText; }
    .js-switch[data-checked] .js-switch__thumb { background: HighlightText; }
    .js-switch:disabled { color: GrayText; opacity: 1; }
  }
</style>
