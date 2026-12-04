<script lang="ts">
  import { untrack } from 'svelte';
  import { Button } from '../../../ui';
  import type { ShellSettings } from '../../../lib/settings';
  import { stateFeed } from '../../../lib/stateFeed.svelte';
  import { isOnboardingComplete } from '../../onboarding/onboarding';
  import SettingsPage from '../frame/SettingsPage.svelte';
  import type { HotkeyController } from '../hotkeyController.svelte';
  import type { SettingsPageId } from '../settingsPages';
  import type { ShellSettingsController } from '../shellSettingsController.svelte';
  import ShortcutCheatSheet from '../welcome/ShortcutCheatSheet.svelte';
  import WelcomeTour from '../welcome/WelcomeTour.svelte';

  // "Get started" (PRD-55): the first-run tour, a pointer to speech setup and the live shortcut cheat sheet.
  let { shell, hotkeys, active, onopenpage }: {
    shell: ShellSettingsController;
    hotkeys: HotkeyController;
    active: boolean;
    onopenpage: (id: SettingsPageId) => void;
  } = $props();

  const completed = $derived(isOnboardingComplete(shell.preferences));

  // The shortcuts in effect come straight from the Rust `settings` feed: the Shortcuts editor deliberately keeps its
  // own copy steady while it is open, but the tour and the cheat sheet must follow a rebinding made anywhere.
  // While the page is hidden it keeps what it last showed and does no work; it catches up when shown.
  const settingsFeed = stateFeed('settings');
  const current = $derived(settingsFeed.value ?? shell.shellSettings);
  let frozen = $state.raw<ShellSettings | null>(null);
  $effect(() => {
    if (active) frozen = current;
  });
  // Never shown yet: the controller's copy (its shortcuts stay steady after load), not the live feed.
  const live = $derived(active ? current : (frozen ?? shell.shellSettings));

  // A changed binding re-reads the native registration status, so Active/Inactive stays truthful.
  let statusStale = false;
  $effect(() => {
    if (active && statusStale) {
      statusStale = false;
      void hotkeys.refreshStatus();
    }
  });

  // Subscribe once per mount: untracked, so feed state read while starting can never re-run (and re-subscribe) it.
  $effect(() => untrack(() => {
    let seen = '';
    const stop = settingsFeed.onSnapshot((settings) => {
      const next = JSON.stringify([settings.hotkeys, settings.customHotkeys ?? []]);
      if (seen && next !== seen) {
        if (active) void hotkeys.refreshStatus();
        else statusStale = true;
      }
      seen = next;
    });
    const release = settingsFeed.start();
    return () => {
      stop();
      release();
    };
  }));
</script>

<SettingsPage id="welcome" label="Get started" {active}>
  <p class="welcome-lede">A one-minute look at what JasonShell does, and the shortcuts that reach it.</p>

  <WelcomeTour hotkeys={live.hotkeys} {completed} />

  <div class="welcome-callout">
    <div class="welcome-callout-copy">
      <p class="welcome-callout-title">Voice input</p>
      <p class="welcome-callout-help">Dictation and voice commands need a speech model. Install one on the Speech page.</p>
    </div>
    <Button onclick={() => onopenpage('speech')}>Set up speech</Button>
  </div>

  <ShortcutCheatSheet settings={live} {hotkeys} />
</SettingsPage>

<style>
  .welcome-lede {
    color: var(--js-fg-muted);
    font: var(--js-type-body);
    margin: 0;
  }

  .welcome-callout {
    align-items: center;
    background: var(--js-color-surface-overlay);
    border: 1px solid var(--js-color-border-soft);
    border-radius: var(--js-radius-md);
    display: flex;
    flex-wrap: wrap;
    gap: var(--js-space-3);
    justify-content: space-between;
    padding: var(--js-space-3) var(--js-space-4);
  }

  .welcome-callout-copy {
    display: grid;
    flex: 1 1 14rem;
    gap: var(--js-space-0-5);
    min-width: 0;
  }

  .welcome-callout-copy p {
    margin: 0;
  }

  .welcome-callout-title {
    color: var(--js-fg-strong);
    font: var(--js-type-body-strong);
  }

  .welcome-callout-help {
    color: var(--js-fg-muted);
    font: var(--js-type-caption);
  }
</style>
