<script lang="ts">
  import { CUSTOM_HOTKEY_ACTIONS, VOICE_COMMAND_ACTION, orderCustomHotkeys } from '../../../lib/customHotkeys';
  import { HOTKEY_ACTIONS, HOTKEY_ACTION_NAMES } from '../../../lib/standardHotkeys';
  import type { ShellSettings } from '../../../lib/settings';
  import type { HotkeyController } from '../hotkeyController.svelte';
  import KeyChord from './KeyChord.svelte';

  // The shortcuts in effect right now: the committed bindings (never the defaults, never an unsaved draft) and what
  // the native registration reports for each. Rebinding on the Shortcuts page updates it live.
  let { settings, hotkeys }: { settings: ShellSettings; hotkeys: HotkeyController } = $props();

  type Status = { tone: 'active' | 'inactive' | 'off' | 'pending'; text: string; reason?: string };
  type Row = { id: string; label: string; binding: string; status: Status };

  const CUSTOM_LABELS = new Map<string, string>([
    ...CUSTOM_HOTKEY_ACTIONS.map((entry) => [entry.action, entry.label] as [string, string]),
    [VOICE_COMMAND_ACTION, 'Voice command']
  ]);

  const BUILT_IN: readonly { label: string; where: string; binding: string }[] = [
    { label: 'Actions for the selected result', where: 'Search', binding: 'Ctrl+K' },
    { label: 'Move the focused control, pinned folder or task tile left or right', where: 'Top and bottom bars', binding: 'Alt+Shift+Arrow' },
    { label: 'Undo the last move or delete', where: 'Stack Browser', binding: 'Ctrl+Z' },
    { label: 'Search settings', where: 'Settings', binding: 'Ctrl+F' },
    { label: 'Search settings (when not typing)', where: 'Settings', binding: '/' }
  ];

  function statusOf(binding: string, inactiveReason: string | undefined): Status {
    if (!binding) return { tone: 'off', text: 'Off' };
    if (inactiveReason !== undefined) return { tone: 'inactive', text: 'Inactive', reason: inactiveReason };
    if (!hotkeys.status) return { tone: 'pending', text: 'Checking' };
    return { tone: 'active', text: 'Active' };
  }

  const inactiveStandard = $derived(new Map(hotkeys.inactiveHotkeys.map((binding) => [binding.action, binding.reason ?? 'Shortcut unavailable.'])));

  const rows = $derived.by<Row[]>(() => {
    const saved = settings.hotkeys;
    const standard = HOTKEY_ACTIONS.map((action) => {
      const binding = saved[action] ?? '';
      return { id: action, label: HOTKEY_ACTION_NAMES[action], binding, status: statusOf(binding, inactiveStandard.get(action)) };
    });
    const custom = orderCustomHotkeys(settings.customHotkeys ?? []).map((entry) => {
      const reason = hotkeys.inactiveReason(entry);
      return {
        id: `custom:${entry.id}`,
        label: CUSTOM_LABELS.get(entry.action) ?? entry.action,
        binding: entry.binding ?? '',
        status: statusOf(entry.binding ?? '', reason || undefined)
      };
    });
    return [...standard, ...custom];
  });
</script>

<section class="cheat-sheet" aria-label="Keyboard shortcuts cheat sheet" data-setting-id="welcome.cheat-sheet">
  <div class="cheat-head">
    <p class="cheat-title" aria-hidden="true">Keyboard shortcuts</p>
    <p class="cheat-help">Global shortcuts work everywhere. Change them on the Shortcuts page.</p>
  </div>

  <div class="table-wrap">
    <table>
      <caption>Your shortcuts</caption>
      <thead>
        <tr><th scope="col">Action</th><th scope="col">Shortcut</th><th scope="col">Status</th></tr>
      </thead>
      <tbody>
        {#each rows as row (row.id)}
          <tr data-status={row.status.tone}>
            <td class="action">{row.label}</td>
            <td class="keys"><KeyChord binding={row.binding} /></td>
            <td class="status">
              <span class="status-text">{row.status.text}</span>{#if row.status.reason}<span class="status-reason">: {row.status.reason}</span>{/if}
            </td>
          </tr>
        {/each}
      </tbody>
    </table>
  </div>

  <div class="table-wrap">
    <table>
      <caption>Built-in shortcuts</caption>
      <thead>
        <tr><th scope="col">Action</th><th scope="col">Where</th><th scope="col">Shortcut</th></tr>
      </thead>
      <tbody>
        {#each BUILT_IN as row (row.label)}
          <tr>
            <td class="action">{row.label}</td>
            <td class="where">{row.where}</td>
            <td class="keys"><KeyChord binding={row.binding} /></td>
          </tr>
        {/each}
      </tbody>
    </table>
  </div>
</section>

<style>
  .cheat-sheet {
    background: var(--js-color-surface-overlay);
    border: 1px solid var(--js-color-border-soft);
    border-radius: var(--js-radius-lg);
    display: grid;
    gap: var(--js-space-3);
    min-width: 0;
    padding: var(--js-space-4);
  }

  .cheat-head {
    display: grid;
    gap: var(--js-space-0-5);
  }

  .cheat-head p {
    margin: 0;
  }

  .cheat-title {
    color: var(--js-fg-strong);
    font: var(--js-type-body-strong);
  }

  .cheat-help {
    color: var(--js-fg-muted);
    font: var(--js-type-caption);
  }

  .table-wrap {
    border: 1px solid var(--js-color-border-soft);
    border-radius: var(--js-radius-md);
    min-width: 0;
    overflow-x: auto;
  }

  table {
    border-collapse: collapse;
    font: var(--js-type-body);
    width: 100%;
  }

  caption {
    background: var(--js-surface-sunken);
    border-bottom: 1px solid var(--js-color-border-soft);
    color: var(--js-fg-strong);
    font: var(--js-type-caption);
    font-weight: var(--js-weight-semibold);
    padding: var(--js-space-1-5) var(--js-space-3);
    text-align: left;
  }

  th {
    color: var(--js-fg-muted);
    font: var(--js-type-caption);
    padding: var(--js-space-1-5) var(--js-space-3);
    text-align: left;
  }

  td {
    border-top: 1px solid var(--js-color-border-soft);
    color: var(--js-fg);
    padding: var(--js-space-1-5) var(--js-space-3);
    vertical-align: middle;
  }

  .action {
    min-width: 10rem;
  }

  .keys {
    white-space: nowrap;
  }

  .where,
  .status {
    color: var(--js-fg-muted);
    font: var(--js-type-caption);
  }

  .status {
    min-width: 6rem;
    overflow-wrap: anywhere;
  }

  tr[data-status='active'] .status-text {
    color: var(--js-fg-success);
  }

  tr[data-status='inactive'] .status-text {
    color: var(--js-fg-danger);
    font-weight: var(--js-weight-semibold);
  }

  :global([data-shell-density='compact']) .cheat-sheet {
    gap: var(--js-space-2);
    padding: var(--js-space-3);
  }

  :global([data-shell-density='compact']) td {
    padding-block: var(--js-space-1);
  }

  @media (forced-colors: active) {
    tr[data-status='active'] .status-text,
    tr[data-status='inactive'] .status-text { color: CanvasText; }
  }
</style>
