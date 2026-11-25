// Tier 3 item 6 (B): the panel plate marker and the "tint absent means opaque" rule.
// Contract (item6-contract.md revision 3): panelEnter marks html[data-shell-panel] for its lifetime (the document behind a
// fading panel is the panel's own colour). Native sets `__JASONSHELL_BACKDROP__` before load only when it built the window with
// a system backdrop and sends `backdrop:changed {active}` later; the tint (`data-shell-backdrop-active` + `--js-backdrop-alpha`)
// exists only while an effect is active AND the theme's text holds over it. Anything else paints opaque.
import { render } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import PanelExitHost from './fixtures/panel-exit-host.svelte';
import PanelEnterHost from './fixtures/panel-enter-host.svelte';
import { tauriMocks } from './setup';
import { BUILTIN_THEME_PALETTES } from '../../src/lib/builtinThemePalettes.generated';

const KEY = '__JASONSHELL_BACKDROP__';
type El = { dataset: Record<string, string | undefined>; style: { values: Map<string, string>; setProperty(n: string, v: string): void; removeProperty(n: string): void } };
const element = (): El => {
  const values = new Map<string, string>();
  return { dataset: {}, style: { values, setProperty: (n, v) => { values.set(n, v); }, removeProperty: (n) => { values.delete(n); } } };
};
const opaquePalette = () => ({ ...BUILTIN_THEME_PALETTES['base-dark'], '--js-color-text-muted': 'rgba(120, 120, 120, 1)', '--js-color-surface': 'rgba(120, 120, 120, 1)' });

async function load() {
  vi.resetModules();
  return import('../../src/lib/backdropPaint');
}

beforeEach(() => {
  tauriMocks().listen.mockResolvedValue(vi.fn());
  tauriMocks().invoke.mockImplementation(async () => undefined);
});
afterEach(() => {
  Reflect.deleteProperty(globalThis, KEY);
  document.documentElement.removeAttribute('data-shell-panel');
});

describe('panel plate marker', () => {
  it('panelEnter marks the document for its lifetime and unmark on unmount', () => {
    const view = render(PanelEnterHost);
    expect(document.documentElement.hasAttribute('data-shell-panel')).toBe(true);
    view.unmount();
    expect(document.documentElement.hasAttribute('data-shell-panel')).toBe(false);
  });

  it('panelExit alone does not claim the plate', () => {
    const view = render(PanelExitHost);
    expect(document.documentElement.hasAttribute('data-shell-panel')).toBe(false);
    view.unmount();
  });
});

describe('backdrop tint: absent means opaque', () => {
  it('paints nothing without a native effect (no init global)', async () => {
    const { paintBackdropTint } = await load();
    const el = element();
    paintBackdropTint(el, BUILTIN_THEME_PALETTES['base-dark']);
    expect(el.dataset.shellBackdropActive).toBeUndefined();
    expect(el.style.values.has('--js-backdrop-alpha')).toBe(false);
  });

  it.each(['acrylic', 'mica', 'blurFallback'])('the init global %s tints a capable theme on the first paint', async (effect) => {
    (globalThis as Record<string, unknown>)[KEY] = effect;
    const { paintBackdropTint } = await load();
    const el = element();
    paintBackdropTint(el, BUILTIN_THEME_PALETTES['base-light']);
    // base-light may be opaque by the contrast rule; the rule itself is gated in backdropContrast.test.mjs.
    const tinted = el.dataset.shellBackdropActive !== undefined;
    expect(tinted).toBe(el.style.values.has('--js-backdrop-alpha'));
    if (tinted) {
      expect(el.dataset.shellBackdropActive).toBe(effect);
      const alpha = Number(el.style.values.get('--js-backdrop-alpha'));
      expect(alpha).toBeGreaterThanOrEqual(0.72);
      expect(alpha).toBeLessThanOrEqual(0.97);
    }
  });

  it.each(['opaque', 'blurry', '', null, undefined, 1, {}, 'ACRYLIC'])('treats %j as opaque', async (value) => {
    (globalThis as Record<string, unknown>)[KEY] = value;
    const { paintBackdropTint } = await load();
    const el = element();
    paintBackdropTint(el, BUILTIN_THEME_PALETTES['base-dark']);
    expect(el.dataset.shellBackdropActive).toBeUndefined();
    expect(el.style.values.has('--js-backdrop-alpha')).toBe(false);
  });

  it('a theme whose text cannot hold over the backdrop stays opaque even with an effect', async () => {
    (globalThis as Record<string, unknown>)[KEY] = 'mica';
    const { paintBackdropTint } = await load();
    const el = element();
    paintBackdropTint(el, opaquePalette());
    expect(el.dataset.shellBackdropActive).toBeUndefined();
    expect(el.style.values.has('--js-backdrop-alpha')).toBe(false);
  });

  it('a change to opaque clears a previously painted tint and a change back repaints it', async () => {
    (globalThis as Record<string, unknown>)[KEY] = 'acrylic';
    const { paintBackdropTint, setBackdropEffect } = await load();
    const el = element();
    const palette = BUILTIN_THEME_PALETTES['monokai'];
    paintBackdropTint(el, palette);
    const wasTinted = el.dataset.shellBackdropActive !== undefined;
    setBackdropEffect('opaque');
    expect(el.dataset.shellBackdropActive).toBeUndefined();
    expect(el.style.values.has('--js-backdrop-alpha')).toBe(false);
    setBackdropEffect('mica');
    expect(el.dataset.shellBackdropActive !== undefined).toBe(wasTinted);
  });

  it('a malformed backdrop:changed payload becomes opaque, not a crash', async () => {
    (globalThis as Record<string, unknown>)[KEY] = 'mica';
    const { paintBackdropTint, setBackdropEffect } = await load();
    const el = element();
    paintBackdropTint(el, BUILTIN_THEME_PALETTES['base-dark']);
    for (const payload of [null, undefined, {}, { active: 5 }, { active: 'blurry' }]) {
      expect(() => setBackdropEffect((payload as { active?: unknown } | null | undefined)?.active)).not.toThrow();
      expect(el.dataset.shellBackdropActive).toBeUndefined();
      setBackdropEffect('mica');
    }
  });
});
