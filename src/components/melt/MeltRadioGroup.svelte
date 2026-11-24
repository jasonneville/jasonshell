<script lang="ts">
  type MeltRadioOption = {
    value: string;
    label: string;
  };

  import { RadioGroup } from 'melt/builders';

  let {
    label = '',
    value = '',
    options = [],
    onChange = () => undefined,
    class: className = ''
  }: {
    label?: string;
    value?: string;
    options?: MeltRadioOption[];
    onChange?: (value: string) => void;
    class?: string;
  } = $props();

  const selectedValue = $derived(options.some((option) => option.value === value) ? value : '');

  const radioGroup = new RadioGroup({
    value: () => selectedValue,
    orientation: 'horizontal',
    loop: true,
    selectWhenFocused: true,
    onValueChange: (nextValue) => {
      if (nextValue) {
        onChange(nextValue);
      }
    }
  });
</script>

<div class={`melt-radio-field ${className}`.trim()}>
  {#if label}
    <label {...radioGroup.label} class="melt-radio-label">{label}</label>
  {/if}
  <input {...radioGroup.hiddenInput} />
  <div {...radioGroup.root} class="melt-radio-group" aria-label={label}>
    {#each options as option (option.value)}
      {@const radioItem = radioGroup.getItem(option.value)}
      <button
        {...radioItem.attrs}
        class="melt-radio-item"
        type="button"
        aria-label={option.label}
      >
        <span>{option.label}</span>
      </button>
    {/each}
  </div>
</div>

<style>
  .melt-radio-field {
    display: grid;
    gap: var(--js-space-1);
    min-width: 0;
  }

  .melt-radio-label {
    color: var(--js-color-text-muted);
    font-size: var(--js-text-caption);
    font-weight: var(--js-weight-semibold);
  }

  .melt-radio-group {
    display: flex;
    flex-wrap: wrap;
    gap: var(--js-space-1-5);
    min-width: 0;
  }

  .melt-radio-item {
    background: var(--js-bg-control);
    border: 1px solid var(--js-color-border);
    border-radius: var(--js-radius-sm);
    color: var(--js-color-text);
    font: inherit;
    font-size: var(--js-text-caption);
    font-weight: var(--js-weight-semibold);
    min-height: max(var(--js-target-min), var(--js-control-md));
    min-width: 0;
    padding: 0 var(--js-space-2);
  }

  .melt-radio-item:hover,
  .melt-radio-item:focus-visible {
    background: var(--js-color-control-hover);
    border-color: var(--js-color-accent-border);
  }

  .melt-radio-item[data-state='checked'] {
    background: var(--js-color-selected);
    border-color: var(--js-color-accent-border);
    color: var(--js-color-text-strong);
  }

  .melt-radio-item span {
    display: block;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
</style>
