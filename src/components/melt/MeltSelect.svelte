<script lang="ts">
  type MeltSelectOption = {
    value: string;
    label: string;
  };

  import { Select } from 'melt/builders';

  let {
    label = '',
    value = '',
    options = [],
    placeholder = 'Select',
    restoreFocusOnClose = true,
    id,
    disabled = false,
    ariaLabel,
    ariaDescribedby,
    onChange = () => undefined,
    class: className = ''
  }: {
    label?: string;
    value?: string;
    options?: MeltSelectOption[];
    placeholder?: string;
    restoreFocusOnClose?: boolean;
    id?: string;
    disabled?: boolean;
    ariaLabel?: string;
    ariaDescribedby?: string;
    onChange?: (value: string) => void;
    class?: string;
  } = $props();

  const select = new Select<string>({
    value: () => value,
    onValueChange: (nextValue) => {
      if (typeof nextValue === 'string') {
        onChange(nextValue);
      }
    },
    sameWidth: true,
    focus: { onClose: () => restoreFocusOnClose ? undefined : null },
    scrollAlignment: 'nearest'
  });
  // The builder looks its own trigger up by id, so a caller id must replace it there.
  if (id) select.ids = { ...select.ids, trigger: id };

  const selectedLabel = $derived(options.find((option) => option.value === value)?.label ?? placeholder);
</script>

<div class={`melt-select-field ${className}`.trim()}>
  {#if label}
    <label {...select.label} class="melt-select-label">{label}</label>
  {/if}
  <button {...select.trigger} class="melt-select-trigger" type="button" {disabled} aria-label={ariaLabel || label || placeholder} aria-describedby={ariaDescribedby}>
    <span>{selectedLabel}</span>
    <span class="melt-select-caret" aria-hidden="true"></span>
  </button>
  <div {...select.content} class="melt-select-content">
    {#each options as option (option.value)}
      <div
        {...select.getOption(option.value, option.label)}
        id={select.getOptionId(option.value)}
        class="melt-select-option"
      >
        <span>{option.label}</span>
        {#if option.value === value}
          <span aria-hidden="true">✓</span>
        {/if}
      </div>
    {/each}
  </div>
</div>

<style>
  .melt-select-field {
    display: grid;
    gap: var(--js-space-1);
    min-width: 0;
  }

  .melt-select-label {
    color: var(--js-color-text-muted);
    font-size: var(--js-text-caption);
    font-weight: var(--js-weight-semibold);
  }

  .melt-select-trigger {
    align-items: center;
    background: var(--js-color-surface-sunken);
    border: 1px solid var(--js-color-border);
    border-radius: var(--js-radius-sm);
    color: var(--js-color-text);
    display: inline-flex;
    font: inherit;
    font-size: var(--js-text-body);
    justify-content: space-between;
    min-height: max(var(--js-target-min), var(--js-control-md));
    min-width: 0;
    padding: 0 var(--js-space-2);
    text-align: left;
    width: 100%;
  }

  .melt-select-trigger:disabled {
    cursor: default;
    opacity: 0.5;
  }

  .melt-select-trigger:hover:not(:disabled),
  .melt-select-trigger[data-open] {
    background: var(--js-color-control-hover);
    border-color: var(--js-color-accent-border);
  }

  .melt-select-trigger span:first-child {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .melt-select-caret {
    color: var(--js-color-text-muted);
    display: inline-flex;
    flex: 0 0 auto;
    margin-left: var(--js-space-2);
  }

  .melt-select-caret::before {
    background: currentColor;
    content: '';
    height: 6px;
    mask: url("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 10 6'%3E%3Cpath d='m1 1 4 4 4-4' fill='none' stroke='black' stroke-width='1.5' stroke-linecap='round' stroke-linejoin='round'/%3E%3C/svg%3E") center / contain no-repeat;
    width: 10px;
  }

  .melt-select-content {
    background: var(--js-surface-flyout);
    border: 1px solid var(--js-color-border);
    border-radius: var(--js-radius-md);
    box-shadow: var(--js-elevation-2);
    color: var(--js-color-text);
    display: grid;
    gap: var(--js-space-0-5);
    margin: 0;
    max-height: min(16rem, var(--melt-popover-available-height, 16rem));
    min-width: var(--melt-invoker-width, 12rem);
    overflow: auto;
    padding: var(--js-space-1);
    z-index: var(--js-z-popover);
  }

  .melt-select-content:not([data-open]) {
    display: none;
  }

  .melt-select-option {
    align-items: center;
    border-radius: var(--js-radius-sm);
    color: var(--js-color-text);
    display: flex;
    font-size: var(--js-text-body);
    gap: var(--js-space-2);
    justify-content: space-between;
    min-height: max(var(--js-target-min), var(--js-control-md));
    padding: 0 var(--js-space-2);
  }

  .melt-select-option[data-highlighted],
  .melt-select-option:hover {
    background: var(--js-color-control-hover);
  }

  .melt-select-option[aria-selected='true'] {
    background: var(--js-color-selected);
    color: var(--js-color-text-strong);
  }
</style>
