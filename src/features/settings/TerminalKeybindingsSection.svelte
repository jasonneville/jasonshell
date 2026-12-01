<script lang="ts">
  import { createSubscriber } from 'svelte/reactivity';
  import { Button } from '../../ui';
  import { uiState } from '../../lib/uiState';
  import {
    TERMINAL_KEYBINDING_DEFINITIONS,
    DEFAULT_TERMINAL_KEYBINDINGS,
    chordFromKeyboardEvent,
    formatTerminalChord,
    normalizeTerminalKeybindings,
    terminalKeybindingForChord,
    terminalKeybindingOverrides,
    validateTerminalChord,
    type TerminalKeybindingId,
    type TerminalKeybindings
  } from '../terminal/terminalKeybindings';
  import type { ShellSettingsController } from './shellSettingsController.svelte';

  let { shell }: { shell: ShellSettingsController } = $props();

  // Editing before Rust confirms the stored preferences would save overrides computed from the first-paint
  // cache and could drop real ones, so the editor appears once the first snapshot has arrived.
  const followSnapshots = createSubscriber((update) => uiState().subscribe(update));
  const ready = $derived.by(() => {
    followSnapshots();
    return uiState().snapshot !== null;
  });
  // The client retries the first snapshot for several seconds; past that, say so instead of loading forever.
  let slow = $state(false);
  $effect(() => {
    const timer = setTimeout(() => { slow = true; }, 10_000);
    return () => clearTimeout(timer);
  });

  const bindings = $derived(normalizeTerminalKeybindings(shell.preferences.terminalKeybindings));
  const labelFor = (id: TerminalKeybindingId) => TERMINAL_KEYBINDING_DEFINITIONS.find((definition) => definition.id === id)?.label ?? id;
  const display = (chord: string) => (chord ? formatTerminalChord(chord) : 'Unbound');

  let recording = $state<TerminalKeybindingId | null>(null);
  let error = $state('');
  let notice = $state('');
  let region = $state<HTMLElement | null>(null);

  function save(next: TerminalKeybindings) {
    shell.updatePreferences({ terminalKeybindings: terminalKeybindingOverrides(next) });
  }

  function startRecording(id: TerminalKeybindingId, button: HTMLButtonElement) {
    if (recording === id) {
      recording = null;
      return;
    }
    error = '';
    notice = '';
    recording = id;
    // Keystrokes reach the recorder only while it holds focus; a pointer press may not have moved focus.
    button.focus({ preventScroll: true });
  }

  function captureChord(id: TerminalKeybindingId, event: KeyboardEvent) {
    if (recording !== id) return;
    // Plain Tab leaves the recorder instead of becoming a binding.
    if (event.key === 'Tab' && !event.ctrlKey && !event.altKey && !event.metaKey) {
      recording = null;
      return;
    }
    event.preventDefault();
    event.stopPropagation();
    if (event.key === 'Escape' && !event.ctrlKey && !event.altKey && !event.shiftKey && !event.metaKey) {
      recording = null;
      notice = 'Recording cancelled.';
      return;
    }
    if ((event.key === 'Backspace' || event.key === 'Delete') && !event.ctrlKey && !event.altKey && !event.shiftKey && !event.metaKey) {
      recording = null;
      error = '';
      if (bindings[id] === '') return;
      save({ ...bindings, [id]: '' });
      notice = `${labelFor(id)} unbound.`;
      return;
    }
    const chord = chordFromKeyboardEvent(event);
    if (!chord) return; // A bare modifier: keep listening for the rest of the chord.
    recording = null;
    const invalid = validateTerminalChord(chord);
    if (invalid) {
      error = `${formatTerminalChord(chord)}: ${invalid}`;
      return;
    }
    const owner = terminalKeybindingForChord(bindings, chord);
    if (owner && owner !== id) {
      error = `${formatTerminalChord(chord)} is already used by ${labelFor(owner)}.`;
      return;
    }
    error = '';
    if (owner === id) return;
    save({ ...bindings, [id]: chord });
    notice = `${labelFor(id)} set to ${formatTerminalChord(chord)}.`;
  }

  /** Reset buttons disable themselves once applied, so focus moves to a control that stays usable. */
  function focusRecorder(id: TerminalKeybindingId) {
    region?.querySelector<HTMLButtonElement>(`[data-terminal-keybinding="${id}"]`)?.focus({ preventScroll: true });
  }

  function resetOne(id: TerminalKeybindingId) {
    recording = null;
    const fallback = DEFAULT_TERMINAL_KEYBINDINGS[id];
    const owner = fallback ? terminalKeybindingForChord(bindings, fallback) : null;
    if (owner && owner !== id) {
      error = `${formatTerminalChord(fallback)} is already used by ${labelFor(owner)}. Change that binding first.`;
      return;
    }
    error = '';
    save({ ...bindings, [id]: DEFAULT_TERMINAL_KEYBINDINGS[id] });
    notice = `${labelFor(id)} reset to ${display(DEFAULT_TERMINAL_KEYBINDINGS[id])}.`;
    focusRecorder(id);
  }

  function resetAll() {
    recording = null;
    error = '';
    save({ ...DEFAULT_TERMINAL_KEYBINDINGS });
    notice = 'Terminal keybindings reset to defaults.';
    focusRecorder(TERMINAL_KEYBINDING_DEFINITIONS[0].id);
  }

  const customized = $derived(Object.keys(terminalKeybindingOverrides(bindings)).length > 0);
</script>

{#if !ready}
  <div class="settings-section terminal-keybindings" data-setting-id="shortcuts.terminal-keybindings" aria-busy="true">
    <h3>Terminal keybindings</h3>
    <p class="settings-help" role="status">{slow ? 'Saved preferences are unavailable, so terminal keybindings cannot be edited right now.' : 'Loading saved keybindings…'}</p>
  </div>
{:else}
<section bind:this={region} class="settings-section terminal-keybindings" data-setting-id="shortcuts.terminal-keybindings" aria-labelledby="terminal-keybindings-heading">
  <h3 id="terminal-keybindings-heading">Terminal keybindings</h3>
  <p id="terminal-keybindings-help" class="settings-help">These work while the terminal panel has focus; global shortcuts take precedence. Click a binding, then press Ctrl or Alt with a key. Backspace or Delete unbinds it; Escape cancels.</p>
  <ul class="terminal-keybinding-list">
    {#each TERMINAL_KEYBINDING_DEFINITIONS as definition (definition.id)}
      {@const chord = bindings[definition.id]}
      {@const isDefault = chord === DEFAULT_TERMINAL_KEYBINDINGS[definition.id]}
      <li class="terminal-keybinding-row">
        <span class="terminal-keybinding-label">{definition.label}</span>
        <Button
          class="terminal-keybinding-capture"
          data-terminal-keybinding={definition.id}
          aria-label={`${definition.label} shortcut: ${recording === definition.id ? 'recording' : display(chord)}`}
          aria-describedby={error ? 'terminal-keybindings-error' : 'terminal-keybindings-help'}
          aria-pressed={recording === definition.id}
          disabled={!shell.loaded}
          onclick={(event) => startRecording(definition.id, event.currentTarget)}
          onkeydown={(event: KeyboardEvent) => captureChord(definition.id, event)}
          onblur={() => { if (recording === definition.id) recording = null; }}
        >
          {#if recording === definition.id}
            <span class="terminal-keybinding-recording">Press keys…</span>
          {:else if chord}
            <kbd>{display(chord)}</kbd>
          {:else}
            <span class="terminal-keybinding-unbound">Unbound</span>
          {/if}
        </Button>
        <Button
          variant="ghost"
          icon="refresh"
          iconOnly
          class="terminal-keybinding-reset"
          aria-label={`Reset ${definition.label}`}
          tooltip={isDefault ? '' : `Reset to ${display(DEFAULT_TERMINAL_KEYBINDINGS[definition.id])}`}
          disabled={!shell.loaded || isDefault}
          onclick={() => resetOne(definition.id)}
        />
      </li>
    {/each}
  </ul>
  {#if error}
    <p id="terminal-keybindings-error" class="settings-error" role="alert">{error}</p>
  {/if}
  <p class="settings-help terminal-keybindings-status" role="status" aria-live="polite">
    {recording ? `Recording ${labelFor(recording)}. Press a shortcut, Backspace to unbind, or Escape to cancel.` : notice}
  </p>
  <div class="terminal-keybindings-actions">
    <Button disabled={!shell.loaded || !customized} onclick={resetAll}>Reset all</Button>
  </div>
</section>
{/if}

<style>
  h3 { color: var(--js-color-text-strong); font: var(--js-type-body-strong); margin: 0; }
  .terminal-keybinding-list {
    display: grid;
    gap: var(--js-space-1-5);
    list-style: none;
    margin: 0;
    padding: 0;
  }
  .terminal-keybinding-row {
    align-items: center;
    background: var(--js-color-surface-sunken);
    border: 1px solid var(--js-color-border-soft);
    border-radius: var(--js-radius-sm);
    display: grid;
    gap: var(--js-space-1-5);
    grid-template-columns: minmax(0, 1fr) minmax(7.5rem, auto) auto;
    padding: var(--js-space-1) var(--js-space-1) var(--js-space-1) var(--js-space-2);
  }
  .terminal-keybinding-label {
    color: var(--js-color-text);
    font: var(--js-type-body);
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .terminal-keybinding-row :global(.terminal-keybinding-capture) {
    cursor: crosshair;
    justify-content: flex-end;
    padding: 0 var(--js-space-2);
  }
  .terminal-keybinding-row :global(.terminal-keybinding-capture kbd) {
    color: var(--js-color-text-strong);
    font-family: var(--js-font-mono);
    font-size: var(--js-text-caption);
    font-weight: var(--js-weight-semibold);
  }
  .terminal-keybinding-unbound,
  .terminal-keybinding-recording {
    color: var(--js-fg-muted);
    font: var(--js-type-caption);
  }
  .terminal-keybinding-recording { color: var(--js-color-text-strong); }
  /* Keeps its line when empty so the list does not shift while recording starts and stops. */
  .terminal-keybindings-status { min-height: var(--js-leading-caption); }
  .terminal-keybindings-actions { display: flex; justify-content: flex-end; }
</style>
