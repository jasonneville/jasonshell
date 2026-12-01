<script lang="ts">
  import { Switch } from '../../ui';
  import SettingsExpander from './pages-ui/SettingsExpander.svelte';
  import type { ShellSettingsController } from './shellSettingsController.svelte';

  let { shell }: { shell: ShellSettingsController } = $props();

  const locks = $derived([
    shell.shellSettings.ui.lockTopBarHeight && 'Top locked',
    shell.shellSettings.ui.lockBottomBarHeight && 'Bottom locked'
  ].filter(Boolean).join(' · ') || 'Both bars can be resized');
</script>

<SettingsExpander title="Shell bars" summary={locks} icon="sliders">
  <div class="shell-bar-locks">
    <Switch
      class="shell-bar-lock"
      data-setting-id="bars-clock.lock-top-bar"
      checked={shell.shellSettings.ui.lockTopBarHeight}
      label="Lock top bar"
      onchange={(lockTopBarHeight) => shell.updateShellBarLock('top', lockTopBarHeight)}
    />
    <Switch
      class="shell-bar-lock"
      data-setting-id="bars-clock.lock-bottom-bar"
      checked={shell.shellSettings.ui.lockBottomBarHeight}
      label="Lock bottom bar"
      onchange={(lockBottomBarHeight) => shell.updateShellBarLock('bottom', lockBottomBarHeight)}
    />
  </div>
  <p class="shell-bar-help">A locked bar keeps its height fixed.</p>
</SettingsExpander>

<style>
  .shell-bar-locks {
    display: grid;
    gap: var(--js-space-1);
  }

  .shell-bar-locks :global(.shell-bar-lock) {
    flex-direction: row-reverse;
    justify-content: space-between;
    width: 100%;
  }

  .shell-bar-help {
    color: var(--js-fg-muted);
    font: var(--js-type-caption);
    margin: 0;
  }
</style>
