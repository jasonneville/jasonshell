<script lang="ts">
  import { tick } from 'svelte';
  import type { Attachment } from 'svelte/attachments';
  import { Button, InlineStatus } from '../../../ui';
  import { patchShellPreferences } from '../../../lib/shellPreferences';
  import type { StandardHotkeyAction, StandardHotkeySettings } from '../../../lib/settings';
  import { ONBOARDING_VERSION } from '../../onboarding/onboarding';
  import KeyChord from './KeyChord.svelte';

  // The seven-step first-run tour (PRD-55). Walking the steps saves nothing; only Skip tour and Finish record
  // completion, through the same preference lane as every other UI preference. Replay restarts at step 1 and never
  // clears completion.
  let { hotkeys, completed }: { hotkeys: StandardHotkeySettings; completed: boolean } = $props();

  const STEPS = ['The bars', 'Search', 'Stack Browser', 'Quick Commands & terminal', 'Speech', 'Snipping', 'Settings'] as const;
  const LAST = STEPS.length - 1;

  let step = $state(0);
  let saving = $state(false);
  let outcome = $state<'saved' | 'failed' | null>(null);
  let backButton = $state<HTMLButtonElement | null>(null);
  let nextButton = $state<HTMLButtonElement | null>(null);
  let pendingAction = $state<'skip' | 'finish' | null>(null);

  const isLast = $derived(step === LAST);

  /** Back to step 1, for the Replay button and a settings-search jump to "Replay the tour". */
  function replay() {
    step = 0;
    outcome = null;
  }

  function next() {
    // On the last step the same button is Finish, so keyboard focus never has to move.
    if (isLast) void complete('finish');
    else step += 1;
  }

  async function back() {
    if (step === 0) return;
    const hadFocus = document.activeElement === backButton;
    step -= 1;
    // Back is disabled on step 1: hand focus to Next instead of letting it fall to the page.
    if (step === 0 && hadFocus) {
      await tick();
      nextButton?.focus();
    }
  }

  async function complete(action: 'skip' | 'finish') {
    if (saving) return;
    // Replaying an already completed tour has nothing new to save.
    if (completed) {
      outcome = 'saved';
      return;
    }
    saving = true;
    pendingAction = action;
    outcome = null;
    try {
      await patchShellPreferences({ onboarding: { completedVersion: ONBOARDING_VERSION } });
      outcome = 'saved';
    } catch (error) {
      console.error('Failed to save tour completion', error);
      outcome = 'failed';
    } finally {
      saving = false;
    }
  }

  // A settings-search jump marks the replay row as highlighted: restart the tour then (as the expander opens itself).
  // Coupling: this relies on SettingsPanelSurface.revealSetting setting `data-highlighted="true"` on the
  // `[data-setting-id="welcome.replay-tour"]` row; if that contract changes, replay-by-search breaks.
  const replayOnJump: Attachment<HTMLElement> = (row) => {
    const observer = new MutationObserver(() => {
      if (row.getAttribute('data-highlighted') === 'true') replay();
    });
    observer.observe(row, { attributes: true, attributeFilter: ['data-highlighted'] });
    return () => observer.disconnect();
  };
</script>

{#snippet key(action: StandardHotkeyAction)}<KeyChord binding={hotkeys[action] ?? ''} unset="no shortcut set" />{/snippet}

<div class="tour">
  <section class="tour-main" aria-label="Quick tour">
    <div class="tour-head">
      <p class="tour-title" aria-hidden="true">Quick tour</p>
      <p class="tour-count" role="status" aria-live="polite" aria-atomic="true">Step {step + 1} of {STEPS.length}<span class="settings-visually-hidden">: {STEPS[step]}</span></p>
    </div>
    <ol class="tour-progress" aria-hidden="true">
      {#each STEPS as label, index (label)}
        <li class={['tour-dot', index === step && 'current', index < step && 'done']}></li>
      {/each}
    </ol>

    <div class="tour-step">
      <h3>{STEPS[step]}</h3>
      {#if step === 0}
        <p>The top bar holds Settings, the Stack Browser, your pinned folders, quick controls, the clock and Search. The bottom bar shows your taskbar pins and open windows.</p>
        <p>Drag the edge of a bar to resize it, or lock its height in Bars &amp; clock.</p>
      {:else if step === 1}
        <p>Press {@render key('search')} to find apps, windows, folders, settings and saved Quick Commands. Type a sum to calculate it or a URL to open it; the last row searches the web.</p>
        <p>Press <KeyChord binding="Ctrl+K" /> on a result to see its actions, such as opening the file location or copying the path.</p>
      {:else if step === 2}
        <p>Press {@render key('stackBrowser')} or the folder button in the top bar to browse folders and Git repositories, with live Git status.</p>
        <p>Pin folders you use often to the top bar for one-click access.</p>
      {:else if step === 3}
        <p>Quick Commands ({@render key('quickCommands')}) keeps the commands you run often, with a live transcript and the history of earlier runs.</p>
        <p>The terminal ({@render key('terminal')}) stays open in the background with tabs and split panes.</p>
      {:else if step === 4}
        <p>Press {@render key('speechTranscription')} or the microphone in the top bar to dictate. Press it again to stop, and the text is pasted where you were typing.</p>
        <p>Dictation needs a speech model first: use <strong>Set up speech</strong> below.</p>
      {:else if step === 5}
        <p>Press {@render key('snipping')} or the crop button in the top bar, then drag over any part of the screen. The snip is copied to the clipboard right away.</p>
        <p>The preview lets you copy it again, save it as a PNG or dismiss it.</p>
      {:else}
        <p>Press {@render key('settings')} or the gear at the left end of the top bar to open Settings. In Settings, <KeyChord binding="Ctrl+F" /> or <KeyChord binding="/" /> finds any setting.</p>
        <p>Change any shortcut on the Shortcuts page. The cheat sheet below always shows the ones in effect.</p>
      {/if}
    </div>

    <div class="tour-actions">
      <Button variant="ghost" busy={saving && pendingAction === 'skip'} onclick={() => void complete('skip')}>Skip tour</Button>
      <span class="tour-nav">
        <Button bind:element={backButton} disabled={step === 0} onclick={() => void back()}>Back</Button>
        <Button variant="primary" bind:element={nextButton} busy={saving && pendingAction === 'finish'} onclick={next}>{isLast ? 'Finish' : 'Next'}</Button>
      </span>
    </div>
  </section>

  <!-- Outside the tour region: the region's one status is the step indicator. -->
  {#if outcome === 'failed'}
    <InlineStatus tone="error">Couldn't save that the tour is done. Try again.</InlineStatus>
  {:else if outcome === 'saved'}
    <InlineStatus tone="success">You're all set. Replay the tour any time from this page.</InlineStatus>
  {/if}

  <div class="tour-replay" data-setting-id="welcome.replay-tour" {@attach replayOnJump}>
    <span class="tour-replay-text">Want a refresher later?</span>
    <Button variant="ghost" size="sm" onclick={replay}>Replay the tour</Button>
  </div>
</div>

<style>
  .tour {
    background: var(--js-color-surface-overlay);
    border: 1px solid var(--js-color-border-soft);
    border-radius: var(--js-radius-lg);
    display: grid;
    gap: var(--js-space-3);
    min-width: 0;
    padding: var(--js-space-4);
  }

  .tour-main {
    display: grid;
    gap: inherit;
    min-width: 0;
  }

  .tour-head {
    align-items: baseline;
    display: flex;
    flex-wrap: wrap;
    gap: var(--js-space-2);
    justify-content: space-between;
  }

  .tour-head p {
    margin: 0;
  }

  .tour-title {
    color: var(--js-fg-strong);
    font: var(--js-type-body-strong);
  }

  .tour-count {
    color: var(--js-fg-muted);
    font: var(--js-type-caption);
    font-variant-numeric: tabular-nums;
  }

  .tour-progress {
    display: grid;
    gap: var(--js-space-1);
    grid-template-columns: repeat(7, minmax(0, 1fr));
    list-style: none;
    margin: 0;
    padding: 0;
  }

  .tour-dot {
    background: var(--js-stroke);
    border-radius: var(--js-radius-full);
    height: var(--js-space-1);
    transition: background-color var(--js-duration-normal) var(--js-ease-standard);
  }

  .tour-dot.done {
    background: var(--js-stroke-accent);
  }

  .tour-dot.current {
    background: var(--js-fill-accent);
  }

  .tour-step {
    background: var(--js-surface-sunken);
    border: 1px solid var(--js-color-border-soft);
    border-radius: var(--js-radius-md);
    display: grid;
    gap: var(--js-space-2);
    min-height: 8.5rem;
    min-width: 0;
    padding: var(--js-space-3) var(--js-space-4);
  }

  .tour-step h3 {
    color: var(--js-fg-strong);
    font: var(--js-type-subtitle);
    margin: 0;
  }

  .tour-step p {
    color: var(--js-fg);
    font: var(--js-type-body);
    margin: 0;
    overflow-wrap: anywhere;
  }

  .tour-actions {
    align-items: center;
    display: flex;
    flex-wrap: wrap;
    gap: var(--js-space-2);
    justify-content: space-between;
  }

  .tour-nav {
    display: flex;
    gap: var(--js-space-2);
    margin-inline-start: auto;
  }

  .tour-replay {
    align-items: center;
    border-top: 1px solid var(--js-color-border-soft);
    display: flex;
    flex-wrap: wrap;
    gap: var(--js-space-2);
    justify-content: space-between;
    padding-top: var(--js-space-2);
  }

  .tour-replay-text {
    color: var(--js-fg-muted);
    font: var(--js-type-caption);
  }

  :global([data-shell-density='compact']) .tour {
    gap: var(--js-space-2);
    padding: var(--js-space-3);
  }

  :global([data-shell-density='compact']) .tour-step {
    min-height: 0;
    padding: var(--js-space-2) var(--js-space-3);
  }

  @media (forced-colors: active) {
    .tour-dot { background: GrayText; }
    .tour-dot.done,
    .tour-dot.current { background: Highlight; }
  }
</style>
