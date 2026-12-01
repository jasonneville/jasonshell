<script lang="ts">
  import { tick } from 'svelte';
  import { Button, IconButton, InlineStatus, Input, Select } from '../../ui';
  import {
    canonicalVolumeText,
    CUSTOM_HOTKEY_ACTIONS,
    customHotkeyTargetKind,
    MAX_CUSTOM_HOTKEYS,
    MUTE_TARGETS,
    type CustomHotkey,
    type HotkeyTargetKind
  } from '../../lib/customHotkeys';
  import HotkeyCaptureButton from './HotkeyCaptureButton.svelte';
  import { customCapture, VOICE_CAPTURE, type HotkeyController } from './hotkeyController.svelte';

  let { hotkeys, settingsLoaded }: { hotkeys: HotkeyController; settingsLoaded: boolean } = $props();

  type Option = { value: string; label: string };
  type ListKind = Extract<HotkeyTargetKind, 'quickCommand' | 'theme' | 'snap'>;

  const ACTION_OPTIONS: Option[] = CUSTOM_HOTKEY_ACTIONS.map(({ action, label }) => ({ value: action, label }));
  const PLACEHOLDERS: Record<ListKind, string> = {
    quickCommand: 'Choose a Quick Command', theme: 'Choose a theme', snap: 'Choose a position'
  };

  let list = $state<HTMLUListElement>();
  let addButton = $state<HTMLButtonElement | null>();
  let voiceCapture = $state<HTMLButtonElement | null>();

  const disabled = $derived(!settingsLoaded || hotkeys.busy);
  const captureHelp = $derived(hotkeys.error ? 'hotkey-error' : 'hotkey-help');
  const voice = $derived(hotkeys.voiceHotkey);
  const voiceFlagged = $derived(voice !== null && hotkeys.isFlagged(voice.id));
  const voiceInactive = $derived(voice ? hotkeys.inactiveReason(voice) : '');
  const lists = $derived<Record<ListKind, Option[] | null>>({
    quickCommand: options(hotkeys.targets?.quickCommands),
    theme: options(hotkeys.targets?.themes),
    snap: options(hotkeys.targets?.snapActions)
  });

  function options(source: readonly { id: string; label: string }[] | undefined): Option[] | null {
    return source?.map(({ id, label }) => ({ value: id, label })) ?? null;
  }

  function isListKind(kind: HotkeyTargetKind): kind is ListKind {
    return kind in PLACEHOLDERS;
  }

  /** A stored target that is gone stays selectable, so Save never rewrites it silently. */
  function targetOptions(row: CustomHotkey, kind: HotkeyTargetKind): Option[] {
    if (!isListKind(kind)) return [...MUTE_TARGETS];
    const loaded = lists[kind];
    const items = loaded ?? [];
    const target = row.target ?? '';
    if (!target) {
      const empty = kind === 'quickCommand' && loaded?.length === 0;
      return [{ value: '', label: empty ? 'No Quick Commands yet' : PLACEHOLDERS[kind] }, ...items];
    }
    if (items.some(({ value }) => value === target)) return items;
    return [{ value: target, label: loaded ? `${target} (missing)` : target }, ...items];
  }

  function chooseAction(row: CustomHotkey, value: string) {
    const action = CUSTOM_HOTKEY_ACTIONS.find((candidate) => candidate.action === value)?.action;
    if (action) hotkeys.setCustomAction(row.id, action);
  }

  function focusRow(index: number, selector: string) {
    (list?.children[index]?.querySelector<HTMLElement>(selector) ?? addButton)?.focus();
  }

  async function add() {
    if (!hotkeys.addCustom()) return;
    await tick();
    focusRow(hotkeys.customRows.length - 1, 'select');
  }

  async function remove(row: CustomHotkey, index: number) {
    hotkeys.removeCustom(row.id);
    await tick();
    focusRow(Math.min(index, hotkeys.customRows.length - 1), '[data-remove]');
  }

  async function clearVoice() {
    hotkeys.clearVoice();
    await tick();
    voiceCapture?.focus();
  }
</script>

<!-- Quick Commands and themes change in other windows while this one stays alive. -->
<svelte:window onfocus={hotkeys.refreshTargets} />

<div class="custom-hotkeys" data-setting-id="shortcuts.custom-shortcuts" role="group" aria-labelledby="custom-hotkeys-heading">
  <div class="heading">
    <h3 id="custom-hotkeys-heading">Custom shortcuts</h3>
    <span class="count">{hotkeys.customDraft.length} of {MAX_CUSTOM_HOTKEYS}</span>
  </div>
  <p class="settings-help">Run an action with your own shortcut. These work even when automation may not make changes.</p>

  {#if hotkeys.customRows.length}
    <ul class="rows" bind:this={list}>
      {#each hotkeys.customRows as row, index (row.id)}
        {@const number = index + 1}
        {@const kind = customHotkeyTargetKind(row.action)}
        {@const flagged = hotkeys.isFlagged(row.id)}
        {@const inactive = hotkeys.inactiveReason(row)}
        {@const targetAria = {
          'aria-label': `Target for custom shortcut ${number}`,
          'aria-describedby': flagged && hotkeys.error ? 'hotkey-error' : undefined,
          'aria-invalid': flagged ? ('true' as const) : undefined
        }}
        <li class="row" data-flagged={flagged ? '' : undefined} data-has-target={kind === 'none' ? undefined : ''}>
          <span class="number" aria-hidden="true">{number}</span>
          <div class="action">
            <Select native aria-label={`Action for custom shortcut ${number}`} value={row.action} options={ACTION_OPTIONS} {disabled} onchange={(value) => chooseAction(row, value)} />
          </div>
          {#if kind === 'volume'}
            <div class="target">
              <Input {...targetAria} type="number" min={0} max={100} step={1} value={row.target ?? ''} {disabled}
                oninput={(event) => hotkeys.setCustomTarget(row.id, canonicalVolumeText(event.currentTarget.value))} />
            </div>
          {:else if kind === 'folder'}
            <div class="target">
              <Input {...targetAria} placeholder="C:\Projects" spellcheck={false} autocomplete="off" value={row.target ?? ''} {disabled}
                oninput={(event) => hotkeys.setCustomTarget(row.id, event.currentTarget.value)} />
            </div>
          {:else if kind !== 'none'}
            <div class="target">
              <Select native {...targetAria} value={row.target ?? ''} options={targetOptions(row, kind)} {disabled}
                onchange={(value) => hotkeys.setCustomTarget(row.id, value)} />
            </div>
          {/if}
          <div class="capture">
            <HotkeyCaptureButton {hotkeys} target={customCapture(row.id)} label={`Capture custom shortcut ${number}`} binding={row.binding} describedBy={captureHelp} {disabled} {flagged} />
          </div>
          <div class="remove">
            <IconButton data-remove label={`Remove custom shortcut ${number}`} tooltip="Remove" icon="close" {disabled} onclick={() => void remove(row, index)} />
          </div>
          {#if inactive}
            <p class="settings-error inactive" role="status">Custom shortcut {number} ({row.binding}) inactive: {inactive}</p>
          {/if}
        </li>
      {/each}
    </ul>
  {/if}

  {#if hotkeys.targetsError && hotkeys.needsTargets}
    <InlineStatus tone="warning">
      {hotkeys.targetsError}
      {#snippet actions()}<Button size="sm" onclick={() => void hotkeys.loadTargets()}>Try again</Button>{/snippet}
    </InlineStatus>
  {/if}

  <div class="add">
    <Button
      bind:element={addButton}
      disabled={disabled || hotkeys.atCustomLimit}
      aria-describedby={hotkeys.atCustomLimit ? 'custom-hotkeys-limit' : undefined}
      onclick={() => void add()}
    >Add custom shortcut</Button>
    {#if hotkeys.atCustomLimit}
      <p id="custom-hotkeys-limit" class="settings-help limit">You can set up to {MAX_CUSTOM_HOTKEYS}. Remove one to add another.</p>
    {/if}
  </div>

  <div class="voice" data-setting-id="shortcuts.voice-command-shortcut" data-flagged={voiceFlagged ? '' : undefined}>
    <span class="voice-name">Voice command</span>
    <div class="capture">
      <HotkeyCaptureButton
        bind:element={voiceCapture}
        {hotkeys}
        target={VOICE_CAPTURE}
        label="Capture Voice command shortcut"
        binding={voice?.binding ?? ''}
        describedBy={hotkeys.error ? 'voice-hotkey-help hotkey-error' : 'voice-hotkey-help'}
        disabled={disabled || (!voice && hotkeys.atCustomLimit)}
        flagged={voiceFlagged}
      />
    </div>
    {#if voice}
      <div class="remove">
        <IconButton label="Clear Voice command shortcut" tooltip="Clear" icon="close" {disabled} onclick={() => void clearVoice()} />
      </div>
    {/if}
    {#if voice && voiceInactive}
      <p class="settings-error inactive" role="status">Voice command ({voice.binding}) inactive: {voiceInactive}</p>
    {/if}
    <p id="voice-hotkey-help" class="settings-help voice-help">
      Press once and say a command, such as “open terminal”. Press again when you finish. It counts as one of the
      {MAX_CUSTOM_HOTKEYS} custom shortcuts. What you say is never saved.
    </p>
  </div>
</div>

<style>
  .custom-hotkeys {
    border-top: 1px solid var(--js-color-border-soft);
    container-type: inline-size;
    display: grid;
    gap: var(--js-space-2);
    grid-template-columns: minmax(0, 1fr);
    padding-top: var(--js-space-2);
  }
  .heading { align-items: baseline; display: flex; gap: var(--js-space-2); justify-content: space-between; }
  h3 { color: var(--js-color-text-strong); font: var(--js-type-body-strong); margin: 0; }
  .count { color: var(--js-fg-muted); font: var(--js-type-caption); font-variant-numeric: tabular-nums; }
  .settings-help { margin: 0; }

  .rows { display: grid; gap: var(--js-space-1-5); grid-template-columns: minmax(0, 1fr); list-style: none; margin: 0; padding: 0; }
  .row,
  .voice {
    align-items: center;
    background: var(--js-color-surface-sunken);
    border: 1px solid var(--js-color-border-soft);
    border-radius: var(--js-radius-sm);
    display: grid;
    gap: var(--js-space-1-5);
    min-width: 0;
    padding: var(--js-space-1-5);
  }
  .row[data-flagged],
  .voice[data-flagged] { border-color: var(--js-stroke-danger); }
  .row {
    grid-template-areas:
      'number action action'
      'number capture remove';
    grid-template-columns: 1.25rem minmax(0, 1fr) auto;
  }
  .row[data-has-target] {
    grid-template-areas:
      'number action action'
      'number target target'
      'number capture remove';
  }
  .number { color: var(--js-fg-muted); font: var(--js-type-caption); font-variant-numeric: tabular-nums; grid-area: number; text-align: center; }
  .action { grid-area: action; min-width: 0; }
  .target { grid-area: target; min-width: 0; }
  .capture { min-width: 0; }
  .row > .capture { grid-area: capture; }
  .row > .remove { grid-area: remove; }
  @media (forced-colors: active) {
    .row[data-flagged],
    .voice[data-flagged] { outline: 1px solid CanvasText; }
  }
  .inactive { grid-column: 1 / -1; overflow-wrap: anywhere; }

  @container (min-width: 21rem) {
    .row,
    .row[data-has-target] { grid-template-columns: 1.25rem minmax(0, 1fr) 7.75rem auto; }
    .row { grid-template-areas: 'number action capture remove'; }
    .row[data-has-target] {
      grid-template-areas:
        'number action action action'
        'number target capture remove';
    }
  }
  @container (min-width: 36rem) {
    .row { grid-template-columns: 1.25rem minmax(0, 1fr) minmax(0, 12rem) auto; }
    .row[data-has-target] {
      grid-template-areas: 'number action target capture remove';
      grid-template-columns: 1.25rem minmax(0, 1fr) minmax(0, 1fr) minmax(0, 12rem) auto;
    }
  }

  .add { align-items: center; display: flex; flex-wrap: wrap; gap: var(--js-space-2); }
  .limit { flex: 1 1 10rem; }

  .voice { grid-template-columns: minmax(0, 1fr) minmax(7.5rem, 1fr) auto; padding-left: var(--js-space-2); }
  .voice-name { color: var(--js-fg); font: var(--js-type-body); }
  .voice-help { grid-column: 1 / -1; }
</style>
