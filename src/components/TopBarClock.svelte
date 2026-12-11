<script lang="ts">
  import {
    addShellPreferencesChangeListener,
    formatShellDate,
    formatShellTime,
    getInitialShellPreferences
  } from '../lib/shellPreferences';
  import MeltActionButton from './melt/MeltActionButton.svelte';

  let { open, ontoggle, onwarm }: {
    open: boolean;
    ontoggle: (target: EventTarget | null) => void;
    /** Pointer or focus reached the button: the calendar window may be built ahead of the click. */
    onwarm?: () => void;
  } = $props();

  let now = $state(new Date());
  let preferences = $state.raw(getInitialShellPreferences());
  const shellTime = $derived(formatShellTime(now, preferences));
  const shellDate = $derived(formatShellDate(now, preferences.dateFormat));

  $effect(() => {
    const timer = window.setInterval(() => {
      now = new Date();
    }, 1_000);
    const stopPreferences = addShellPreferencesChangeListener((next) => {
      preferences = next;
    });
    return () => {
      window.clearInterval(timer);
      stopPreferences();
    };
  });
</script>

<div class="time-control">
  <MeltActionButton
    class="time-pill"
    ariaLabel={`Open calendar. Current time ${shellTime} on ${shellDate}`}
    ariaHaspopup="dialog"
    ariaExpanded={open}
    ariaControls="calendar-panel"
    tooltip="Calendar"
    onPointerEnter={() => onwarm?.()}
    onFocus={() => onwarm?.()}
    onClick={(event) => ontoggle(event.currentTarget)}
  >
    <strong>{shellTime} {shellDate}</strong>
  </MeltActionButton>
</div>
