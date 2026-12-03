<script lang="ts">
  import { Button } from '../../ui';

  let {
    label,
    busy = false,
    element = $bindable(null),
    onkeep,
    ondiscard,
    onsave,
    onkeydown
  }: {
    /** The command being edited, as the user knows it. */
    label: string;
    /** Saving before the switch: actions are aria-disabled (still focusable, so focus stays in the dialog). */
    busy?: boolean;
    element?: HTMLDivElement | null;
    onkeep: () => void;
    ondiscard: () => void;
    onsave: () => void;
    onkeydown: (event: KeyboardEvent) => void;
  } = $props();
</script>

<!-- The backdrop covers the whole panel (list and editor); clicks on it do nothing. -->
<!-- svelte-ignore a11y_click_events_have_key_events -->
<div class="command-unsaved-backdrop" role="presentation" onclick={(event) => event.stopPropagation()}>
  <div
    bind:this={element}
    class="command-unsaved-dialog"
    role="alertdialog"
    tabindex="-1"
    aria-modal="true"
    aria-labelledby="command-unsaved-title"
    aria-describedby="command-unsaved-message"
    aria-busy={busy}
    {onkeydown}
  >
    <h2 id="command-unsaved-title">Unsaved changes</h2>
    <p id="command-unsaved-message">Your edits to “{label}” have not been saved.</p>
    <div class="command-unsaved-actions">
      <Button size="md" aria-disabled={busy} onclick={onkeep}>Keep editing</Button>
      <Button size="md" variant="danger" aria-disabled={busy} onclick={ondiscard}>Discard</Button>
      <Button size="md" variant="primary" {busy} onclick={onsave}>{busy ? 'Saving…' : 'Save and switch'}</Button>
    </div>
    <p class="command-unsaved-hint">Esc keeps editing.</p>
  </div>
</div>
