<script lang="ts">
  import { Switch } from '../../ui';
  import type { ShellSettingsController } from './shellSettingsController.svelte';

  let { shell }: { shell: ShellSettingsController } = $props();
</script>

<section class="settings-section" aria-labelledby="shell-bars-heading">
  <h2 id="shell-bars-heading">Shell bars</h2>
  <div class="settings-toggle-grid two">
    <Switch semantics="toggle"
      checked={shell.shellSettings.ui.lockTopBarHeight}
      label="Lock top bar"
      onchange={(lockTopBarHeight) => shell.updateShellBarLock('top', lockTopBarHeight)}
    />
    <Switch semantics="toggle"
      checked={shell.shellSettings.ui.lockBottomBarHeight}
      label="Lock bottom bar"
      onchange={(lockBottomBarHeight) => shell.updateShellBarLock('bottom', lockBottomBarHeight)}
    />
  </div>
</section>
