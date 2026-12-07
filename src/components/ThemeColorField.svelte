<script lang="ts">
  import { Button } from '../ui';

  let { label, value, resolved, onChange, onReset, onValidityChange = () => {}, locating = false, onLocate, onSpotlight, contrast = null, linkedTo = null }: {
    label: string;
    /** Friendly name of the color this field follows while its value is an alias ("Follows Accent"). */
    linkedTo?: string | null;
    value: string;
    resolved: string;
    onChange: (value: string) => void;
    onReset: () => void;
    onValidityChange?: (valid: boolean) => void;
    /** This field's color is flashing in the shell. */
    locating?: boolean;
    /** Flash this color in the real shell (toggle). */
    onLocate?: () => void;
    /** Focus entered or left the field (`focus`/`blur`), or the pointer entered or left it (`hover`/`leave`). */
    onSpotlight?: (kind: 'focus' | 'blur' | 'hover' | 'leave') => void;
    /** Estimated contrast of this foreground role against its surface, with the suggested minimum. */
    contrast?: { ratio: number; target: number; against: string } | null;
  } = $props();
  const contrastPasses = $derived(contrast ? contrast.ratio >= contrast.target : true);
  const fieldId = $props.id();

  let intermediate = $state<string | null>(null);
  let invalid = $state(false);
  let alphaIntermediate = $state<string | null>(null);
  let alphaInvalid = $state(false);
  const parts = $derived(colorParts(resolved));
  const displayedHex = $derived(intermediate ?? parts.hex);

  function colorParts(color: string): { hex: string; alpha: number } {
    const hex = color.match(/^#([\da-f]{6})([\da-f]{2})?$/i);
    if (hex) return { hex: `#${hex[1]}`, alpha: hex[2] ? parseInt(hex[2], 16) / 255 : 1 };
    const rgb = color.match(/^rgba?\(\s*([\d.]+)[,\s]+([\d.]+)[,\s]+([\d.]+)(?:\s*[,/]\s*([\d.]+))?\s*\)$/);
    if (rgb) return {
      hex: '#' + rgb.slice(1, 4).map((part) => Math.round(Number(part)).toString(16).padStart(2, '0')).join(''),
      alpha: rgb[4] === undefined ? 1 : Number(rgb[4])
    };
    return { hex: '#000000', alpha: 1 };
  }

  function emit(hex: string, alpha: number) {
    intermediate = null;
    invalid = false;
    alphaIntermediate = null;
    alphaInvalid = false;
    onValidityChange(true);
    onChange(hex + Math.round(alpha * 255).toString(16).padStart(2, '0'));
  }

  function editHex(input: string) {
    intermediate = input;
    const normalized = input.trim();
    const valid = /^#(?:[\da-f]{3}|[\da-f]{6}|[\da-f]{8})$/i.test(normalized);
    invalid = !valid;
    onValidityChange(valid && !alphaInvalid);
    if (!valid) return;
    const expanded = normalized.length === 4
      ? '#' + [...normalized.slice(1)].map((digit) => digit + digit).join('')
      : normalized;
    onChange(expanded.length === 9 ? expanded : expanded + Math.round(parts.alpha * 255).toString(16).padStart(2, '0'));
  }

  function reset() {
    intermediate = null;
    invalid = false;
    alphaIntermediate = null;
    alphaInvalid = false;
    onValidityChange(true);
    onReset();
  }
</script>

<div class="theme-color-field" role="group" aria-label={label} onfocusin={() => onSpotlight?.('focus')} onfocusout={(event) => { if (!(event.relatedTarget instanceof Node && event.currentTarget.contains(event.relatedTarget))) onSpotlight?.('blur'); }} onpointerenter={() => onSpotlight?.('hover')} onpointerleave={() => onSpotlight?.('leave')}>
  <div class="theme-color-caption">
    <strong>{label}</strong>
    {#if value.includes('var(')}
      {#if linkedTo}<small class="theme-linked" title="Stays linked until you change it; Reset links it again">Follows {linkedTo}</small>
      {:else}<small>Linked · override to unlink</small>{/if}
    {/if}
    {#if locating}<small class="theme-locate-state">Showing in shell…</small>{/if}
    {#if contrast}
      <small class="theme-contrast-hint" data-tone={contrastPasses ? 'pass' : 'warn'} title={`Estimated contrast on ${contrast.against}; suggested ${contrast.target}:1 or more`}>
        <span class="theme-contrast-mark" aria-hidden="true"></span>{(Math.floor(contrast.ratio * 10) / 10).toFixed(1)}:1 on {contrast.against}{contrastPasses ? '' : ` · below ${contrast.target}:1`}
      </small>
    {/if}
  </div>
  <div class="theme-color-controls">
    <input type="color" aria-label={`${label} picker`} value={parts.hex} oninput={(event) => emit(event.currentTarget.value, parts.alpha)} />
    <input class="theme-hex" type="text" aria-label={`${label} hex`} aria-invalid={invalid} aria-describedby={invalid ? `${fieldId}-hex-error` : undefined} value={displayedHex} spellcheck="false" maxlength="9" oninput={(event) => editHex(event.currentTarget.value)} />
    <label class="theme-alpha"><span>Alpha</span><input type="number" aria-label={`${label} alpha`} aria-invalid={alphaInvalid} aria-describedby={alphaInvalid ? `${fieldId}-alpha-error` : undefined} min="0" max="100" step="1" value={alphaIntermediate ?? Math.round(parts.alpha * 100)} oninput={(event) => {
      const alpha = event.currentTarget.valueAsNumber;
      alphaIntermediate = event.currentTarget.value;
      alphaInvalid = !Number.isFinite(alpha) || alpha < 0 || alpha > 100;
      onValidityChange(!alphaInvalid && !invalid);
      if (!alphaInvalid) {
        alphaIntermediate = null;
        onChange(parts.hex + Math.round(alpha / 100 * 255).toString(16).padStart(2, '0'));
      }
    }} /><span>%</span></label>
  </div>
  <!-- Beside the inputs, not inside them: the field (caption + inputs + actions) is the one row. -->
  <div class="theme-color-actions">
    <Button aria-label={`Reset ${label}`} onclick={reset}>Reset</Button>
    <Button aria-label={`Locate ${label}`} aria-pressed={locating ? 'true' : 'false'} onclick={() => onLocate?.()}>Locate</Button>
  </div>
  {#if invalid}<small id={`${fieldId}-hex-error`} class="theme-field-error">Use #RGB, #RRGGBB, or #RRGGBBAA. Preview keeps the last valid color.</small>{/if}
  {#if alphaInvalid}<small id={`${fieldId}-alpha-error`} class="theme-field-error">Alpha must be between 0 and 100. Preview keeps the last valid color.</small>{/if}
</div>

<style>
  /* Two columns: inputs and actions share a row; caption and errors span it. Container queries move children only. */
  .theme-color-field { container-type: inline-size; display: grid; grid-template-columns: minmax(0, 1fr) auto; gap: var(--js-space-1) var(--js-space-1-5); align-items: center; min-width: 0; }
  .theme-color-field > :not(.theme-color-controls, .theme-color-actions) { grid-column: 1 / -1; }
  .theme-color-caption { display: flex; flex-wrap: wrap; align-items: baseline; gap: var(--js-space-1-5); }
  strong { font-size: var(--js-text-caption); font-weight: var(--js-weight-semibold); }
  small { color: #abb9ce; font-size: var(--js-text-caption); }
  .theme-linked { align-items: center; display: inline-flex; gap: var(--js-space-1); }
  /* A short link stroke: shape, not only colour, marks a linked field. */
  .theme-linked::before { border-top: 1px dashed currentColor; content: ''; width: var(--js-space-2); }
  .theme-color-controls { display: grid; grid-template-columns: 2rem minmax(4.5rem, 1fr) minmax(6.3rem, .7fr); gap: var(--js-space-1-5); align-items: center; min-width: 0; }
  .theme-color-actions { display: flex; gap: var(--js-space-1); justify-content: flex-end; min-width: 0; }
  .theme-contrast-hint { align-items: center; display: inline-flex; font-variant-numeric: tabular-nums; gap: var(--js-space-1); margin-left: auto; }
  .theme-contrast-hint[data-tone='pass'] { color: var(--js-recovery-success-text); }
  .theme-contrast-hint[data-tone='warn'] { color: var(--js-recovery-warning-text); font-weight: var(--js-weight-semibold); }
  /* Shape as well as colour: a dot passes, a diamond warns. */
  .theme-contrast-mark { background: currentColor; border-radius: var(--js-radius-full); height: var(--js-space-1-5); width: var(--js-space-1-5); }
  .theme-contrast-hint[data-tone='warn'] .theme-contrast-mark { border-radius: 0; transform: rotate(45deg); }
  .theme-locate-state { color: var(--js-recovery-accent); font-weight: var(--js-weight-semibold); }
  input { background: #101722; border: 1px solid #58677e; border-radius: var(--js-radius-sm); color: #f1f5ff; min-width: 0; min-height: max(var(--js-target-min), var(--js-control-md)); width: 100%; font: inherit; font-size: var(--js-text-caption); padding: var(--js-space-1) var(--js-space-1-5); }
  input[type='color'] { padding: var(--js-space-0-5); cursor: pointer; }
  .theme-hex { font-family: var(--js-font-mono); }
  .theme-alpha { display: flex; align-items: center; gap: var(--js-space-0-5); font-size: var(--js-text-caption); }
  .theme-alpha input { flex-shrink: 0; width: 3.5rem; }
  .theme-field-error { color: #ffc8cf; }
  input:focus-visible { outline: 2px solid #b5d0ff; outline-offset: 2px; }
  input[aria-invalid='true'] { border-color: #ffadb9; }
  /* Reset and Locate drop to their own row before the four columns get tight. */
  @container (max-width: 26rem) {
    .theme-color-controls { grid-template-columns: 2rem minmax(0, 1fr) auto; }
    .theme-color-controls, .theme-color-actions { grid-column: 1 / -1; }
  }
  @container (max-width: 15rem) {
    .theme-hex { grid-column: 2 / -1; }
    .theme-alpha { grid-column: 1 / -1; }
  }
</style>
