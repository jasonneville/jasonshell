<script lang="ts">
  import type { ComponentProps, Snippet } from 'svelte';
  import { Switch } from '../../../ui';

  // Fluent row card: the label leads, the switch sits at the trailing edge and the whole row toggles.
  // The description below is wired to the switch with aria-describedby.
  type Props = Omit<ComponentProps<typeof Switch>, 'children' | 'class' | 'aria-describedby'> & {
    description?: Snippet;
  };
  let { description, checked = false, ...rest }: Props = $props();
  const uid = $props.id();
</script>

<div class="switch-card">
  <Switch {...rest} {checked} class="switch-card-switch" aria-describedby={description ? `${uid}-help` : undefined} />
  {#if description}<p id={`${uid}-help`} class="switch-card-help">{@render description()}</p>{/if}
</div>

<style>
  .switch-card {
    background: var(--js-color-surface-overlay);
    border: 1px solid var(--js-color-border-soft);
    border-radius: var(--js-radius-md);
    display: grid;
    gap: var(--js-space-0-5);
    min-width: 0;
    padding: var(--js-space-2) var(--js-space-3);
  }

  .switch-card :global(.switch-card-switch) {
    flex-direction: row-reverse;
    justify-content: space-between;
    width: 100%;
  }

  .switch-card :global(.switch-card-switch .js-switch__label) {
    color: var(--js-fg-strong);
    font: var(--js-type-body-strong);
  }

  .switch-card-help {
    color: var(--js-fg-muted);
    font: var(--js-type-caption);
    margin: 0;
    padding: 0 var(--js-space-1) var(--js-space-1);
  }

  .switch-card-help :global(code) {
    color: var(--js-fg);
    font-family: var(--js-font-mono);
    font-size: var(--js-text-caption);
    overflow-wrap: anywhere;
    user-select: text;
  }
</style>
