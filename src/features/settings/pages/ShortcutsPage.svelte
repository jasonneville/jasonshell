<script lang="ts">
  import { tick } from 'svelte';
  import { orderCustomHotkeys } from '../../../lib/customHotkeys';
  import { HOTKEY_ACTIONS } from '../../../lib/standardHotkeys';
  import { normalizeTerminalKeybindings } from '../../terminal/terminalKeybindings';
  import HotkeysSection from '../HotkeysSection.svelte';
  import TerminalKeybindingsSection from '../TerminalKeybindingsSection.svelte';
  import SettingsPage from '../frame/SettingsPage.svelte';
  import type { HotkeyController } from '../hotkeyController.svelte';
  import type { KeymapScope } from '../keymap';
  import type { ShellSettingsController } from '../shellSettingsController.svelte';
  import KeyboardMap from '../shortcuts/KeyboardMap.svelte';
  import ShortcutList from '../shortcuts/ShortcutList.svelte';
  import { buildShortcutRows, SCOPE_LABELS, scopedKeymap, type ShortcutRow } from '../shortcuts/shortcutRows';

  let { shell, hotkeys, active }: { shell: ShellSettingsController; hotkeys: HotkeyController; active: boolean } = $props();

  type Scope = 'all' | KeymapScope;
  type View = 'keymap' | 'list';
  const SCOPES: readonly [Scope, string][] = [['all', 'All'], ['global', SCOPE_LABELS.global], ['custom', SCOPE_LABELS.custom], ['terminal', SCOPE_LABELS.terminal]];

  let scope = $state<Scope>('all');
  let view = $state<View>('keymap');
  let selectedKey = $state<string | null>(null);
  let modifiedOnly = $state(false);
  let conflictsOnly = $state(false);
  let scopeGroup = $state<HTMLElement>();
  let page = $state<HTMLElement>();

  // Same comparison as the sidebar's unsaved dot.
  const dirty = $derived.by(() => {
    const saved = shell.shellSettings.hotkeys;
    if (HOTKEY_ACTIONS.some((action) => hotkeys.draft[action] !== saved[action])) return true;
    return JSON.stringify(hotkeys.customDraft) !== JSON.stringify(orderCustomHotkeys(shell.shellSettings.customHotkeys ?? []));
  });

  const rows = $derived(buildShortcutRows({
    draft: hotkeys.draft,
    saved: shell.shellSettings.hotkeys,
    customDraft: hotkeys.customDraft,
    savedCustom: shell.shellSettings.customHotkeys ?? [],
    terminal: normalizeTerminalKeybindings(shell.preferences.terminalKeybindings),
    targets: hotkeys.targets,
    inactiveGlobal: new Map(hotkeys.inactiveHotkeys.map((binding) => [binding.action, binding.reason ?? 'Shortcut unavailable.'])),
    inactiveCustom: (entry) => hotkeys.inactiveReason(entry)
  }));
  const counts = $derived<Record<Scope, number>>({
    all: rows.length,
    global: rows.filter((row) => row.scope === 'global').length,
    custom: rows.filter((row) => row.scope === 'custom').length,
    terminal: rows.filter((row) => row.scope === 'terminal').length
  });
  const scoped = $derived(scope === 'all' ? rows : rows.filter((row) => row.scope === scope));
  const keymap = $derived(scopedKeymap(rows, scoped));
  const listed = $derived(selectedKey ? scoped.filter((row) => row.key === selectedKey) : scoped);
  const keyName = (key: string) => (key === 'Backquote' ? 'Backquote (`)' : key);

  const keyNote = $derived.by(() => {
    if (!selectedKey) return 'Select a key to see the shortcuts that use it.';
    const count = listed.length;
    const name = keyName(selectedKey);
    if (count === 0) return keymap.get(selectedKey)?.reserved ? `No shortcuts use ${name}; some of its chords are reserved.` : `No shortcuts use ${name}. It is free with Ctrl or Alt.`;
    return `${count} ${count === 1 ? 'shortcut uses' : 'shortcuts use'} ${name}. Select it again to clear.`;
  });

  function selectKey(key: string) {
    selectedKey = selectedKey === key ? null : key;
  }

  function scopeKey(event: KeyboardEvent, index: number) {
    const last = SCOPES.length - 1;
    const next = event.key === 'ArrowRight' || event.key === 'ArrowDown' ? (index === last ? 0 : index + 1)
      : event.key === 'ArrowLeft' || event.key === 'ArrowUp' ? (index === 0 ? last : index - 1)
      : event.key === 'Home' ? 0 : event.key === 'End' ? last : null;
    if (next === null) return;
    event.preventDefault();
    scope = SCOPES[next][0];
    scopeGroup?.querySelectorAll<HTMLButtonElement>('[role="radio"]')[next]?.focus();
  }

  /** The overview is read-only: editing jumps to the row that owns the binding. */
  async function edit(row: ShortcutRow) {
    await tick();
    const target = page?.querySelector<HTMLElement>(row.editor);
    if (!target) return;
    const reduce = typeof matchMedia === 'function' && matchMedia('(prefers-reduced-motion: reduce)').matches;
    target.scrollIntoView?.({ block: 'center', behavior: reduce ? 'auto' : 'smooth' });
    target.focus({ preventScroll: true });
  }
</script>

<SettingsPage id="shortcuts" label="Shortcuts" {active}>
  <div class="shortcuts-page" bind:this={page}>
    <div class="overview">
      <div class="toolbar">
        <div class="scopes" role="radiogroup" aria-label="Shortcut scope" bind:this={scopeGroup}>
          {#each SCOPES as [value, label], index (value)}
            <button
              type="button" role="radio" class="scope-chip"
              aria-checked={scope === value ? 'true' : 'false'}
              tabindex={scope === value ? 0 : -1}
              onclick={() => { scope = value; }}
              onkeydown={(event) => scopeKey(event, index)}
            >{label} <span class="scope-count">{counts[value]}</span></button>
          {/each}
        </div>
        <div class="views" role="group" aria-label="Shortcut view">
          <button type="button" class="view" aria-pressed={view === 'keymap'} onclick={() => { view = 'keymap'; }}>Keymap</button>
          <button type="button" class="view" aria-pressed={view === 'list'} onclick={() => { view = 'list'; }}>List</button>
        </div>
      </div>

      {#if view === 'keymap'}
        <div class="keymap-view">
          <KeyboardMap {keymap} selected={selectedKey} onselect={selectKey} />
          <div class="side">
            <ul class="legend" aria-label="Keyboard map legend">
              <li><i class="swatch" data-heat="1"></i>Used by one shortcut</li>
              <li><i class="swatch" data-heat="2"></i>Used by two or more</li>
              <li><i class="swatch" data-reserved></i>Has reserved chords (Ctrl+C, Alt+Space…)</li>
              <li><i class="dot"></i>Conflict</li>
            </ul>
            <p class="settings-help key-note" role="status" aria-live="polite">{keyNote}</p>
            {#if selectedKey && listed.length}
              <ul class="key-bindings" aria-label={`Shortcuts on ${keyName(selectedKey)}`}>
                {#each listed as row (row.uid)}
                  <li data-status={row.status}>
                    <button type="button" class="key-binding" onclick={() => void edit(row)} aria-label={`Edit ${row.label} shortcut, ${row.display}`}>
                      <kbd>{row.display}</kbd><span class="key-binding-label">{row.label}</span><span class="key-binding-scope">{SCOPE_LABELS[row.scope]}</span>
                    </button>
                  </li>
                {/each}
              </ul>
            {/if}
          </div>
        </div>
      {:else}
        <ShortcutList rows={listed} bind:modifiedOnly bind:conflictsOnly keyLabel={selectedKey ? keyName(selectedKey) : null} onedit={(row) => void edit(row)} />
      {/if}
    </div>

    <HotkeysSection {hotkeys} settingsLoaded={shell.loaded} {dirty} />
    <TerminalKeybindingsSection {shell} />
  </div>
</SettingsPage>

<style>
  .shortcuts-page { display: flex; flex-direction: column; gap: var(--js-space-3); min-width: 0; }
  .overview {
    background: var(--js-color-surface-overlay);
    border: 1px solid var(--js-color-border-soft);
    border-radius: var(--js-radius-md);
    container-type: inline-size;
    display: grid;
    gap: var(--js-space-3);
    min-width: 0;
    padding: var(--js-space-3);
  }
  .toolbar { align-items: center; display: flex; flex-wrap: wrap; gap: var(--js-space-2); justify-content: space-between; }
  .scopes { display: flex; flex-wrap: wrap; gap: var(--js-space-1); }
  .scope-chip {
    align-items: center;
    background: var(--js-color-control);
    border: 1px solid var(--js-color-border-soft);
    border-radius: var(--js-radius-full);
    color: var(--js-color-text-muted);
    cursor: pointer;
    display: inline-flex;
    font: var(--js-type-caption);
    gap: var(--js-space-1);
    min-height: var(--js-target-min);
    padding: 0 var(--js-space-2);
  }
  .scope-chip:hover { background: var(--js-color-control-hover); color: var(--js-color-text); }
  .scope-chip[aria-checked='true'] { background: var(--js-color-selected); border-color: var(--js-color-accent-border); color: var(--js-color-text-strong); }
  .scope-count { color: var(--js-color-text-subtle); font-variant-numeric: tabular-nums; }
  .scope-chip[aria-checked='true'] .scope-count { color: var(--js-color-text); }

  .views {
    background: var(--js-color-surface-sunken);
    border: 1px solid var(--js-color-border-soft);
    border-radius: var(--js-radius-md);
    display: flex;
    gap: var(--js-space-0-5);
    padding: var(--js-space-0-5);
  }
  .view {
    background: transparent;
    border: 0;
    border-radius: var(--js-radius-sm);
    color: var(--js-color-text-muted);
    cursor: pointer;
    font: var(--js-type-caption);
    min-height: var(--js-control-sm);
    padding: 0 var(--js-space-3);
  }
  .view:hover { color: var(--js-color-text); }
  .view[aria-pressed='true'] { background: var(--js-color-selected); box-shadow: inset 0 0 0 1px var(--js-color-accent-border); color: var(--js-color-text-strong); font-weight: var(--js-weight-semibold); }
  .scope-chip:focus-visible,
  .view:focus-visible,
  .key-binding:focus-visible { outline: 2px solid var(--js-stroke-focus); outline-offset: 1px; }

  .keymap-view {
    --key: 1.75rem;
    align-items: start;
    display: grid;
    gap: var(--js-space-4);
    grid-template-columns: minmax(0, 1fr);
  }
  .side { display: grid; gap: var(--js-space-2); min-width: 0; }
  .legend {
    color: var(--js-color-text-muted);
    display: flex;
    flex-wrap: wrap;
    font: var(--js-type-caption);
    gap: var(--js-space-1) var(--js-space-3);
    list-style: none;
    margin: 0;
    padding: 0;
  }
  .legend li { align-items: center; display: flex; gap: var(--js-space-1-5); }
  .swatch {
    background: var(--js-color-surface-raised);
    border: 1px solid var(--js-color-border-soft);
    border-radius: var(--js-radius-xs);
    height: var(--js-space-3);
    width: var(--js-space-4);
  }
  .swatch[data-heat='1'] { background: var(--js-color-accent-soft); border-color: var(--js-color-accent-border); }
  .swatch[data-heat='2'] { background: var(--js-fill-selected); border-color: var(--js-color-accent); }
  .swatch[data-reserved] { background: var(--js-color-surface-sunken); border-color: var(--js-color-border); border-style: dashed; }
  .dot { background: var(--js-color-danger); border-radius: var(--js-radius-full); height: var(--js-space-1-5); width: var(--js-space-1-5); }
  .key-note { margin: 0; }
  .key-bindings { display: grid; gap: var(--js-space-1); list-style: none; margin: 0; padding: 0; }
  .key-binding {
    align-items: center;
    background: var(--js-color-surface-sunken);
    border: 1px solid var(--js-color-border-soft);
    border-radius: var(--js-radius-sm);
    color: var(--js-color-text);
    cursor: pointer;
    display: grid;
    font: var(--js-type-caption);
    gap: var(--js-space-2);
    grid-template-columns: max-content minmax(0, 1fr) max-content;
    min-height: var(--js-control-md);
    padding: 0 var(--js-space-2);
    text-align: left;
    width: 100%;
  }
  .key-binding:hover { border-color: var(--js-stroke-accent); }
  li[data-status='conflict'] .key-binding { border-color: var(--js-stroke-danger); }
  .key-binding kbd { color: var(--js-color-text-strong); font-family: var(--js-font-mono); font-weight: var(--js-weight-semibold); }
  .key-binding-label { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .key-binding-scope { color: var(--js-color-text-subtle); }

  @container (max-width: 22rem) {
    .keymap-view { --key: 1.5rem; }
  }
  @container (min-width: 30rem) {
    .keymap-view { --key: 2.25rem; }
  }
  @container (min-width: 38rem) {
    .keymap-view { grid-template-columns: max-content minmax(0, 1fr); }
    .legend { flex-direction: column; }
  }
  @media (forced-colors: active) {
    .scope-chip[aria-checked='true'],
    .view[aria-pressed='true'] { outline: 2px solid Highlight; }
  }
</style>
