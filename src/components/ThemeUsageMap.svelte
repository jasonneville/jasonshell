<script lang="ts" module>
  import type { ThemeMapRegion } from '../lib/themeTokenUsage';

  export interface ThemeUsageSpotlight { token: string; label: string }

  /** Static containment of the schematic, so dimming never fades a spotlit region's ancestor. */
  const PARENT: Partial<Record<ThemeMapRegion, ThemeMapRegion>> = {
    'top-bar': 'backdrop', 'top-bar-button': 'top-bar', 'top-bar-active': 'top-bar',
    panel: 'backdrop', 'panel-title': 'panel', 'panel-muted': 'panel', divider: 'panel', input: 'panel',
    'row-hover': 'panel', 'row-selected': 'panel', card: 'panel', 'panel-text': 'card', 'panel-subtle': 'card',
    'editor-selection': 'panel', 'editor-selection-inactive': 'panel',
    'status-success': 'panel', 'status-warning': 'panel', 'status-error': 'panel', 'status-info': 'panel',
    'panel-button': 'panel', 'accent-button': 'panel', 'focus-ring': 'panel', 'accent-chip': 'panel', scrollbar: 'panel',
    terminal: 'backdrop', 'terminal-tabs': 'terminal', 'terminal-cursor': 'terminal',
    'bottom-bar': 'backdrop', 'taskbar-item': 'bottom-bar', 'taskbar-active': 'bottom-bar',
    'taskbar-attention': 'bottom-bar', 'taskbar-activity': 'bottom-bar',
    island: 'top-bar', 'notification-badge': 'top-bar-button', 'notification-toast': 'backdrop'
  };
</script>

<script lang="ts">
  import { resolveThemePaletteColor, THEME_PALETTE_TOKENS, type ThemePalette } from '../lib/themePalette';
  import { getThemeTokenUsage, THEME_MAP_REGIONS } from '../lib/themeTokenUsage';

  let { palette, spotlight = null, announced = null }: {
    /** Draft palette; the map paints from it, never from the editor's recovery colors. */
    palette: ThemePalette;
    /** Token shown now (focus, hover or Locate). */
    spotlight?: ThemeUsageSpotlight | null;
    /** Token announced politely (focus or Locate only, so pointer hover stays quiet). */
    announced?: ThemeUsageSpotlight | null;
  } = $props();

  // Own variables (`--map-*`) are set inline from the draft. The editor root remaps
  // --js-color-* to recovery colors, so the map must not read those.
  const mapStyle = $derived.by(() => THEME_PALETTE_TOKENS.map((token) => {
    try { return `--map-${token.slice(5)}: ${resolveThemePaletteColor(palette, token)}`; }
    catch { return ''; }
  }).filter(Boolean).join('; '));

  const usage = $derived(spotlight ? getThemeTokenUsage(spotlight.token) : null);
  const lit = $derived(new Set<ThemeMapRegion>(usage?.regions ?? []));
  const first = $derived(THEME_MAP_REGIONS.find((region) => lit.has(region)));
  const dimmed = $derived.by(() => {
    const out = new Set<ThemeMapRegion>();
    if (!lit.size) return out;
    const keep = new Set<ThemeMapRegion>();
    for (const region of lit) for (let node: ThemeMapRegion | undefined = region; node; node = PARENT[node]) keep.add(node);
    for (const region of THEME_MAP_REGIONS) {
      const parent = PARENT[region];
      // Fade the topmost non-spotlit region only; its children inherit the fade.
      if (!keep.has(region) && (!parent || keep.has(parent))) out.add(region);
    }
    return out;
  });
  const announcement = $derived(announced ? `${announced.label}. Used in ${getThemeTokenUsage(announced.token).summary}.` : '');

  function r(region: ThemeMapRegion) {
    return {
      'data-region': region,
      'data-spotlit': lit.has(region) ? '' : undefined,
      'data-dim': dimmed.has(region) ? '' : undefined,
      'data-callout': region === first ? spotlight?.label : undefined
    };
  }
</script>

<div class="theme-usage">
  <div class="map" role="img" aria-label={spotlight ? `Theme usage map: ${spotlight.label} highlighted` : 'Theme usage map: where each color is used in the shell'} style={mapStyle}>
    <div class="backdrop" {...r('backdrop')}>
      <div class="top-bar" {...r('top-bar')}>
        <span class="chip" {...r('top-bar-button')}>12:40<span class="badge" {...r('notification-badge')}>3</span></span>
        <span class="island" {...r('island')}><span class="wave"></span>Music</span>
        <span class="active" {...r('top-bar-active')}>Stack</span>
      </div>
      <div class="workspace">
        <div class="panel" {...r('panel')}>
          <span class="title" {...r('panel-title')}>Settings</span>
          <span class="muted" {...r('panel-muted')}>Appearance</span>
          <span class="divider" {...r('divider')}></span>
          <span class="input" {...r('input')}>Search</span>
          <span class="row hover" {...r('row-hover')}>Hovered row</span>
          <span class="row selected" {...r('row-selected')}>Selected row</span>
          <div class="card" {...r('card')}>
            <span class="text" {...r('panel-text')}>Card text</span>
            <span class="subtle" {...r('panel-subtle')}>Hint</span>
          </div>
          <span class="code"><span class="sel" {...r('editor-selection')}>let</span> x = <span class="sel-inactive" {...r('editor-selection-inactive')}>draft</span></span>
          <span class="chips">
            <span class="status success" {...r('status-success')}>OK</span>
            <span class="status warning" {...r('status-warning')}>Warn</span>
            <span class="status error" {...r('status-error')}>Error</span>
            <span class="status info" {...r('status-info')}>Info</span>
          </span>
          <span class="chips">
            <span class="button" {...r('panel-button')}>Cancel</span>
            <span class="button accent" {...r('accent-button')}>Save</span>
            <span class="button focused" {...r('focus-ring')}>Focus</span>
            <span class="tag" {...r('accent-chip')}>Tag</span>
          </span>
          <span class="scrollbar" {...r('scrollbar')}><span class="thumb"></span></span>
        </div>
        <div class="terminal" {...r('terminal')}>
          <span class="tabs" {...r('terminal-tabs')}>pwsh</span>
          <span class="prompt">PS&gt; npm run dev<span class="cursor" {...r('terminal-cursor')}></span></span>
        </div>
      </div>
      <div class="toast" {...r('notification-toast')}>
        <span class="mark ok"></span>Done
        <span class="mark failed"></span>Failed
      </div>
      <div class="bottom-bar" {...r('bottom-bar')}>
        <span class="task" {...r('taskbar-item')}>Code</span>
        <span class="task current" {...r('taskbar-active')}>Terminal</span>
        <span class="task attention" {...r('taskbar-attention')}>Mail</span>
        <span class="task busy" {...r('taskbar-activity')}>Build</span>
      </div>
    </div>
  </div>
  <p class="caption" aria-hidden="true">
    {#if spotlight && usage}<strong>{spotlight.label}</strong> · Used in {usage.summary}.{:else}Focus, hover or Locate a color to see where it is used.{/if}
  </p>
  <p class="visually-hidden" role="status" aria-live="polite">{announcement}</p>
</div>

<style>
  .theme-usage { display: grid; gap: var(--js-space-1); min-width: 0; }
  .map { border: 1px solid var(--js-recovery-border); border-radius: var(--js-radius-md); min-width: 0; overflow: hidden; }
  .backdrop {
    background: var(--map-color-bg); color: var(--map-color-text); display: grid; font-size: var(--js-text-caption);
    gap: var(--js-space-1-5); line-height: 1.25; min-width: 0; padding: var(--js-space-5) var(--js-space-1-5) var(--js-space-1-5);
  }
  [data-region] { position: relative; transition: opacity var(--js-duration-normal) var(--js-ease-standard); }
  [data-dim] { opacity: 0.3; }
  [data-spotlit] { outline: 2px solid var(--js-recovery-accent); outline-offset: 1px; z-index: 1; }
  .backdrop[data-spotlit] { outline-offset: -3px; }
  /* Decorative arrow pin on every spotlit region; three bobs (about 4.2s) then it rests (WCAG 2.2.2). */
  [data-spotlit]:not(.backdrop)::before {
    animation: map-bob var(--js-duration-pulse) var(--js-ease-standard) 3;
    border: var(--js-space-1) solid transparent; border-top-color: var(--js-recovery-accent); border-bottom-width: 0;
    content: ''; left: var(--js-space-1); pointer-events: none; position: absolute; top: calc(-1 * var(--js-space-2));
  }
  /* Label callout on the first spotlit region. */
  [data-callout]::after {
    background: var(--js-recovery-accent); border-radius: var(--js-radius-sm); color: var(--js-recovery-bg);
    content: attr(data-callout); font-size: var(--js-text-caption); font-weight: var(--js-weight-semibold); left: var(--js-space-3);
    line-height: 1.3; max-width: 10rem; overflow: hidden; padding: 0 var(--js-space-1); pointer-events: none; position: absolute;
    text-overflow: ellipsis; top: calc(-1 * var(--js-space-5)); white-space: nowrap; z-index: 2;
  }
  .backdrop[data-callout]::after { left: var(--js-space-1-5); top: var(--js-space-0-5); }
  @keyframes map-bob { 50% { transform: translateY(calc(-1 * var(--js-space-0-5))); } }
  @media (prefers-reduced-motion: reduce) {
    [data-region] { transition: none; }
    [data-spotlit]:not(.backdrop)::before { animation: none; }
  }

  /* Bars and component cues paint from the component slots (`--map-taskbar-*`, `--map-topbar-*`, ...), which follow
     their generic role until overridden; fallbacks keep the schematic whole if a slot is ever dropped. */
  .top-bar, .bottom-bar {
    align-items: center; border-radius: var(--js-radius-sm); display: flex; flex-wrap: wrap; gap: var(--js-space-1);
    min-width: 0; padding: var(--js-space-0-5) var(--js-space-1);
  }
  .top-bar {
    background: var(--map-topbar-bg, var(--map-bg-bar)); border-bottom: 1px solid var(--map-topbar-border, var(--map-color-border-soft));
    box-shadow: inset 0 1px 0 var(--map-inset-highlight); justify-content: space-between;
  }
  .bottom-bar {
    background: var(--map-taskbar-bg, var(--map-bg-bar)); border-top: 1px solid var(--map-taskbar-border, var(--map-color-border-soft));
    box-shadow: inset 0 1px 0 var(--map-inset-highlight); color: var(--map-taskbar-item-text, var(--map-color-text));
  }
  .chip {
    align-items: center; background: var(--map-color-surface-overlay); border: 1px solid var(--map-color-border-soft); border-radius: var(--js-radius-full);
    color: var(--map-topbar-clock-text, var(--map-color-text-muted)); display: inline-flex; gap: var(--js-space-0-5); padding: 0 var(--js-space-1-5);
  }
  .badge {
    --badge: var(--map-notification-badge-bg, var(--map-color-accent));
    background: var(--badge); border-radius: var(--js-radius-full); box-shadow: 0 0 0 1px var(--map-topbar-bg, var(--map-bg-bar));
    color: oklch(from var(--badge) clamp(0, (0.57 - l) * 1000, 1) 0 h); font-weight: var(--js-weight-semibold); line-height: 1.1; padding: 0 var(--js-space-0-5);
  }
  .island { align-items: center; background: var(--map-color-surface-overlay); border-radius: var(--js-radius-full); display: inline-flex; gap: var(--js-space-1); padding: 0 var(--js-space-1-5); }
  .wave { border-left: 2px solid var(--map-topbar-island-accent, var(--map-color-accent)); border-right: 2px solid var(--map-topbar-island-accent, var(--map-color-accent)); height: 0.7em; width: var(--js-space-1-5); }
  .toast {
    align-items: center; background: var(--map-notification-toast-bg, var(--map-bg-surface)); border: 1px solid var(--map-notification-toast-border, var(--map-color-border-soft));
    border-radius: var(--js-radius-sm); display: flex; flex-wrap: wrap; gap: var(--js-space-1); justify-self: end; min-width: 0; padding: 0 var(--js-space-1-5);
  }
  .mark { border-radius: var(--js-radius-full); display: inline-block; height: 0.6em; width: 0.6em; }
  .mark.ok { background: var(--map-notification-toast-success, var(--map-color-success-border)); }
  .mark.failed { background: var(--map-notification-toast-failed, var(--map-color-error-border)); border-radius: 0; transform: rotate(45deg); }
  .active { background: var(--map-color-accent-soft); border-radius: var(--js-radius-sm); box-shadow: inset 0 0 0 1px var(--map-color-accent-border); color: var(--map-color-text-strong); padding: 0 var(--js-space-1-5); }
  .workspace { display: grid; gap: var(--js-space-2); grid-template-columns: repeat(auto-fit, minmax(9rem, 1fr)); min-width: 0; }
  .panel {
    align-content: start; background: var(--map-bg-surface); border: 1px solid var(--map-color-border); border-radius: var(--js-radius-md);
    box-shadow: 0 8px 20px var(--map-shadow-panel); display: grid; gap: var(--js-space-1); min-width: 0;
    padding: var(--js-space-1-5) var(--js-space-4) var(--js-space-1-5) var(--js-space-1-5);
  }
  .panel > *, .card > *, .terminal > * { min-width: 0; overflow-wrap: anywhere; }
  .title { color: var(--map-color-text-strong); font-weight: var(--js-weight-semibold); }
  .muted { color: var(--map-color-text-muted); }
  .divider { background: var(--map-color-border-soft); height: 1px; }
  .input { background: var(--map-color-surface-sunken); border: 1px solid var(--map-color-border); border-radius: var(--js-radius-sm); padding: 0 var(--js-space-1); }
  .row { border-radius: var(--js-radius-sm); padding: 0 var(--js-space-1); }
  .hover { background: var(--map-color-control-hover); }
  .selected { background: var(--map-color-selected); color: var(--map-color-text-strong); }
  .card { background: var(--map-color-surface-raised); border-radius: var(--js-radius-sm); box-shadow: 0 4px 12px var(--map-shadow-raised), inset 0 1px 0 var(--map-inset-highlight); display: grid; padding: var(--js-space-1); }
  .text { color: var(--map-color-text); }
  .subtle { color: var(--map-color-text-subtle); }
  .code { background: var(--map-color-surface-sunken); border-radius: var(--js-radius-sm); font-family: var(--js-font-mono); padding: 0 var(--js-space-1); }
  .sel { background: var(--map-stack-editor-selection); }
  .sel-inactive { background: var(--map-stack-editor-selection-inactive); }
  .chips { display: flex; flex-wrap: wrap; gap: var(--js-space-1); }
  .status, .button, .tag { border: 1px solid transparent; border-radius: var(--js-radius-sm); padding: 0 var(--js-space-1); }
  .success { background: var(--map-color-success); border-color: var(--map-color-success-border); }
  .warning { background: var(--map-color-warning); border-color: var(--map-color-warning-border); }
  .error { background: var(--map-color-error); border-color: var(--map-color-error-border); color: var(--map-color-error-text); }
  .info { background: var(--map-color-info); border-color: var(--map-color-border); }
  .button { background: var(--map-bg-control); border-color: var(--map-color-border); }
  .accent { background: var(--map-color-accent); border-color: transparent; color: oklch(from var(--map-color-accent) clamp(0, (0.57 - l) * 1000, 1) 0 h); font-weight: var(--js-weight-semibold); }
  .focused { box-shadow: 0 0 0 2px var(--map-focus-ring); }
  .tag { background: var(--map-color-accent-soft); border-color: var(--map-color-accent-border); }
  .scrollbar { background: var(--map-scrollbar-track); border-radius: var(--js-radius-full); bottom: var(--js-space-1-5); position: absolute; right: var(--js-space-1); top: var(--js-space-1-5); width: var(--js-space-1-5); }
  .thumb { background: var(--map-scrollbar-thumb); border-radius: var(--js-radius-full); height: 40%; left: 0; position: absolute; right: 0; top: 15%; }
  .terminal {
    /* Surface composited over Background, as the real terminal does: an inset fill layers above the base color. */
    align-content: start; background: var(--map-color-bg); box-shadow: inset 0 0 0 100vmax var(--map-color-surface);
    border: 1px solid var(--map-color-border-soft); border-radius: var(--js-radius-md); color: var(--map-color-text); display: grid;
    font-family: var(--js-font-mono); gap: var(--js-space-1); min-width: 0; padding: var(--js-space-1);
  }
  /* Active terminal tab: the header fill mixed with the tab tint, as TerminalPanelSurface.css does. */
  .tabs {
    background: color-mix(in srgb, var(--map-terminal-header-bg, var(--map-bg-bar)) 76%, var(--map-terminal-tab-active-tint, var(--map-color-accent)) 24%);
    border: 1px solid var(--map-color-border-soft); border-radius: var(--js-radius-sm); color: var(--map-terminal-tab-active-text, var(--map-color-text-strong));
    justify-self: start; padding: 0 var(--js-space-1-5);
  }
  .cursor { background: var(--map-terminal-cursor, var(--map-color-accent)); display: inline-block; height: 1em; margin-left: var(--js-space-0-5); vertical-align: text-bottom; width: 0.5em; }
  /* Taskbar tiles blend from the bar fill as BottomBar.css does: idle 7% tile tint, active 24% active tint. */
  .task {
    background: color-mix(in srgb, var(--map-taskbar-bg, var(--map-bg-bar)) 93%, var(--map-taskbar-item-tint, var(--map-color-text)) 7%);
    border: 1px solid var(--map-taskbar-item-border, var(--map-color-border)); border-radius: var(--js-radius-sm); padding: 0 var(--js-space-1-5);
  }
  .current { background: color-mix(in srgb, var(--map-taskbar-bg, var(--map-bg-bar)) 76%, var(--map-taskbar-item-active-tint, var(--map-color-accent)) 24%); }
  .attention { box-shadow: inset 0 3px 0 var(--map-taskbar-attention, var(--map-color-warning-border)); padding-top: 3px; }
  .busy { box-shadow: inset 0 -2px 0 var(--map-taskbar-activity, var(--map-color-accent)); }
  .caption { color: var(--js-recovery-text-muted); font-size: var(--js-text-caption); line-height: 1.5; margin: 0; min-height: 3em; }
  .caption strong { color: var(--js-recovery-text); }
  .visually-hidden { clip-path: inset(50%); height: 1px; margin: -1px; overflow: hidden; position: absolute; white-space: nowrap; width: 1px; }
</style>
