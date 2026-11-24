<script lang="ts">
  import { tick, type Snippet } from 'svelte';
  import type { HTMLInputAttributes } from 'svelte/elements';

  interface Props extends Omit<HTMLInputAttributes, 'class' | 'type' | 'onchange' | 'children' | 'checked'> {
    label?: string;
    checked?: boolean;
    indeterminate?: boolean;
    class?: string;
    onchange?: (checked: boolean) => void;
    children?: Snippet;
  }
  let { label, checked = $bindable(false), indeterminate = false, disabled = false, class: className, onchange, children, ...rest }: Props = $props();

  // With onchange the caller owns the state; otherwise write through bind:checked.
  async function handleChange(event: Event & { currentTarget: HTMLInputElement }) {
    const input = event.currentTarget;
    if (onchange) onchange(input.checked);
    else checked = input.checked;
    await tick();
    input.checked = checked;
  }
</script>

<label class={['js-checkbox', className]} data-disabled={disabled ? '' : undefined}>
  <input
    {...rest}
    type="checkbox"
    {checked}
    {indeterminate}
    {disabled}
    onchange={handleChange}
  />
  <span>{#if children}{@render children()}{:else}{label}{/if}</span>
</label>

<style>
  .js-checkbox {
    align-items: center;
    color: var(--js-fg);
    cursor: pointer;
    display: inline-flex;
    font: var(--js-type-body);
    gap: var(--js-space-2);
    min-height: var(--js-target-min);
    min-width: 0;
  }
  .js-checkbox input {
    accent-color: var(--js-fill-accent);
    flex: 0 0 auto;
    height: 16px;
    margin: 0;
    width: 16px;
  }
  .js-checkbox[data-disabled] { cursor: default; opacity: 0.5; }
  @media (forced-colors: active) {
    .js-checkbox[data-disabled] { color: GrayText; opacity: 1; }
  }
</style>
