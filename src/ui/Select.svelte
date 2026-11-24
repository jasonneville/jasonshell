<script lang="ts">
  import { tick } from 'svelte';
  import type { HTMLSelectAttributes } from 'svelte/elements';
  import MeltSelect from '../components/melt/MeltSelect.svelte';
  import Field from './Field.svelte';

  interface Option { value: string; label: string; }
  interface Common {
    id?: string;
    label?: string;
    value?: string;
    options: readonly Option[];
    disabled?: boolean;
    class?: string;
    'aria-label'?: string;
    'aria-describedby'?: string;
    onchange?: (value: string) => void;
  }
  /** Themed list box. It has no native element, so it takes no other attributes. */
  interface ThemedProps extends Common {
    native?: false;
    placeholder?: string;
    restoreFocusOnClose?: boolean;
  }
  /** Platform list box: keeps arrow-key selection without opening. */
  interface NativeProps extends Common, Omit<HTMLSelectAttributes, keyof Common | 'children'> {
    native: true;
    placeholder?: never;
    restoreFocusOnClose?: never;
  }
  const uid = $props.id();
  let {
    label = '', value = $bindable(''), options, placeholder = 'Select', native = false,
    restoreFocusOnClose = true, id = uid, disabled = false, class: className = '', onchange, ...rest
  }: ThemedProps | NativeProps = $props();

  // With onchange the caller owns the value; otherwise write through bind:value.
  function choose(next: string) {
    if (onchange) onchange(next);
    else value = next;
  }
  async function chooseNative(event: Event & { currentTarget: HTMLSelectElement }) {
    const select = event.currentTarget;
    choose(select.value);
    await tick();
    select.value = value;
  }
</script>

{#if native}
  <Field {id} {label}>
    <select {...rest as HTMLSelectAttributes} {id} {value} {disabled} class={['js-select', className]} onchange={chooseNative}>
      {#each options as option (option.value)}<option value={option.value}>{option.label}</option>{/each}
    </select>
  </Field>
{:else}
  <MeltSelect
    class={className}
    {id}
    {label}
    {value}
    {disabled}
    options={[...options]}
    {placeholder}
    {restoreFocusOnClose}
    ariaLabel={rest['aria-label']}
    ariaDescribedby={rest['aria-describedby']}
    onChange={choose}
  />
{/if}

<style>
  /* Global, single-class specificity: a surface class can always override layout. */
  :global(.js-select) {
    background: var(--js-surface-sunken);
    border: 1px solid var(--js-stroke);
    border-radius: var(--js-radius-sm);
    color: var(--js-fg);
    font: var(--js-type-body);
    min-height: max(var(--js-target-min), var(--js-control-md));
    min-width: 0;
    padding: 0 var(--js-space-2);
    text-overflow: ellipsis;
    width: 100%;
  }
  :global(.js-select option) { background: var(--js-surface-flyout); color: var(--js-fg); }
  :global(.js-select:where(:hover:not(:disabled))) { border-color: var(--js-stroke-accent); }
  :global(.js-select:where(:disabled)) { opacity: 0.5; }
  @media (forced-colors: active) {
    :global(.js-select) { border-color: CanvasText; }
    :global(.js-select:where(:disabled)) { border-color: GrayText; color: GrayText; opacity: 1; }
  }
</style>
