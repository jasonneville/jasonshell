<script lang="ts">
  import { onMount, tick } from 'svelte';
  import { Button, Select } from '../ui';
  import StackConfirmDialog from './StackConfirmDialog.svelte';
  import ThemeColorField from './ThemeColorField.svelte';
  import ThemeUsageMap, { type ThemeUsageSpotlight } from './ThemeUsageMap.svelte';
  import {
    getSavedThemeState, requestShellThemeSelection, shellThemeOptions, subscribeShellThemes
  } from '../lib/themes';
  import {
    createCustomTheme, getThemePaletteColorLayers, resetThemePaletteColorLayer,
    resolveThemePaletteColor, setThemePaletteColor, THEME_PALETTE_TOKENS,
    type CustomTheme
  } from '../lib/themePalette';
  import { createThemeEditor, deleteCustomTheme, subscribeThemePreview } from '../lib/themePreview';
  import { getUiStateNotice, setUiStateNotice, subscribeUiStateNotice } from '../lib/uiState';

  let saved = $state.raw(getSavedThemeState());
  let options = $state(shellThemeOptions().map((theme) => ({ value: theme.id, label: theme.label })));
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
  /** Rendered height of the usage-map dock; keeps focused controls below it when it sticks. */
  let dockHeight = $state(0);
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
  const advanced = THEME_PALETTE_TOKENS.filter((token) => !core.some(([coreToken]) => coreToken === token));
  const selectedCustom = $derived(saved.customThemes.find((theme) => theme.id === saved.selectedId));
  const dirty = $derived(draft !== null && JSON.stringify(draft) !== original);
  const nameValid = $derived(Boolean(draft?.label.trim()) && (draft?.label.trim().length ?? 0) <= 80);
  const contrast = $derived(draft ? contrastWarnings(draft) : []);

  onMount(() => {
    const stopNotice = subscribeUiStateNotice((message) => { migrationNotice = message; });
    const unsubscribe = subscribeShellThemes((state) => {
      saved = state;
      options = shellThemeOptions().map((theme) => ({ value: theme.id, label: theme.label }));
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
        // focus there loses it to body. Return to the persistent theme trigger.
        origin: editorRoot?.querySelector<HTMLButtonElement>('.melt-select-trigger') ?? currentOrigin()
      };
    });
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
    void tick().then(() => {
      if (!pending.origin?.isConnected) editorRoot?.querySelector<HTMLButtonElement>('.melt-select-trigger')?.focus();
    });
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

  function containConfirmationFocus(event: FocusEvent) {
    if (!confirmation) return;
    const dialog = editorRoot?.querySelector<HTMLElement>('[role="alertdialog"]');
    // A closing Melt picker restores its trigger after the shared dialog's
    // initial-focus tick. Keep that restoration inside the active modal too.
    if (dialog && event.target instanceof Node && !dialog.contains(event.target)) {
      dialog.querySelector<HTMLButtonElement>('.stack-confirm-actions button')?.focus();
    }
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

  function contrastWarnings(theme: CustomTheme): string[] {
    const backdrop = rgba(theme, '--js-color-bg');
    const background = over(backdrop, [0, 0, 0]);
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
      const surface = over(rgba(theme, surfaceToken), background);
      const foreground = over(rgba(theme, foregroundToken), surface);
      const light = luminance(foreground), dark = luminance(surface);
      const ratio = (Math.max(light, dark) + .05) / (Math.min(light, dark) + .05);
      if (ratio < target) warnings.push(`${label}: ${ratio.toFixed(2)}:1 (suggested ${target}:1).`);
    }
    return warnings;
  }

  function tokenLabel(token: string) {
    return token.replace(/^--js-/, '').replaceAll('-', ' ').replace(/^./, (letter) => letter.toUpperCase()) + (/shadow|focus-ring|inset-highlight/.test(token) ? ' tint' : '');
  }
</script>

<svelte:document onfocusin={containConfirmationFocus} />

<section class="theme-editor" data-js-theme-scope aria-label="Custom theme editor" bind:this={editorRoot} style:--theme-usage-dock-height={`${dockHeight}px`}>
  <Select label="Theme" value={saved.selectedId} {options} onchange={selectTheme} />
  {#if !draft}
    <div class="theme-editor-actions">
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
    <div class="theme-editor-heading"><h3>Theme colors</h3><span>{dirty ? 'Unsaved changes' : 'Draft · not saved'}</span></div>
    <p class="theme-editor-help">Base: {options.find((option) => option.value === draft?.baseBuiltinId)?.label ?? draft.baseBuiltinId} · {draft.mode}. Changes preview immediately. Hiding Settings keeps this draft; restart loads only saved themes.</p>
    <label class="theme-name" inert={saving}><span>Theme name</span><input bind:this={nameInput} type="text" value={draft.label} maxlength="80" aria-invalid={!nameValid} oninput={(event) => draft && updateDraft({ ...draft, label: event.currentTarget.value })} /></label>
    {#if !nameValid}<p class="theme-editor-error">Enter a name of 1–80 characters.</p>{/if}
    <div class="theme-usage-dock" bind:offsetHeight={dockHeight}><ThemeUsageMap palette={draft.palette} {spotlight} announced={announcedSpot} /></div>
    {#key fieldGeneration}
      <div class="theme-color-list" inert={saving}>
        {#each core as [token, label] (token)}
          {@const spot = { key: `${token}:0`, token, label }}
          <ThemeColorField {label} value={draft.palette[token]} resolved={fieldColor(draft, token)} onChange={(value) => changeColor(token, value)} onReset={() => resetColor(token)} onValidityChange={(valid) => fieldValidity(token, valid)}
            locating={locating?.key === spot.key} onLocate={() => locate(spot)} onSpotlight={(kind) => spotlightField(spot, kind)} />
        {/each}
      </div>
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
    <div class="theme-editor-actions theme-save-actions">
      <Button variant="primary" disabled={saving || !nameValid || invalidFields.length > 0} onclick={saveDraft}>Save & apply</Button>
      <Button onclick={cancelDraft} disabled={saving}>Cancel</Button>
      <Button onclick={resetColors} disabled={saving}>Reset colors</Button>
    </div>
    <p class="theme-editor-help">Reset colors restores the source-copy baseline, not presentation defaults. Save is required even for name-only edits.</p>
  {/if}
  {#if error}<p class="theme-editor-error" role="alert">{error}</p>{/if}
  {#if migrationNotice}<p class="theme-editor-status" role="status">{migrationNotice} <Button onclick={() => setUiStateNotice(null)}>Dismiss</Button></p>{/if}
  {#if status}<p class="theme-editor-status" role="status">{status}</p>{/if}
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
</section>

<style>
  /* A deliberately independent recovery surface: any custom palette, including
     transparent or same-color foreground/background, must remain reversible. */
  .theme-editor {
    --js-color-text: var(--js-recovery-text); --js-color-text-strong: var(--js-recovery-text-strong); --js-color-text-muted: var(--js-recovery-text-muted);
    --js-color-surface-raised: var(--js-recovery-surface-raised); --js-color-surface-sunken: var(--js-recovery-surface-sunken);
    --js-color-border: var(--js-recovery-border); --js-color-accent: var(--js-recovery-accent); --js-color-accent-border: var(--js-recovery-accent-border);
    --js-color-control: var(--js-recovery-control); --js-color-control-active: var(--js-recovery-control-active); --js-color-text-subtle: var(--js-recovery-text-subtle); --js-color-border-soft: var(--js-recovery-border-soft);
    --js-color-error-text: var(--js-recovery-error-text); --js-color-control-hover: var(--js-recovery-control-hover); --js-color-selected: var(--js-recovery-selected); --js-bg-control: var(--js-recovery-control);
    --js-color-error: var(--js-recovery-error); --js-color-error-border: var(--js-recovery-error-border);
    --js-focus-ring: 0 0 0 2px var(--js-recovery-accent);
    --js-focus-color: var(--js-recovery-accent);
    --js-scrollbar-thumb: var(--js-recovery-scrollbar-thumb); --js-scrollbar-track: var(--js-recovery-bg);
    background: var(--js-recovery-bg); border: 1px solid var(--js-recovery-border); border-radius: var(--js-radius-md);
    color: var(--js-recovery-text); display: grid; gap: var(--js-space-3); padding: var(--js-space-3); min-width: 0;
  }
  .theme-editor-heading { display: flex; flex-wrap: wrap; justify-content: space-between; gap: var(--js-space-1); align-items: center; }
  h3 { font: var(--js-type-body-strong); margin: 0; }
  .theme-editor-heading span { font-size: var(--js-text-caption); color: var(--js-recovery-warning-text); }
  .theme-editor-help { color: var(--js-recovery-text-muted); font-size: var(--js-text-caption); line-height: 1.5; margin: 0; }
  .theme-editor-actions { display: flex; flex-wrap: wrap; gap: var(--js-space-1-5); }
  .theme-editor :global(button:focus-visible), summary:focus-visible { outline: 2px solid var(--js-recovery-accent); outline-offset: 2px; }
  .theme-color-list { display: grid; gap: var(--js-space-3); }
  /* Keep the map in view while scrolling the color lists when the window can spare the room;
     narrow layouts stack the map taller, so it scrolls with the content there. The dock sticks to
     the Settings panel scroller (the editor grid is its containing block), so every control after it
     reserves the measured dock height plus the panel's top padding (space-3, which offsets the stuck
     dock) and a gap when scrolled into view (focus, Shift+Tab), so none is covered by it. */
  .theme-usage-dock { background: var(--js-recovery-bg); min-width: 0; }
  @media (min-height: 760px) and (min-width: 520px) {
    .theme-usage-dock { padding-bottom: var(--js-space-1); position: sticky; top: 0; z-index: 1; }
    .theme-usage-dock ~ *, .theme-usage-dock ~ * :global(*) { scroll-margin-top: calc(var(--theme-usage-dock-height, 0px) + var(--js-space-3) + var(--js-space-2)); }
  }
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
