<script lang="ts" module>
  export type ThemeFamily = 'all' | 'dark' | 'light' | 'custom';

  export interface GalleryTheme {
    id: string;
    label: string;
    mode: 'dark' | 'light';
    custom: boolean;
    /** Resolved palette colors for the swatch strip (painted inline, never from the recovery tokens). */
    swatch: { bg: string; surface: string; accent: string; text: string };
  }

  const FAMILIES: readonly (readonly [ThemeFamily, string])[] = [['all', 'All'], ['dark', 'Dark'], ['light', 'Light'], ['custom', 'Custom']];
</script>

<script lang="ts">
  // Studio theme cards (contract 6.1): a Theme family filter and one radio card per theme.
  // Selection is delegated to the editor's existing theme handler, so the draft-discard prompt still applies.
  let { themes, selectedId, onselect }: {
    themes: GalleryTheme[];
    selectedId: string;
    /** Same handler as the Theme select; `origin` is the card, for focus return after a prompt. */
    onselect: (id: string, origin: HTMLElement) => void;
  } = $props();

  const uid = $props.id();
  let family = $state<ThemeFamily>('all');
  let familyGroup = $state<HTMLElement>();
  let grid = $state<HTMLElement>();

  const inFamily = (theme: GalleryTheme, value: ThemeFamily) => value === 'all' || (value === 'custom' ? theme.custom : theme.mode === value);
  const counts = $derived(Object.fromEntries(FAMILIES.map(([value]) => [value, themes.filter((theme) => inFamily(theme, value)).length])) as Record<ThemeFamily, number>);
  const visible = $derived(themes.filter((theme) => inFamily(theme, family)));
  /** Roving tab stop: the checked card when it is shown, otherwise the first card. */
  const tabStop = $derived(visible.some((theme) => theme.id === selectedId) ? selectedId : visible[0]?.id);

  function radios(group: HTMLElement | undefined) {
    return Array.from(group?.querySelectorAll<HTMLButtonElement>('[role="radio"]') ?? []);
  }

  function step(key: string, index: number, length: number, columns = 1): number | null {
    switch (key) {
      case 'ArrowRight': return (index + 1) % length;
      case 'ArrowLeft': return (index - 1 + length) % length;
      case 'ArrowDown': return columns === 1 ? (index + 1) % length : Math.min(length - 1, index + columns);
      case 'ArrowUp': return columns === 1 ? (index - 1 + length) % length : Math.max(0, index - columns);
      case 'Home': return 0;
      case 'End': return length - 1;
      default: return null;
    }
  }

  // Family radios follow the APG radio pattern: arrows move focus and check.
  function familyKey(event: KeyboardEvent, index: number) {
    const next = step(event.key, index, FAMILIES.length);
    if (next === null) return;
    event.preventDefault();
    family = FAMILIES[next][0];
    radios(familyGroup)[next]?.focus();
  }

  // Theme cards: arrows move focus through the grid; Space or Enter applies the theme. Applying on every
  // arrow press would repaint the shell (and raise the draft-discard prompt) for each card passed over.
  function themeKey(event: KeyboardEvent, index: number) {
    const columns = grid ? getComputedStyle(grid).gridTemplateColumns.split(' ').filter(Boolean).length || 1 : 1;
    const next = step(event.key, index, visible.length, columns);
    if (next === null) return;
    event.preventDefault();
    const target = radios(grid)[next];
    target?.focus();
    target?.scrollIntoView?.({ block: 'nearest' });
  }
</script>

<div class="theme-gallery">
  <div class="theme-gallery-head">
    <h3 id={`${uid}-themes`}>Themes</h3>
    <div class="theme-families" role="radiogroup" aria-label="Theme family" bind:this={familyGroup}>
      {#each FAMILIES as [value, label], index (value)}
        <button
          type="button" role="radio" class="theme-family"
          aria-checked={family === value ? 'true' : 'false'}
          tabindex={family === value ? 0 : -1}
          onclick={() => { family = value; }}
          onkeydown={(event) => familyKey(event, index)}
        >{label} <span class="theme-family-count">{counts[value]}</span></button>
      {/each}
    </div>
  </div>
  <div class="theme-cards" role="radiogroup" aria-labelledby={`${uid}-themes`} bind:this={grid}>
    {#each visible as theme, index (theme.id)}
      <button
        type="button" role="radio" class="theme-card" title={theme.label}
        aria-checked={theme.id === selectedId ? 'true' : 'false'}
        tabindex={theme.id === tabStop ? 0 : -1}
        onclick={(event) => onselect(theme.id, event.currentTarget)}
        onkeydown={(event) => themeKey(event, index)}
      >
        <span class="theme-card-swatch" aria-hidden="true"
          style:--swatch-bg={theme.swatch.bg} style:--swatch-surface={theme.swatch.surface}
          style:--swatch-accent={theme.swatch.accent} style:--swatch-text={theme.swatch.text}
        ><i class="swatch-surface"></i><i class="swatch-accent"></i><i class="swatch-text"></i></span>
        <span class="theme-card-label">{theme.label}</span>
      </button>
    {/each}
  </div>
  {#if !visible.length}
    <p class="theme-gallery-empty">{family === 'custom' ? 'No saved custom themes yet. Create a copy of any theme to make one.' : 'No themes in this family.'}</p>
  {/if}
</div>

<style>
  /* Rendered inside the theme editor, whose root remaps --js-color-* to the recovery palette. */
  .theme-gallery { display: grid; gap: var(--js-space-2); min-width: 0; }
  .theme-gallery-head { align-items: center; display: flex; flex-wrap: wrap; gap: var(--js-space-2); justify-content: space-between; }
  h3 { color: var(--js-color-text-strong); font: var(--js-type-body-strong); margin: 0; }
  .theme-families { display: flex; flex-wrap: wrap; gap: var(--js-space-1); }
  .theme-family {
    align-items: center; background: var(--js-color-control); border: 1px solid var(--js-color-border-soft); border-radius: var(--js-radius-full);
    color: var(--js-color-text-muted); cursor: pointer; display: inline-flex; font: var(--js-type-caption); gap: var(--js-space-1);
    min-height: var(--js-target-min); padding: 0 var(--js-space-2);
    transition: background-color var(--js-duration-fast) var(--js-ease-standard), border-color var(--js-duration-fast) var(--js-ease-standard);
  }
  .theme-family:hover { background: var(--js-color-control-hover); color: var(--js-color-text); }
  .theme-family[aria-checked='true'] { background: var(--js-color-selected); border-color: var(--js-color-accent-border); color: var(--js-color-text-strong); }
  .theme-family-count { color: var(--js-color-text-subtle); font-variant-numeric: tabular-nums; }
  .theme-family[aria-checked='true'] .theme-family-count { color: var(--js-color-text); }

  /* Long lists scroll in place so fonts and display options stay within reach. */
  .theme-cards {
    align-content: start; display: grid; gap: var(--js-space-2); grid-auto-rows: max-content; grid-template-columns: repeat(auto-fill, minmax(7.5rem, 1fr));
    max-height: calc(var(--js-space-8) * 8); min-width: 0; overflow-y: auto; padding: var(--js-space-0-5); scrollbar-gutter: stable;
  }
  .theme-card {
    background: var(--js-color-surface-sunken); border: 1px solid var(--js-color-border-soft); border-radius: var(--js-radius-md);
    color: var(--js-color-text-muted); cursor: pointer; display: grid; font: var(--js-type-caption); min-width: 0; overflow: hidden; padding: 0; text-align: left;
    transition: border-color var(--js-duration-fast) var(--js-ease-standard), box-shadow var(--js-duration-fast) var(--js-ease-standard);
  }
  .theme-card:hover { border-color: var(--js-color-border); color: var(--js-color-text); }
  .theme-card[aria-checked='true'] { border-color: var(--js-color-accent); box-shadow: 0 0 0 1px var(--js-color-accent); color: var(--js-color-text-strong); }
  .theme-family:focus-visible, .theme-card:focus-visible { outline: 2px solid var(--js-color-accent); outline-offset: 2px; }
  .theme-card-swatch {
    background: var(--swatch-bg); border-bottom: 1px solid var(--js-color-border-soft); display: grid; gap: var(--js-space-1);
    grid-template-columns: 2fr 1fr 1fr; height: var(--js-space-8); padding: var(--js-space-1-5);
  }
  .theme-card-swatch i { border-radius: var(--js-radius-xs); }
  .swatch-surface { background: var(--swatch-surface); }
  .swatch-accent { background: var(--swatch-accent); }
  .swatch-text { background: var(--swatch-text); }
  .theme-card-label { overflow: hidden; padding: var(--js-space-1) var(--js-space-1-5) var(--js-space-1-5); text-overflow: ellipsis; white-space: nowrap; }
  .theme-card[aria-checked='true'] .theme-card-label { font-weight: var(--js-weight-semibold); }
  .theme-gallery-empty { color: var(--js-color-text-muted); font: var(--js-type-caption); margin: 0; }
  @media (prefers-reduced-motion: reduce) { .theme-family, .theme-card { transition: none; } }
  @media (forced-colors: active) {
    .theme-card[aria-checked='true'], .theme-family[aria-checked='true'] { outline: 2px solid Highlight; }
    .theme-card-swatch { forced-color-adjust: none; }
  }
</style>
