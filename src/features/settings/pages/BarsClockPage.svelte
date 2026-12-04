<script lang="ts">
  import { Switch } from '../../../ui';
  import type { TopBarWidgetKey } from '../../../lib/shellPreferences';
  import ClockSection from '../ClockSection.svelte';
  import ShellBarsSection from '../ShellBarsSection.svelte';
  import SettingsPage from '../frame/SettingsPage.svelte';
  import SettingsExpander from '../pages-ui/SettingsExpander.svelte';
  import type { ShellSettingsController } from '../shellSettingsController.svelte';

  let { shell, active }: { shell: ShellSettingsController; active: boolean } = $props();

  // PRD-34: one switch per top-bar status widget. Each switch saves only its own flag, merged over the current
  // widgets (the same path as the settings-search inline toggle).
  const TOP_BAR_WIDGETS: readonly { key: TopBarWidgetKey; label: string }[] = [
    { key: 'battery', label: 'Battery' },
    { key: 'network', label: 'Network' },
    { key: 'cpu', label: 'CPU' },
    { key: 'memory', label: 'Memory' },
    { key: 'disk', label: 'Disk' }
  ];

  const widgets = $derived(shell.preferences.topBarWidgets);
  const widgetSummary = $derived([
    ...(shell.preferences.mediaWidget ? ['Now playing'] : []),
    ...TOP_BAR_WIDGETS.filter(({ key }) => widgets[key]).map(({ label }) => label)
  ].join(' · ') || 'All hidden');

  function setWidget(key: TopBarWidgetKey, value: boolean) {
    shell.updatePreferences({ topBarWidgets: { ...shell.preferences.topBarWidgets, [key]: value } });
  }
</script>

<SettingsPage id="bars-clock" label="Bars & clock" {active}>
  <ClockSection {shell} />
  <SettingsExpander title="Top bar widgets" summary={widgetSummary} icon="sliders">
    <div class="top-bar-widget-switches" role="group" aria-label="Top bar widgets">
      {#each TOP_BAR_WIDGETS as { key, label } (key)}
        <Switch
          class="top-bar-widget-switch"
          data-setting-id={`bars-clock.widget-${key}`}
          checked={widgets[key]}
          {label}
          onchange={(value) => setWidget(key, value)}
        />
      {/each}
    </div>
    <p class="top-bar-widget-help">Shown between the bar buttons and the clock. CPU, memory and disk open the Process Manager.</p>
    <div class="top-bar-widget-switches">
      <Switch
        class="top-bar-widget-switch"
        data-setting-id="bars-clock.widget-media"
        checked={shell.preferences.mediaWidget}
        label="Now playing"
        aria-describedby="media-widget-help"
        onchange={(mediaWidget) => shell.updatePreferences({ mediaWidget })}
      />
    </div>
    <p id="media-widget-help" class="top-bar-widget-help">The track playing in Spotify, a browser or another media app, with previous, play or pause, and next.</p>
  </SettingsExpander>
  <ShellBarsSection {shell} />
</SettingsPage>

<style>
  .top-bar-widget-switches {
    display: grid;
    gap: var(--js-space-1);
  }

  .top-bar-widget-switches :global(.top-bar-widget-switch) {
    flex-direction: row-reverse;
    justify-content: space-between;
    width: 100%;
  }

  .top-bar-widget-help {
    color: var(--js-fg-muted);
    font: var(--js-type-caption);
    margin: 0;
  }
</style>
