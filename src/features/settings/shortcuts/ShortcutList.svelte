<script lang="ts">
  import { Button } from '../../../ui';
  import { SCOPE_LABELS, type ShortcutRow } from './shortcutRows';

  let { rows, modifiedOnly = $bindable(false), conflictsOnly = $bindable(false), keyLabel, onedit }: {
    /** Rows already narrowed by scope and selected key. */
    rows: readonly ShortcutRow[];
    modifiedOnly?: boolean;
    conflictsOnly?: boolean;
    /** The selected keyboard-map key, when one narrows the list. */
    keyLabel: string | null;
    onedit: (row: ShortcutRow) => void;
  } = $props();

  const shown = $derived(rows.filter((row) => (!modifiedOnly || row.modified) && (!conflictsOnly || row.status === 'conflict')));
</script>

<div class="shortcut-list">
  <div class="filters">
    <Button size="sm" aria-pressed={modifiedOnly} onclick={() => { modifiedOnly = !modifiedOnly; }}>Modified only</Button>
    <Button size="sm" aria-pressed={conflictsOnly} onclick={() => { conflictsOnly = !conflictsOnly; }}>Conflicts only</Button>
    <span class="summary" role="status">{shown.length} of {rows.length} shown{keyLabel ? ` · key ${keyLabel}` : ''}</span>
  </div>
  <div class="table-wrap">
    <table aria-label="Shortcut list">
      <thead>
        <tr><th scope="col">Action</th><th scope="col">Shortcut</th><th scope="col">Scope</th><th scope="col">Status</th></tr>
      </thead>
      <tbody>
        {#each shown as row (row.uid)}
          <tr data-scope={row.scope} data-status={row.status} data-modified={row.modified ? '' : undefined}>
            <td class="action">{row.label}</td>
            <td class="binding">
              <button type="button" class="edit" aria-label={`Edit ${row.label} shortcut`} title="Edit this shortcut" onclick={() => onedit(row)}>
                {#if row.display}<kbd>{row.display}</kbd>{:else}<span class="unset">Not set</span>{/if}
              </button>
            </td>
            <td><span class="scope" data-scope={row.scope}>{SCOPE_LABELS[row.scope]}</span></td>
            <td class="status">
              <span class="status-text">{row.statusText}</span>
              {#if row.unsaved}<span class="flag" data-flag="unsaved">Unsaved</span>{:else if row.modified && row.scope !== 'custom'}<span class="flag">Modified</span>{/if}
            </td>
          </tr>
        {/each}
      </tbody>
    </table>
  </div>
  {#if shown.length === 0}
    <p class="empty settings-help">No shortcuts match these filters.</p>
  {/if}
</div>

<style>
  .shortcut-list { display: grid; gap: var(--js-space-2); min-width: 0; }
  .filters { align-items: center; display: flex; flex-wrap: wrap; gap: var(--js-space-1-5); }
  .summary { color: var(--js-fg-muted); font: var(--js-type-caption); margin-left: auto; }
  .table-wrap {
    border: 1px solid var(--js-color-border-soft);
    border-radius: var(--js-radius-sm);
    min-width: 0;
    overflow-x: auto;
  }
  table { border-collapse: collapse; font: var(--js-type-caption); width: 100%; }
  th {
    background: var(--js-color-surface-sunken);
    border-bottom: 1px solid var(--js-color-border-soft);
    color: var(--js-color-text-subtle);
    font: var(--js-type-caption);
    font-weight: var(--js-weight-semibold);
    padding: var(--js-space-1-5) var(--js-space-2);
    text-align: left;
    white-space: nowrap;
  }
  td {
    border-bottom: 1px solid var(--js-color-border-soft);
    color: var(--js-color-text);
    padding: var(--js-space-1) var(--js-space-2);
    vertical-align: middle;
  }
  tbody tr:last-child td { border-bottom: 0; }
  tbody tr:hover td { background: var(--js-fill-hover); }
  tr[data-modified] td:first-child { box-shadow: inset 2px 0 0 var(--js-color-warning-border); }
  tr[data-status='conflict'] td { background: var(--js-color-error); }
  .action { min-width: 8rem; overflow-wrap: anywhere; }
  .binding { white-space: nowrap; }
  .edit {
    background: var(--js-fill-control);
    border: 1px solid var(--js-stroke);
    border-radius: var(--js-radius-sm);
    color: var(--js-fg);
    cursor: pointer;
    font: var(--js-type-caption);
    min-height: var(--js-control-sm);
    padding: 0 var(--js-space-2);
  }
  .edit:hover { background: var(--js-fill-hover); border-color: var(--js-stroke-accent); }
  .edit:focus-visible { outline: 2px solid var(--js-stroke-focus); outline-offset: 1px; }
  kbd { color: var(--js-color-text-strong); font-family: var(--js-font-mono); font-weight: var(--js-weight-semibold); }
  .unset { color: var(--js-fg-muted); }
  .scope {
    border: 1px solid var(--js-color-border-soft);
    border-radius: var(--js-radius-full);
    color: var(--js-color-text-muted);
    padding: 0 var(--js-space-1-5);
    white-space: nowrap;
  }
  .scope[data-scope='custom'] { border-color: var(--js-color-accent-border); color: var(--js-fg-accent); }
  .status { min-width: 6rem; }
  .status-text { color: var(--js-color-text-muted); overflow-wrap: anywhere; }
  tr[data-status='active'] .status-text { color: var(--js-fg-success); }
  tr[data-status='conflict'] .status-text,
  tr[data-status='inactive'] .status-text { color: var(--js-color-error-text); }
  .flag {
    border: 1px solid var(--js-color-warning-border);
    border-radius: var(--js-radius-full);
    color: var(--js-color-text);
    margin-left: var(--js-space-1);
    padding: 0 var(--js-space-1-5);
    white-space: nowrap;
  }
  .empty { margin: 0; }
  @media (forced-colors: active) {
    tr[data-status='conflict'] td { outline: 1px solid CanvasText; }
  }
</style>
