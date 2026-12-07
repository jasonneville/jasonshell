<script lang="ts">
  import { onMount, tick } from 'svelte';
  import { Button, Select } from '../ui';
  import StackConfirmDialog from './StackConfirmDialog.svelte';
  import ThemeColorField from './ThemeColorField.svelte';
  import ThemeUsageMap, { type ThemeUsageSpotlight } from './ThemeUsageMap.svelte';
  import ThemeGallery, { type GalleryTheme } from '../features/settings/appearance/ThemeGallery.svelte';
  import {
    getSavedThemeState, requestShellThemeSelection, shellThemeOptions, subscribeShellThemes
  } from '../lib/themes';
  import {
    createCustomTheme, getPresetThemePalette, getThemePaletteColorLayers, resetThemePaletteColorLayer,
    resolveThemePaletteColor, setThemePaletteColor, THEME_PALETTE_TOKENS,
    type CustomTheme, type ThemePalette
  } from '../lib/themePalette';
  import { createThemeEditor, deleteCustomTheme, subscribeThemePreview } from '../lib/themePreview';
  import { getUiStateNotice, setUiStateNotice, subscribeUiStateNotice } from '../lib/uiState';
  import { COMPONENT_THEME_GROUPS, COMPONENT_THEME_SLOTS, isComponentThemeSlot, linkedThemeToken } from '../lib/componentThemeSlots';

  let saved = $state.raw(getSavedThemeState());
  let themeList = $state.raw(shellThemeOptions());
  const options = $derived(themeList.map((theme) => ({ value: theme.id, label: theme.label })));
  let draft = $state.raw<CustomTheme | null>(null);
  let editor: ReturnType<typeof createThemeEditor> | null = null;
  let original = '';
  let error = $state('');
  let status = $state('');
  /** Note from the one-time migration (for example themes that could not be carried over). */
  let migrationNotice = $state(getUiStateNotice());
  /** A save is in flight: the draft is frozen and a second Save is ignored. */
  let saving = $state(false);
  let invalidFields = $state<string[]>([]);
  let fieldGeneration = $state(0);
  let nameInput = $state<HTMLInputElement>();
  let editorRoot = $state<HTMLElement>();
  /** Holds the editor's dialogs; moved to the panel root so a prompt shows even while Appearance is hidden. */
  let dialogHost = $state<HTMLElement>();
  let previewRoot = $state<HTMLElement>();
  /** The theme card that asked for a selection, so a draft-discard prompt can return focus to it. */
  let selectionOrigin: HTMLElement | null = null;
  let confirmation = $state<
    | { kind: 'discard'; id: string; origin: HTMLElement | null }
    | { kind: 'delete'; id: string; expectedRevision: number; label: string; origin: HTMLElement | null }
    | null
  >(null);
  let draftOrigin: { element: HTMLElement; label: string | null; text: string } | null = null;
  let selectionAnswer: ((answer: boolean) => void) | null = null;
  /** Dialogs that currently defer the selection prompt; each hold is released exactly once. */
  let selectionPromptHolds = 0;
  let settleDeferredSelection: ((resume: boolean) => void) | null = null;
  /** Locate: one field flashes its token in the real shell; the editor's timer mirrors the flash length. */
  const LOCATE_MS = 2400;
  type FieldSpot = ThemeUsageSpotlight & { key: string };
  let locating = $state.raw<FieldSpot | null>(null);
  let locateTimer: ReturnType<typeof setTimeout> | undefined;
  let focusSpot = $state.raw<FieldSpot | null>(null);
  let hoverSpot = $state.raw<FieldSpot | null>(null);
  let announcedSpot = $state.raw<FieldSpot | null>(null);
  const spotlight = $derived(locating ?? hoverSpot ?? focusSpot);
  const core = [
    ['--js-color-bg', 'Background'], ['--js-color-surface', 'Surface'],
    ['--js-color-surface-raised', 'Raised surface'], ['--js-color-text', 'Text'],
    ['--js-color-text-muted', 'Muted text'], ['--js-color-accent', 'Accent'], ['--js-color-border', 'Border']
  ] as const;
  const advanced = THEME_PALETTE_TOKENS.filter((token) => !core.some(([coreToken]) => coreToken === token) && !isComponentThemeSlot(token));
  /** Component slots by group; only slots the palette engine actually carries. */
  const componentGroups = COMPONENT_THEME_GROUPS.map((name) => ({
    name, slots: COMPONENT_THEME_SLOTS.filter((slot) => slot.group === name && THEME_PALETTE_TOKENS.includes(slot.token))
  })).filter((group) => group.slots.length > 0);
  const componentsId = $props.id();
  /** Group disclosures start collapsed (36+ fields) and keep their state across Reset colors. */
  let openGroups = $state<Record<string, boolean>>({});
  /** Per group: slots changed from the draft's starting palette, and slots holding an invalid entry. */
  const groupState = $derived.by(() => Object.fromEntries(componentGroups.map(({ name, slots }) => [name, {
    changed: draft ? slots.filter((slot) => draft!.palette[slot.token] !== draft!.startingPalette[slot.token]).length : 0,
    invalid: slots.filter((slot) => invalidFields.includes(slot.token)).length
  }])));
  const selectedCustom = $derived(saved.customThemes.find((theme) => theme.id === saved.selectedId));
  const dirty = $derived(draft !== null && JSON.stringify(draft) !== original);
  const nameValid = $derived(Boolean(draft?.label.trim()) && (draft?.label.trim().length ?? 0) <= 80);
  const contrast = $derived(draft ? contrastWarnings(draft) : []);
  /** Foreground roles that get an inline contrast estimate: [surface token, surface label, suggested ratio]. */
  const CONTRAST_ROLES: Record<string, readonly [string, string, number]> = {
    '--js-color-text': ['--js-color-surface', 'surface', 4.5],
    '--js-color-text-muted': ['--js-color-surface', 'surface', 4.5],
    '--js-color-text-strong': ['--js-color-surface', 'surface', 4.5],
    '--js-color-text-subtle': ['--js-color-surface', 'surface', 3],
    '--js-color-accent': ['--js-color-surface', 'surface', 3]
  };
  const fieldContrast = $derived.by(() => {
    const out: Record<string, { ratio: number; target: number; against: string }> = {};
    if (!draft) return out;
    for (const [token, [surfaceToken, against, target]] of Object.entries(CONTRAST_ROLES)) {
      try { out[token] = { ratio: contrastRatio(draft, token, surfaceToken), target, against }; } catch { /* unresolved color: no hint */ }
    }
    return out;
  });
  /** Cards paint from each theme's own palette; customs come from the saved collection. */
  const galleryThemes = $derived(themeList.map((theme): GalleryTheme => {
    const custom = saved.customThemes.find((candidate) => candidate.id === theme.id);
    return { id: theme.id, label: theme.label, mode: theme.mode, custom: Boolean(custom), swatch: swatch(custom?.palette ?? getPresetThemePalette(theme.id)) };
  }));
  /** Live preview: the draft while one is open, otherwise the saved selection. */
  const previewPalette = $derived<ThemePalette>(draft?.palette ?? selectedCustom?.palette ?? getPresetThemePalette(saved.selectedId));
  const selectedLabel = $derived(options.find((option) => option.value === saved.selectedId)?.label ?? 'Theme');

  onMount(() => {
    const stopNotice = subscribeUiStateNotice((message) => { migrationNotice = message; });
    const unsubscribe = subscribeShellThemes((state) => {
      saved = state;
      themeList = shellThemeOptions();
    });
    const unsubscribePreview = subscribeThemePreview((state) => {
      if (state.error) error = state.error;
      if (!state.active && editor) {
        settleDeferredSelection?.(false);
        clearLocate();
        clearSpots();
        editor = null;
        draft = null;
        invalidFields = [];
      }
    });
    return () => {
      stopNotice();
      unsubscribe();
      unsubscribePreview();
      settleDeferredSelection?.(false);
      selectionAnswer?.(false);
      clearLocate();
      editor?.dispose();
    };
  });

  function currentOrigin() {
    return document.activeElement instanceof HTMLElement ? document.activeElement : null;
  }

  /** True while an open draft differs from where it started; reactive when read from markup or $derived. */
  export function isDirty(): boolean {
    return dirty;
  }

  /** Current inline error, else the migration notice; reactive when read from markup or $derived (sidebar badge). */
  export function notice(): string | null {
    return error || migrationNotice || null;
  }

  export function deferSelectionPrompt(): boolean {
    if (confirmation) return false;
    selectionPromptHolds += 1;
    return true;
  }

  export function resumeSelectionPrompt() {
    if (selectionPromptHolds === 0) return;
    selectionPromptHolds -= 1;
    if (selectionPromptHolds === 0) settleDeferredSelection?.(true);
  }

  async function selectionRequested(id: string, expiresAt?: number): Promise<boolean> {
    const card = selectionOrigin;
    selectionOrigin = null;
    if (selectionPromptHolds > 0) {
      const resume = await new Promise<boolean>((resolve) => {
        const timer = setTimeout(() => settleDeferredSelection?.(false), Math.max(0, (expiresAt ?? Date.now()) - Date.now()));
        settleDeferredSelection = (allowed) => {
          clearTimeout(timer);
          settleDeferredSelection = null;
          resolve(allowed);
        };
      });
      if (!resume || !draft || (expiresAt !== undefined && Date.now() >= expiresAt)) return false;
    }
    if (!draft) return Promise.resolve(true);
    if (confirmation) return Promise.resolve(false);
    return new Promise((resolve) => {
      selectionAnswer = resolve;
      confirmation = {
        kind: 'discard', id,
        // The listbox is hidden as soon as its option is selected; restoring
        // focus there loses it to body. Return to the card or the persistent theme trigger.
        origin: (card?.isConnected ? card : null) ?? editorRoot?.querySelector<HTMLButtonElement>('.melt-select-trigger') ?? currentOrigin()
      };
    });
  }

  /** A theme card: the same Rust-owned selection as the Theme select. */
  function selectThemeCard(id: string, origin: HTMLElement) {
    if (id === saved.selectedId) return;
    selectionOrigin = origin;
    void selectTheme(id).finally(() => { if (selectionOrigin === origin) selectionOrigin = null; });
  }

  async function selectTheme(id: string) {
    error = '';
    status = '';
    try { await requestShellThemeSelection(id); }
    catch (reason) { showError(reason, 'Could not select theme. Save or cancel the draft in Settings, then retry.'); }
  }

  function startDraft(copy: boolean, custom = selectedCustom, origin = currentOrigin()) {
    if (draft) return;
    error = '';
    status = '';
    try {
      const source = custom ?? saved.selectedId;
      const sourceLabel = custom?.label ?? options.find((option) => option.value === saved.selectedId)?.label ?? 'Theme';
      const sourceDraft = copy ? createCustomTheme(source, `${sourceLabel.slice(0, 75)} copy`) : source;
      editor = createThemeEditor(sourceDraft, { onSelectionRequest: selectionRequested });
      draft = editor.getDraft();
      draftOrigin = origin ? { element: origin, label: origin.getAttribute('aria-label'), text: origin.textContent?.trim() ?? '' } : null;
      original = JSON.stringify(draft);
      invalidFields = [];
      fieldGeneration += 1;
      clearSpots();
      void tick().then(() => { nameInput?.focus(); nameInput?.select(); });
    } catch (reason) { showError(reason, 'Could not open a theme draft. Try again.'); }
  }

  function updateDraft(next: CustomTheme) {
    if (!editor) return;
    error = '';
    draft = next;
    // Name input may be temporarily empty. Keep the last valid preview until
    // the whole draft validates, without losing the user's intermediate name.
    if (!next.label.trim() || next.label.trim().length > 80) return;
    // update() ends any running flash; keep the pressed state in step.
    clearLocate();
    try { editor.update({ ...next, label: next.label.trim() }); }
    catch (reason) { showError(reason, 'Preview could not update. Correct the color and retry.'); }
  }

  function changeColor(token: string, value: string, layerIndex = 0) {
    if (!draft) return;
    try { updateDraft({ ...draft, palette: setThemePaletteColor(draft.palette, token, value, undefined, layerIndex) }); }
    catch (reason) { showError(reason, 'Color could not update. Use a valid hexadecimal color.'); }
  }

  function resetColor(token: string, layerIndex?: number) {
    if (!draft) return;
    updateDraft({ ...draft, palette: layerIndex === undefined
      ? { ...draft.palette, [token]: draft.startingPalette[token] }
      : resetThemePaletteColorLayer(draft.palette, draft.startingPalette, token, layerIndex) });
  }

  function resetColors() {
    if (!draft) return;
    updateDraft({ ...draft, palette: { ...draft.startingPalette } });
    invalidFields = [];
    fieldGeneration += 1;
  }

  function cancelDraft() {
    clearLocate();
    clearSpots();
    try {
      editor?.cancel();
      editor?.dispose();
      editor = null;
      draft = null;
      invalidFields = [];
      error = '';
      status = 'Draft discarded. Current saved theme restored.';
      restoreDraftFocus();
    } catch (reason) { showError(reason, 'Could not restore the saved theme. Retry Cancel.'); }
  }

  function restoreDraftFocus() {
    const origin = draftOrigin;
    draftOrigin = null;
    void tick().then(() => {
      const buttons = Array.from(editorRoot?.querySelectorAll<HTMLButtonElement>('button') ?? []);
      const replacement = buttons.find((button) => origin && (origin.label
        ? button.getAttribute('aria-label') === origin.label
        : button.textContent?.trim() === origin.text));
      const target = origin?.element.isConnected ? origin.element : replacement;
      if (target && !target.closest('details:not([open])')) target.focus();
      else editorRoot?.querySelector<HTMLButtonElement>('.melt-select-trigger')?.focus();
    });
  }

  async function saveDraft() {
    if (saving || !editor || !draft || !nameValid || invalidFields.length) return;
    saving = true;
    clearLocate();
    try {
      const currentEditor = editor;
      currentEditor.update({ ...draft, label: draft.label.trim() });
      const result = await currentEditor.save();
      currentEditor.dispose();
      editor = null;
      draft = null;
      clearSpots();
      status = `Saved and applied ${result.label}.`;
      error = '';
    } catch (reason) { showError(reason, 'Theme was not saved. Draft and preview retained. Free storage space or delete an unused theme, then retry.'); }
    finally { saving = false; }
  }

  function requestDelete(id = selectedCustom?.id) {
    const target = saved.customThemes.find((theme) => theme.id === id);
    if (!target) return;
    confirmation = { kind: 'delete', id: target.id, expectedRevision: target.revision, label: target.label, origin: currentOrigin() };
  }

  function closeConfirmation(accepted: boolean) {
    const pending = confirmation;
    if (!pending) return;
    confirmation = null;
    if (pending.kind === 'discard') {
      selectionAnswer?.(accepted);
      selectionAnswer = null;
    } else if (accepted) {
      deleteCustomTheme(pending.id, pending.expectedRevision).then(() => {
        status = `Deleted ${pending.label}.`;
        error = '';
      }).catch((reason) => showError(reason, 'Theme could not be deleted. Retry after saving or cancelling any draft.'));
    }
    // Two ticks: after the dialog's own focus return, which is a no-op when its origin sits on a hidden page.
    void tick().then(() => tick()).then(() => ensureVisibleFocus(pending.origin));
  }

  function isShown(element: Element | null | undefined): element is HTMLElement {
    if (!(element instanceof HTMLElement) || !element.isConnected || element.closest('[hidden]')) return false;
    return typeof element.checkVisibility === 'function' ? element.checkVisibility() : true;
  }

  /** Pages stay mounted, so a prompt can close while Appearance is hidden: never leave focus on body or a hidden control.
      Falls back to the Appearance sidebar button (the frame's nav, queried from the document). */
  function ensureVisibleFocus(origin: HTMLElement | null) {
    const active = document.activeElement;
    if (active !== document.body && isShown(active) && !dialogHost?.contains(active)) return;
    const appearanceButton = Array.from(document.querySelectorAll<HTMLElement>('nav[aria-label="Settings sections"] button'))
      .find((button) => (button.getAttribute('aria-label') ?? button.textContent ?? '').trim().startsWith('Appearance'));
    const target = [origin, editorRoot?.querySelector<HTMLElement>('.melt-select-trigger'), appearanceButton].find(isShown);
    target?.focus();
  }

  export function resetPresentationTheme() {
    if (confirmation) closeConfirmation(false);
    cancelDraft();
    void selectTheme('base-dark');
  }

  function showError(reason: unknown, fallback: string) {
    error = reason instanceof Error ? reason.message : fallback;
  }

  function prefersReducedMotion() {
    return typeof matchMedia === 'function' && matchMedia('(prefers-reduced-motion: reduce)').matches;
  }

  function clearLocate() {
    clearTimeout(locateTimer);
    locateTimer = undefined;
    locating = null;
  }

  function clearSpots() {
    focusSpot = hoverSpot = announcedSpot = null;
  }

  function locate(spot: FieldSpot) {
    if (!editor) return;
    if (locating?.key === spot.key) {
      clearLocate();
      try { editor.stopFlash(); } catch (reason) { showError(reason, 'Could not stop the highlight. Retry Locate.'); }
      return;
    }
    clearLocate();
    try { editor.flash(spot.token, { durationMs: LOCATE_MS, reducedMotion: prefersReducedMotion() }); }
    catch (reason) { showError(reason, 'Could not highlight this color in the shell.'); return; }
    locating = spot;
    announcedSpot = spot;
    locateTimer = setTimeout(() => { locateTimer = undefined; locating = null; }, LOCATE_MS);
    revealPreview();
  }

  /** Locate keeps the Live preview on screen: when stacked it is not sticky, so bring it into view without moving focus.
      The flash lasts LOCATE_MS, so the jump is immediate rather than an animated scroll. */
  function revealPreview() {
    const preview = previewRoot;
    if (!preview) return;
    let scroller: HTMLElement | null = preview.parentElement;
    while (scroller && !/(auto|scroll)/.test(getComputedStyle(scroller).overflowY)) scroller = scroller.parentElement;
    const box = preview.getBoundingClientRect();
    const view = scroller?.getBoundingClientRect() ?? { top: 0, bottom: window.innerHeight };
    const shown = Math.min(box.bottom, view.bottom) - Math.max(box.top, view.top);
    if (shown >= Math.min(box.height, view.bottom - view.top) * 0.4) return;
    preview.scrollIntoView?.({ block: 'nearest', behavior: 'instant' });
  }

  /** Portal: the panel root (or body) is never `hidden`, unlike an inactive Settings page. Removed with the editor. */
  function portal(node: HTMLElement) {
    const target = node.parentElement?.closest<HTMLElement>('main') ?? document.body;
    target.appendChild(node);
    return () => node.remove();
  }

  function spotlightField(spot: FieldSpot, kind: 'focus' | 'blur' | 'hover' | 'leave') {
    if (kind === 'focus') {
      focusSpot = spot;
      if (announcedSpot?.key !== spot.key) announcedSpot = spot;
    } else if (kind === 'blur') { if (focusSpot?.key === spot.key) focusSpot = null; }
    else if (kind === 'hover') hoverSpot = spot;
    else if (hoverSpot?.key === spot.key) hoverSpot = null;
  }

  function fieldValidity(token: string, valid: boolean) {
    invalidFields = valid ? invalidFields.filter((field) => field !== token) : [...new Set([...invalidFields, token])];
  }

  /** Last control focused inside the open confirmation, so a stray focus move returns there, not to the first button. */
  let lastDialogFocus: HTMLElement | null = null;

  function containConfirmationFocus(event: FocusEvent) {
    if (!confirmation) { lastDialogFocus = null; return; }
    const dialog = dialogHost?.querySelector<HTMLElement>('[role="alertdialog"]');
    if (!dialog || !(event.target instanceof Node)) return;
    if (dialog.contains(event.target)) {
      if (event.target instanceof HTMLElement) lastDialogFocus = event.target;
      return;
    }
    // A closing Melt picker restores its trigger 10-60ms after the shared dialog's initial-focus tick. Keep that
    // restoration inside the modal, on the control the user last reached (they may already have tabbed on).
    const target = lastDialogFocus?.isConnected && dialog.contains(lastDialogFocus) ? lastDialogFocus : dialog.querySelector<HTMLButtonElement>('.stack-confirm-actions button');
    target?.focus();
  }

  function rgba(theme: CustomTheme, token: string, layerIndex = 0): [number, number, number, number] {
    const value = resolveThemePaletteColor(theme.palette, token, layerIndex);
    if (value === 'transparent') return [0, 0, 0, 0];
    if (value.startsWith('#')) {
      let digits = value.slice(1);
      if (digits.length <= 4) digits = [...digits].map((digit) => digit + digit).join('');
      return [parseInt(digits.slice(0, 2), 16), parseInt(digits.slice(2, 4), 16), parseInt(digits.slice(4, 6), 16), digits.length === 8 ? parseInt(digits.slice(6), 16) / 255 : 1];
    }
    const rgb = value.match(/^rgba?\(([^()]*)\)$/);
    if (rgb) {
      const channels = rgb[1].split(',').map(Number);
      return [channels[0], channels[1], channels[2], channels[3] ?? 1];
    }
    if (typeof document === 'undefined') return [0, 0, 0, 1];
    const canvas = document.createElement('canvas');
    canvas.width = canvas.height = 1;
    const context = canvas.getContext('2d');
    if (!context) return [0, 0, 0, 1];
    context.fillStyle = value;
    context.fillRect(0, 0, 1, 1);
    const pixel = context.getImageData(0, 0, 1, 1).data;
    return [pixel[0], pixel[1], pixel[2], pixel[3] / 255];
  }

  function fieldColor(theme: CustomTheme, token: string, layerIndex = 0) {
    const [r, g, b, a] = rgba(theme, token, layerIndex);
    return `rgba(${r}, ${g}, ${b}, ${a})`;
  }

  function over(foreground: number[], background: number[]): number[] {
    return foreground.slice(0, 3).map((channel, index) => channel * foreground[3] + background[index] * (1 - foreground[3]));
  }

  function luminance(color: number[]) {
    return color.map((channel) => channel / 255).map((channel) => channel <= .04045 ? channel / 12.92 : ((channel + .055) / 1.055) ** 2.4)
      .reduce((sum, channel, index) => sum + channel * [.2126, .7152, .0722][index], 0);
  }

  /** Estimated ratio of a foreground over its surface, both composited over the configured background (black when unknown). */
  function contrastRatio(theme: CustomTheme, foregroundToken: string, surfaceToken: string): number {
    const background = over(rgba(theme, '--js-color-bg'), [0, 0, 0]);
    const surface = over(rgba(theme, surfaceToken), background);
    const foreground = over(rgba(theme, foregroundToken), surface);
    const light = luminance(foreground), dark = luminance(surface);
    return (Math.max(light, dark) + .05) / (Math.min(light, dark) + .05);
  }

  function swatch(palette: ThemePalette): GalleryTheme['swatch'] {
    const color = (token: string) => { try { return resolveThemePaletteColor(palette, token); } catch { return 'transparent'; } };
    return { bg: color('--js-color-bg'), surface: color('--js-color-surface-raised'), accent: color('--js-color-accent'), text: color('--js-color-text') };
  }

  function contrastWarnings(theme: CustomTheme): string[] {
    const backdrop = rgba(theme, '--js-color-bg');
    const pairs = [
      ['Text / surface', '--js-color-text', '--js-color-surface', 4.5],
      ['Muted text / surface', '--js-color-text-muted', '--js-color-surface', 4.5],
      ['Text / control', '--js-color-text', '--js-color-control', 4.5],
      ['Accent / surface', '--js-color-accent', '--js-color-surface', 3],
      ['Border / surface', '--js-color-border', '--js-color-surface', 3]
    ] as const;
    const warnings: string[] = [];
    if (backdrop[3] < 1) warnings.push('Background is transparent: desktop backdrop is unknown; contrast estimates cannot certify readability.');
    for (const [label, foregroundToken, surfaceToken, target] of pairs) {
      const ratio = contrastRatio(theme, foregroundToken, surfaceToken);
      if (ratio < target) warnings.push(`${label}: ${ratio.toFixed(2)}:1 (suggested ${target}:1).`);
    }
    return warnings;
  }

  /** Name a linked slot follows: the core field's label when it has one, else the Advanced field's label. */
  function linkedName(value: string): string | null {
    const target = linkedThemeToken(value);
    if (!target) return null;
    return core.find(([token]) => token === target)?.[1] ?? COMPONENT_THEME_SLOTS.find((slot) => slot.token === target)?.label ?? tokenLabel(target);
  }

  function tokenLabel(token: string) {
    return token.replace(/^--js-/, '').replaceAll('-', ' ').replace(/^./, (letter) => letter.toUpperCase()) + (/shadow|focus-ring|inset-highlight/.test(token) ? ' tint' : '');
  }
</script>

<svelte:document onfocusin={containConfirmationFocus} />

<section class="theme-editor" data-js-theme-scope aria-label="Custom theme editor" bind:this={editorRoot}>
  <div class="theme-studio">
    <div class="theme-studio-controls">
      <ThemeGallery themes={galleryThemes} selectedId={saved.selectedId} onselect={selectThemeCard} />
      <div data-setting-id="appearance.theme"><Select label="Theme" value={saved.selectedId} {options} onchange={selectTheme} /></div>
      {#if !draft}
        <div class="theme-editor-actions" data-setting-id="appearance.theme-colors">
          <Button onclick={(event) => startDraft(true, selectedCustom, event.currentTarget as HTMLElement)}>Create copy</Button>
          {#if selectedCustom}
            <Button onclick={(event) => startDraft(false, selectedCustom, event.currentTarget as HTMLElement)}>Edit theme</Button>
            <Button onclick={(event) => startDraft(true, selectedCustom, event.currentTarget as HTMLElement)}>Duplicate theme</Button>
            <Button variant="danger" onclick={() => requestDelete()}>Delete theme</Button>
          {/if}
        </div>
        <p class="theme-editor-help">Built-in themes stay unchanged. Create a named copy to customize shared shell colors.</p>
        {#if saved.customThemes.length}
          <details class="theme-saved-list"><summary>Manage saved themes ({saved.customThemes.length})</summary>
            <ul>{#each saved.customThemes as custom (custom.id)}<li>
              <strong>{custom.label}{custom.id === saved.selectedId ? ' · active' : ''}</strong>
              <div class="theme-editor-actions">
                <Button aria-label={`Edit ${custom.label}`} onclick={(event) => startDraft(false, custom, event.currentTarget as HTMLElement)}>Edit</Button>
                <Button aria-label={`Duplicate ${custom.label}`} onclick={(event) => startDraft(true, custom, event.currentTarget as HTMLElement)}>Duplicate</Button>
                <Button variant="danger" aria-label={`Delete ${custom.label}`} onclick={() => requestDelete(custom.id)}>Delete</Button>
              </div>
            </li>{/each}</ul>
          </details>
        {/if}
      {:else}
        <div class="theme-editor-heading" data-setting-id="appearance.theme-colors"><h3>Theme colors</h3><span>{dirty ? 'Unsaved changes' : 'Draft · not saved'}</span></div>
        <p class="theme-editor-help">Base: {options.find((option) => option.value === draft?.baseBuiltinId)?.label ?? draft.baseBuiltinId} · {draft.mode}. Changes preview immediately. Hiding Settings keeps this draft; restart loads only saved themes.</p>
        <label class="theme-name" inert={saving}><span>Theme name</span><input bind:this={nameInput} type="text" value={draft.label} maxlength="80" aria-invalid={!nameValid} oninput={(event) => draft && updateDraft({ ...draft, label: event.currentTarget.value })} /></label>
        {#if !nameValid}<p class="theme-editor-error">Enter a name of 1–80 characters.</p>{/if}
        {#key fieldGeneration}
          <div class="theme-color-list" inert={saving}>
            {#each core as [token, label] (token)}
              {@const spot = { key: `${token}:0`, token, label }}
              <ThemeColorField {label} value={draft.palette[token]} resolved={fieldColor(draft, token)} onChange={(value) => changeColor(token, value)} onReset={() => resetColor(token)} onValidityChange={(valid) => fieldValidity(token, valid)}
                contrast={fieldContrast[token] ?? null}
                locating={locating?.key === spot.key} onLocate={() => locate(spot)} onSpotlight={(kind) => spotlightField(spot, kind)} />
            {/each}
          </div>
          {#if componentGroups.length}
            <section class="theme-components" aria-labelledby={`${componentsId}-components`}>
              <h4 id={`${componentsId}-components`}>Components</h4>
              <p class="theme-editor-help">Color one part of the shell. Each part follows its general color until you change it; Reset links it again.</p>
              {#each componentGroups as group (group.name)}
                {@const tally = groupState[group.name]}
                <details class="theme-component-group" open={openGroups[group.name] ?? false} ontoggle={(event) => { openGroups[group.name] = event.currentTarget.open; }}>
                  <summary>{group.name}<span class="theme-component-meta">{group.slots.length} colors{tally.changed ? ` · ${tally.changed} changed` : ''}{#if tally.invalid}<span class="theme-component-invalid"> · {tally.invalid} invalid</span>{/if}</span></summary>
                  <div class="theme-color-list" role="group" aria-label={`${group.name} colors`} inert={saving}>
                    {#each group.slots as slot (slot.token)}
                      {@const spot = { key: `${slot.token}:0`, token: slot.token, label: slot.label.startsWith(group.name) ? slot.label : `${group.name}: ${slot.label}` }}
                      <ThemeColorField label={slot.label} value={draft.palette[slot.token]} resolved={fieldColor(draft, slot.token)} linkedTo={linkedName(draft.palette[slot.token])}
                        onChange={(value) => changeColor(slot.token, value)} onReset={() => resetColor(slot.token)} onValidityChange={(valid) => fieldValidity(slot.token, valid)}
                        locating={locating?.key === spot.key} onLocate={() => locate(spot)} onSpotlight={(kind) => spotlightField(spot, kind)} />
                    {/each}
                  </div>
                </details>
              {/each}
            </section>
          {/if}
          <details class="theme-advanced"><summary>Advanced colors & tints</summary><p class="theme-editor-help">Aliases stay linked until overridden. Composite fields change tint only; shadow and focus geometry stay unchanged.</p>
            <div class="theme-color-list" inert={saving}>
              {#each advanced as token (token)}
                {@const layers = getThemePaletteColorLayers(draft.palette, token)}
                {#each layers as layer, layerIndex (layerIndex)}
                  {@const label = tokenLabel(token) + (layers.length > 1 ? ` layer ${layerIndex + 1}` : '')}
                  {@const spot = { key: `${token}:${layerIndex}`, token, label }}
                  <ThemeColorField
                    {label}
                    locating={locating?.key === spot.key} onLocate={() => locate(spot)} onSpotlight={(kind) => spotlightField(spot, kind)}
                    value={layer} resolved={fieldColor(draft, token, layerIndex)}
                    contrast={layerIndex === 0 ? fieldContrast[token] ?? null : null}
                    onChange={(value) => changeColor(token, value, layerIndex)}
                    onReset={() => resetColor(token, layers.length > 1 ? layerIndex : undefined)}
                    onValidityChange={(valid) => fieldValidity(`${token}:${layerIndex}`, valid)}
                  />
                {/each}
              {/each}
            </div>
          </details>
        {/key}
        <details class="theme-contrast" open={contrast.length > 0}><summary>Contrast guidance {contrast.length ? `· ${contrast.length} warnings` : '· no flagged pairs'}</summary>
          <p class="theme-editor-help">Nonblocking estimates composite alpha over the configured background (black when its desktop backdrop is unknown). Actual native translucency may differ.</p>
          {#if contrast.length}<ul>{#each contrast as warning (warning)}<li>{warning}</li>{/each}</ul>{/if}
        </details>
        <!-- One element for the whole draft, so focus survives the first edit; it becomes the sticky
             Theme draft bar while there are unsaved changes. -->
        <div class={['theme-save-actions', dirty && 'theme-draft-bar']} role={dirty ? 'region' : undefined} aria-label={dirty ? 'Theme draft' : undefined}>
          {#if dirty}<span class="theme-draft-note"><span class="theme-draft-dot" aria-hidden="true"></span>Unsaved changes</span>{/if}
          <div class="theme-editor-actions">
            <Button variant="primary" disabled={saving || !nameValid || invalidFields.length > 0} onclick={saveDraft}>Save & apply</Button>
            <Button onclick={cancelDraft} disabled={saving}>Cancel</Button>
            <Button onclick={resetColors} disabled={saving}>Reset colors</Button>
          </div>
        </div>
        <p class="theme-editor-help">Reset colors restores the source-copy baseline, not presentation defaults. Save is required even for name-only edits.</p>
      {/if}
      {#if error}<p class="theme-editor-error" role="alert">{error}</p>{/if}
      {#if migrationNotice}<p class="theme-editor-status" role="status">{migrationNotice} <Button onclick={() => setUiStateNotice(null)}>Dismiss</Button></p>{/if}
      {#if status}<p class="theme-editor-status" role="status">{status}</p>{/if}
    </div>
    <div class="theme-studio-preview" role="region" aria-label="Live preview" bind:this={previewRoot} data-locating={locating ? '' : undefined}>
      <div class="theme-preview-head">
        <strong>Live preview</strong>
        <span class="theme-preview-source">{draft ? (dirty ? 'Draft · unsaved' : 'Draft') : selectedLabel}</span>
      </div>
      <ThemeUsageMap palette={previewPalette} {spotlight} announced={announcedSpot} />
    </div>
  </div>
  <!-- Recovery-scoped like the editor; the attachment moves it out of the (possibly hidden) page section. -->
  <div class="theme-dialog-host" data-js-theme-scope bind:this={dialogHost} {@attach portal}>
  {#if confirmation}
    <StackConfirmDialog
      title={confirmation.kind === 'delete' ? 'Delete custom theme?' : 'Discard theme draft?'}
      message={confirmation.kind === 'delete' ? 'This removes the saved theme. If active, Base Dark will be applied. This cannot be undone.' : 'Selecting another theme discards this draft and its preview. Keep editing to preserve your changes.'}
      confirmLabel={confirmation.kind === 'delete' ? 'Delete theme' : 'Discard & select'}
      cancelLabel={confirmation.kind === 'delete' ? 'Cancel' : 'Keep editing'}
      tone="danger" returnFocus={confirmation.origin}
      onConfirm={() => closeConfirmation(true)} onCancel={() => closeConfirmation(false)}
    />
  {/if}
  </div>
</section>

<style>
  /* A deliberately independent recovery surface: any custom palette, including
     transparent or same-color foreground/background, must remain reversible. */
  .theme-editor, .theme-dialog-host {
    --js-color-text: var(--js-recovery-text); --js-color-text-strong: var(--js-recovery-text-strong); --js-color-text-muted: var(--js-recovery-text-muted);
    --js-color-surface-raised: var(--js-recovery-surface-raised); --js-color-surface-sunken: var(--js-recovery-surface-sunken);
    --js-color-border: var(--js-recovery-border); --js-color-accent: var(--js-recovery-accent); --js-color-accent-border: var(--js-recovery-accent-border);
    --js-color-control: var(--js-recovery-control); --js-color-control-active: var(--js-recovery-control-active); --js-color-text-subtle: var(--js-recovery-text-subtle); --js-color-border-soft: var(--js-recovery-border-soft);
    --js-color-error-text: var(--js-recovery-error-text); --js-color-control-hover: var(--js-recovery-control-hover); --js-color-selected: var(--js-recovery-selected); --js-bg-control: var(--js-recovery-control);
    --js-color-error: var(--js-recovery-error); --js-color-error-border: var(--js-recovery-error-border);
    --js-focus-ring: 0 0 0 2px var(--js-recovery-accent);
    --js-focus-color: var(--js-recovery-accent);
    --js-scrollbar-thumb: var(--js-recovery-scrollbar-thumb); --js-scrollbar-track: var(--js-recovery-bg);
  }
  .theme-dialog-host { display: contents; }
  .theme-editor {
    background: var(--js-recovery-bg); border: 1px solid var(--js-recovery-border); border-radius: var(--js-radius-md);
    color: var(--js-recovery-text); container: theme-studio / inline-size; display: grid; gap: var(--js-space-3); padding: var(--js-space-3); min-width: 0;
  }
  /* Studio split (contract 6.1): controls left, Live preview right; stacked, preview first, when narrow. */
  .theme-studio { display: grid; gap: var(--js-space-4); grid-template-areas: 'preview' 'controls'; min-width: 0; }
  .theme-studio-controls { align-content: start; display: grid; gap: var(--js-space-3); grid-area: controls; min-width: 0; }
  .theme-studio-preview {
    align-content: start; background: var(--js-recovery-panel); border: 1px solid var(--js-recovery-border-soft); border-radius: var(--js-radius-md);
    display: grid; gap: var(--js-space-2); grid-area: preview; min-width: 0; padding: var(--js-space-2);
    transition: border-color var(--js-duration-normal) var(--js-ease-standard), box-shadow var(--js-duration-normal) var(--js-ease-standard);
  }
  /* Locate: the preview frame joins the spotlight while the shell flashes the token. */
  .theme-studio-preview[data-locating] { border-color: var(--js-recovery-accent); box-shadow: 0 0 0 1px var(--js-recovery-accent); }
  .theme-preview-head { align-items: baseline; display: flex; flex-wrap: wrap; gap: var(--js-space-1) var(--js-space-2); justify-content: space-between; }
  .theme-preview-head strong { font: var(--js-type-body-strong); }
  .theme-preview-source { color: var(--js-recovery-text-muted); font-size: var(--js-text-caption); min-width: 0; overflow-wrap: anywhere; }
  @container theme-studio (min-width: 36rem) {
    .theme-studio { grid-template-areas: 'controls preview'; grid-template-columns: minmax(0, 1fr) minmax(14rem, 0.75fr); }
    .theme-studio-preview { align-self: start; position: sticky; top: 0; z-index: 1; }
  }
  /* The Theme draft bar sticks to the bottom of the Settings scroller while there are unsaved changes. */
  .theme-save-actions { align-items: center; display: flex; flex-wrap: wrap; gap: var(--js-space-2); justify-content: space-between; }
  .theme-draft-bar {
    background: var(--js-recovery-surface-raised); border: 1px solid var(--js-recovery-accent-border); border-radius: var(--js-radius-md);
    /* Overlaps the Settings scroller's bottom padding (space-8 wide, space-4 narrow) so rows do not peek below it. */
    bottom: calc(-1 * var(--js-space-4)); box-shadow: 0 calc(-1 * var(--js-space-2)) var(--js-space-4) var(--js-recovery-bg); padding: var(--js-space-2); position: sticky; z-index: 2;
  }
  .theme-draft-note { align-items: center; color: var(--js-recovery-warning-text); display: inline-flex; font-size: var(--js-text-caption); font-weight: var(--js-weight-semibold); gap: var(--js-space-1-5); }
  .theme-draft-dot { background: currentColor; border-radius: var(--js-radius-full); height: var(--js-space-2); width: var(--js-space-2); }
  @media (prefers-reduced-motion: reduce) { .theme-studio-preview { transition: none; } }
  .theme-editor-heading { display: flex; flex-wrap: wrap; justify-content: space-between; gap: var(--js-space-1); align-items: center; }
  h3, h4 { font: var(--js-type-body-strong); margin: 0; }
  /* Components: one quiet disclosure per group; the count line keeps collapsed groups scannable. */
  .theme-components { border-top: 1px solid var(--js-recovery-border-soft); display: grid; gap: var(--js-space-1-5); padding-top: var(--js-space-2); }
  .theme-component-group { background: var(--js-recovery-panel); border-radius: var(--js-radius-sm); padding: 0 var(--js-space-2); }
  /* Keeps the native disclosure marker (list-item); padding gives a full-height pointer target. */
  .theme-component-group > summary { font-weight: var(--js-weight-semibold); padding: var(--js-space-1-5) 0; }
  .theme-component-group[open] > summary { border-bottom: 1px solid var(--js-recovery-border-soft); margin-bottom: var(--js-space-2); }
  .theme-component-group[open] { padding-bottom: var(--js-space-2); }
  .theme-component-meta { color: var(--js-recovery-text-muted); font-variant-numeric: tabular-nums; font-weight: var(--js-weight-regular); margin-left: var(--js-space-2); }
  .theme-component-invalid { color: var(--js-recovery-danger-text); font-weight: var(--js-weight-semibold); }
  .theme-editor-heading span { font-size: var(--js-text-caption); color: var(--js-recovery-warning-text); }
  .theme-editor-help { color: var(--js-recovery-text-muted); font-size: var(--js-text-caption); line-height: 1.5; margin: 0; }
  .theme-editor-actions { display: flex; flex-wrap: wrap; gap: var(--js-space-1-5); }
  .theme-editor :global(button:focus-visible), .theme-dialog-host :global(button:focus-visible), summary:focus-visible { outline: 2px solid var(--js-recovery-accent); outline-offset: 2px; }
  .theme-color-list { display: grid; gap: var(--js-space-3); }
  /* Focused controls scrolled into view keep clear of the sticky Theme draft bar. */
  .theme-studio-controls :global(*) { scroll-margin-bottom: calc(var(--js-space-8) * 2); }
  .theme-name { display: grid; gap: var(--js-space-1); }
  .theme-name span { color: var(--js-recovery-text-muted); font-size: var(--js-text-caption); }
  .theme-name input { background: var(--js-recovery-surface-sunken); border: 1px solid var(--js-recovery-border); border-radius: var(--js-radius-sm); color: var(--js-recovery-text); min-height: max(var(--js-target-min), var(--js-control-md)); min-width: 0; width: 100%; font: inherit; font-size: var(--js-text-caption); padding: var(--js-space-1) var(--js-space-1-5); }
  .theme-name input:focus-visible { outline: 2px solid var(--js-recovery-accent); outline-offset: 2px; }
  summary { cursor: pointer; font-size: var(--js-text-caption); padding: var(--js-space-1) 0; }
  details[open] > .theme-editor-help { margin: var(--js-space-1) 0 var(--js-space-2); }
  .theme-contrast { background: var(--js-recovery-panel); border-radius: var(--js-radius-sm); padding: var(--js-space-1-5) var(--js-space-2); }
  ul { margin: var(--js-space-1-5) 0; padding-left: var(--js-space-4); color: var(--js-recovery-warning-text); font-size: var(--js-text-caption); }
  li + li { margin-top: var(--js-space-1); }
  .theme-saved-list ul { list-style: none; padding: 0; color: var(--js-recovery-text); display: grid; gap: var(--js-space-2); }
  .theme-saved-list li { display: grid; gap: var(--js-space-1); }
  .theme-editor-error { color: var(--js-recovery-danger-text); font-size: var(--js-text-caption); margin: 0; }
  .theme-editor-status { color: var(--js-recovery-success-text); font-size: var(--js-text-caption); margin: 0; }
</style>
