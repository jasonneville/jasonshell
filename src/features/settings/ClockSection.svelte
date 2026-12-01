<script lang="ts">
  import { Input } from '../../ui';
  import MeltRadioGroup from '../../components/melt/MeltRadioGroup.svelte';
  import SettingsExpander from './pages-ui/SettingsExpander.svelte';
  import SettingsSwitchCard from './pages-ui/SettingsSwitchCard.svelte';
  import type { ShellSettingsController } from './shellSettingsController.svelte';

  let { shell }: { shell: ShellSettingsController } = $props();

  const dateFormatExamples = [
    'EEE, MMM d',
    'EEEE, MMMM d',
    'yyyy-MM-dd',
    'MM/dd/yyyy'
  ];
  const dateFormatOptions = dateFormatExamples.map((format) => ({ value: format, label: format }));
  const DATE_FORMAT_MAX = 64;
  const TOKENS: readonly { token: string; meaning: string }[] = [
    { token: 'yyyy', meaning: 'Year, 4 digits' },
    { token: 'yy', meaning: 'Year, 2 digits' },
    { token: 'MMMM', meaning: 'Month name' },
    { token: 'MMM', meaning: 'Short month name' },
    { token: 'MM', meaning: 'Month, 2 digits' },
    { token: 'M', meaning: 'Month number' },
    { token: 'dd', meaning: 'Day, 2 digits' },
    { token: 'd', meaning: 'Day number' },
    { token: 'EEEE', meaning: 'Weekday name' },
    { token: 'EEE', meaning: 'Short weekday name' }
  ];

  const dateFormat = $derived(shell.preferences.dateFormat);

  // Same preference path as typing: send any pending typed edit first, then save the appended format.
  function insertToken(token: string) {
    shell.flushPreferences();
    const next = `${shell.preferences.dateFormat}${token}`;
    if (next.length > DATE_FORMAT_MAX) return;
    shell.updatePreferences({ dateFormat: next });
  }
</script>

<div class="clock-hero">
  <div class="clock-hero-copy">
    <p class="clock-hero-title">Top bar clock</p>
    <p class="clock-help">How the clock reads with your current settings.</p>
  </div>
  <div class="clock-hero-preview" role="group" aria-label="Clock preview">
    <strong>{shell.timePreview}</strong>
    <span>{shell.datePreview}</span>
  </div>
</div>

<SettingsExpander title="Date format" summary={dateFormat || 'Not set'} icon="clock" mono>
  <div data-setting-id="bars-clock.date-format-examples">
    <MeltRadioGroup
      class="date-format-presets"
      label="Date format examples"
      value={dateFormat}
      options={dateFormatOptions}
      onChange={(next) => shell.updatePreferences({ dateFormat: next })}
    />
  </div>
  <div class="date-format-field">
    <Input
      label="Date format"
      data-setting-id="bars-clock.date-format"
      value={dateFormat}
      maxlength={DATE_FORMAT_MAX}
      spellcheck="false"
      mono
      aria-describedby="date-format-help"
      oninput={shell.handleDateFormatInput}
      onblur={shell.flushPreferences}
    />
  </div>
  <p id="date-format-help" class="clock-help">Type a pattern or add tokens. Other characters show as typed.</p>
  <div class="token-chips" role="group" aria-label="Date format tokens">
    {#each TOKENS as { token, meaning } (token)}
      <button
        type="button"
        class="token-chip"
        aria-label={`Insert ${token}`}
        title={meaning}
        disabled={dateFormat.length + token.length > DATE_FORMAT_MAX}
        onclick={() => insertToken(token)}
      >{token}</button>
    {/each}
  </div>
</SettingsExpander>

<SettingsSwitchCard
  data-setting-id="bars-clock.24-hour-time"
  checked={shell.preferences.use24HourTime}
  label="24-hour time"
  onchange={(use24HourTime) => shell.updatePreferences({ use24HourTime })}
>
  {#snippet description()}14:32 instead of 2:32 PM.{/snippet}
</SettingsSwitchCard>
<SettingsSwitchCard
  data-setting-id="bars-clock.show-seconds"
  checked={shell.preferences.showSeconds}
  label="Show seconds"
  onchange={(showSeconds) => shell.updatePreferences({ showSeconds })}
>
  {#snippet description()}Adds seconds to the top bar clock.{/snippet}
</SettingsSwitchCard>

<style>
  .clock-hero {
    align-items: center;
    background: var(--js-color-surface-overlay);
    border: 1px solid var(--js-color-border-soft);
    border-radius: var(--js-radius-lg);
    display: flex;
    flex-wrap: wrap;
    gap: var(--js-space-4);
    justify-content: space-between;
    padding: var(--js-space-4);
  }

  .clock-hero-copy {
    display: grid;
    flex: 1 1 10rem;
    gap: var(--js-space-1);
    min-width: 0;
  }

  .clock-hero-copy p {
    margin: 0;
  }

  .clock-hero-title {
    color: var(--js-fg-strong);
    font: var(--js-type-body-strong);
  }

  .clock-help {
    color: var(--js-fg-muted);
    font: var(--js-type-caption);
    margin: 0;
  }

  /* A slice of the top bar: the clock sits at its trailing edge. */
  .clock-hero-preview {
    align-items: flex-end;
    background: var(--js-surface-sunken);
    border: 1px solid var(--js-color-border-soft);
    border-radius: var(--js-radius-md);
    display: flex;
    flex: 2 1 14rem;
    flex-direction: column;
    gap: var(--js-space-0-5);
    min-width: 0;
    padding: var(--js-space-3) var(--js-space-4);
  }

  .clock-hero-preview strong {
    color: var(--js-fg-strong);
    font: var(--js-type-display);
    font-variant-numeric: tabular-nums;
    overflow-wrap: anywhere;
  }

  .clock-hero-preview span {
    color: var(--js-fg-muted);
    font: var(--js-type-body);
    overflow-wrap: anywhere;
    text-align: right;
  }

  .date-format-field {
    max-width: 20rem;
  }

  .token-chips {
    display: flex;
    flex-wrap: wrap;
    gap: var(--js-space-1-5);
  }

  .token-chip {
    background: var(--js-fill-control);
    border: 1px solid var(--js-stroke-soft);
    border-radius: var(--js-radius-full);
    color: var(--js-fg);
    font: var(--js-type-caption);
    font-family: var(--js-font-mono);
    min-height: var(--js-target-min);
    min-width: var(--js-target-min);
    padding: 0 var(--js-space-2);
  }

  .token-chip:hover:not(:disabled) {
    background: var(--js-fill-hover);
    border-color: var(--js-stroke-accent);
    color: var(--js-fg-on-hover);
  }

  .token-chip:active:not(:disabled) {
    background: var(--js-fill-pressed);
  }

  .token-chip:focus-visible {
    outline: 2px solid var(--js-stroke-focus);
    outline-offset: 1px;
  }

  .token-chip:disabled {
    cursor: default;
    opacity: 0.5;
  }

  @media (forced-colors: active) {
    .token-chip { border-color: ButtonText; }
    .token-chip:disabled { color: GrayText; opacity: 1; }
  }
</style>
