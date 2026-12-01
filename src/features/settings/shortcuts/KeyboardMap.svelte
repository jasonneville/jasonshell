<script lang="ts">
  import type { KeyState } from '../keymap';

  let { keymap, selected, onselect }: {
    keymap: ReadonlyMap<string, KeyState>;
    selected: string | null;
    onselect: (key: string) => void;
  } = $props();

  // US layout, only the keys a shortcut can use (Ctrl/Alt + letter, number, Space or Backquote).
  const ROWS: readonly (readonly string[])[] = [
    ['Backquote', '1', '2', '3', '4', '5', '6', '7', '8', '9', '0'],
    ['Q', 'W', 'E', 'R', 'T', 'Y', 'U', 'I', 'O', 'P'],
    ['A', 'S', 'D', 'F', 'G', 'H', 'J', 'K', 'L'],
    ['Z', 'X', 'C', 'V', 'B', 'N', 'M'],
    ['Space']
  ];
  const ALL_KEYS = ROWS.flat();
  const glyph = (key: string) => (key === 'Backquote' ? '`' : key);

  let map = $state<HTMLElement | null>(null);
  let focusKey = $state<string>('Backquote');
  // Roving tab stop: the selected key when there is one, otherwise the last key the user moved to.
  const tabStop = $derived(selected && ALL_KEYS.includes(selected) ? selected : focusKey);

  function describe(key: string, state: KeyState | undefined): string {
    const count = state?.bindings.length ?? 0;
    const parts = [key, count === 0 ? 'no shortcuts' : `${count} ${count === 1 ? 'shortcut' : 'shortcuts'}`];
    if (state?.conflict) parts.push('conflict');
    if (state?.reserved) parts.push('has reserved chords');
    return parts.join(', ');
  }

  function title(state: KeyState | undefined): string | undefined {
    if (!state?.bindings.length) return undefined;
    return state.bindings.map((binding) => `${binding.binding}: ${binding.label}`).join('\n');
  }

  function move(event: KeyboardEvent, row: number, column: number) {
    let next: [number, number] | null = null;
    if (event.key === 'ArrowRight') next = [row, Math.min(column + 1, ROWS[row].length - 1)];
    else if (event.key === 'ArrowLeft') next = [row, Math.max(column - 1, 0)];
    else if (event.key === 'ArrowDown' && row < ROWS.length - 1) next = [row + 1, Math.min(column, ROWS[row + 1].length - 1)];
    else if (event.key === 'ArrowUp' && row > 0) next = [row - 1, Math.min(column, ROWS[row - 1].length - 1)];
    else if (event.key === 'Home') next = [row, 0];
    else if (event.key === 'End') next = [row, ROWS[row].length - 1];
    if (!next) return;
    event.preventDefault();
    focusKey = ROWS[next[0]][next[1]];
    map?.querySelector<HTMLButtonElement>(`[data-key="${focusKey}"]`)?.focus();
  }
</script>

<div class="keyboard" role="group" aria-label="Keyboard map" bind:this={map}>
  {#each ROWS as keys, row (row)}
    <div class="key-row" data-row={row}>
      {#each keys as key, column (key)}
        {@const state = keymap.get(key)}
        {@const count = state?.bindings.length ?? 0}
        <button
          type="button"
          class="key"
          data-key={key}
          data-heat={count === 0 ? undefined : count === 1 ? '1' : '2'}
          data-bound={count > 0 ? 'true' : undefined}
          data-reserved={state?.reserved ? 'true' : undefined}
          data-conflict={state?.conflict ? 'true' : undefined}
          aria-label={describe(key, state)}
          aria-pressed={selected === key}
          title={title(state)}
          tabindex={key === tabStop ? 0 : -1}
          onclick={() => { focusKey = key; onselect(key); }}
          onkeydown={(event) => move(event, row, column)}
        >
          <span class="glyph" aria-hidden="true">{glyph(key)}</span>
          {#if count > 1}<span class="count" aria-hidden="true">{count}</span>{/if}
        </button>
      {/each}
    </div>
  {/each}
</div>

<style>
  /* Key size comes from the parent (`--key`), which knows how much room the map has. */
  .keyboard {
    --key-size: var(--key, 2.25rem);
    display: grid;
    gap: var(--js-space-1);
    min-width: 0;
  }
  .key-row { display: flex; gap: var(--js-space-1); }
  /* Staggered like a real keyboard. */
  .key-row[data-row='1'] { padding-left: calc(var(--key-size) * 0.5); }
  .key-row[data-row='2'] { padding-left: calc(var(--key-size) * 0.75); }
  .key-row[data-row='3'] { padding-left: calc(var(--key-size) * 1.25); }
  .key-row[data-row='4'] { padding-left: calc(var(--key-size) * 2.5); }

  .key {
    align-items: center;
    background: var(--js-color-surface-raised);
    border: 1px solid var(--js-color-border-soft);
    border-bottom-width: 2px;
    border-radius: var(--js-radius-sm);
    color: var(--js-color-text-subtle);
    cursor: pointer;
    display: grid;
    flex: 0 0 var(--key-size);
    font: var(--js-type-caption);
    font-family: var(--js-font-mono);
    height: var(--key-size);
    justify-items: center;
    padding: 0;
    position: relative;
    transition: background-color var(--js-duration-fast) var(--js-ease-standard), border-color var(--js-duration-fast) var(--js-ease-standard);
  }
  .key[data-key='Space'] { flex-basis: calc(var(--key-size) * 6 + var(--js-space-1) * 5); }
  .key:hover { border-color: var(--js-stroke-accent); color: var(--js-color-text); }
  .key:focus-visible { outline: 2px solid var(--js-stroke-focus); outline-offset: 1px; }

  /* Reserved chords: a dashed outline (no gradients), kept when the key is also tinted as bound. */
  .key[data-reserved='true'] { background: var(--js-color-surface-sunken); border-color: var(--js-color-border); border-style: dashed; }
  .key[data-heat='1'] {
    background: var(--js-color-accent-soft);
    border-color: var(--js-color-accent-border);
    color: var(--js-color-text-strong);
  }
  .key[data-heat='2'] {
    background: var(--js-fill-selected);
    border-color: var(--js-color-accent);
    color: var(--js-color-text-strong);
  }
  .key[data-heat][data-reserved='true'] { border-style: dashed; }
  .key[data-conflict='true']::after {
    background: var(--js-color-danger);
    border-radius: var(--js-radius-full);
    content: '';
    height: var(--js-space-1-5);
    position: absolute;
    right: var(--js-space-0-5);
    top: var(--js-space-0-5);
    width: var(--js-space-1-5);
  }
  .key[aria-pressed='true'] {
    border-color: var(--js-color-accent);
    box-shadow: inset 0 0 0 1px var(--js-color-accent);
    color: var(--js-color-text-strong);
  }
  .count {
    bottom: 0;
    color: var(--js-fg-muted);
    font: var(--js-type-caption);
    font-size: var(--js-badge-font-size);
    left: var(--js-space-0-5);
    line-height: 1;
    position: absolute;
  }

  @media (prefers-reduced-motion: reduce) {
    .key { transition: none; }
  }
  @media (forced-colors: active) {
    .key[data-reserved='true'] { border-color: GrayText; }
    .key[data-heat] { border-color: Highlight; }
    .key[aria-pressed='true'] { outline: 2px solid Highlight; }
    .key[data-conflict='true']::after { background: Mark; }
  }
</style>
