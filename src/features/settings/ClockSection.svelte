<script lang="ts">
  import { Input, Switch } from '../../ui';
  import MeltRadioGroup from '../../components/melt/MeltRadioGroup.svelte';
  import type { ShellSettingsController } from './shellSettingsController.svelte';

  let { shell }: { shell: ShellSettingsController } = $props();

  const dateFormatExamples = [
    'EEE, MMM d',
    'EEEE, MMMM d',
    'yyyy-MM-dd',
    'MM/dd/yyyy'
  ];
  const dateFormatOptions = dateFormatExamples.map((format) => ({ value: format, label: format }));
</script>

<section class="settings-section" aria-labelledby="clock-heading">
  <h2 id="clock-heading">Clock</h2>
  <Input
    label="Date format"
    value={shell.preferences.dateFormat}
    maxlength={64}
    spellcheck="false"
    aria-describedby="date-format-help"
    oninput={shell.handleDateFormatInput}
    onblur={shell.flushPreferences}
  />
  <p id="date-format-help" class="settings-help">
    Tokens: yyyy, yy, MMMM, MMM, MM, M, dd, d, EEEE, EEE
  </p>
  <MeltRadioGroup
    class="date-format-presets"
    label="Date format examples"
    value={shell.preferences.dateFormat}
    options={dateFormatOptions}
    onChange={(dateFormat) => shell.updatePreferences({ dateFormat })}
  />
  <div class="settings-toggle-grid two">
    <Switch semantics="toggle"
      checked={shell.preferences.use24HourTime}
      label="24-hour time"
      onchange={(use24HourTime) => shell.updatePreferences({ use24HourTime })}
    />
    <Switch semantics="toggle"
      checked={shell.preferences.showSeconds}
      label="Show seconds"
      onchange={(showSeconds) => shell.updatePreferences({ showSeconds })}
    />
  </div>
  <div class="settings-preview" aria-label="Clock preview">
    <strong>{shell.timePreview}</strong>
    <span>{shell.datePreview}</span>
  </div>
</section>
