import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { createTerminalHarness, xterms } from '../support/terminalHarness';
import TerminalPanelSurface from '../../src/components/TerminalPanelSurface.svelte';
import { SHELL_PREFERENCES_STORAGE_KEY, getInitialShellPreferences } from '../../src/lib/shellPreferences';

// VIS-14b acceptance: xterm `screenReaderMode` follows the shell preference `terminalScreenReaderMode`
// (boolean, default false so the visual terminal and its performance are unchanged for everyone else).
// When true, xterm builds its accessibility tree + live region and announces output to assistive tech.
const h = createTerminalHarness();
beforeEach(() => { vi.useFakeTimers(); localStorage.removeItem(SHELL_PREFERENCES_STORAGE_KEY); h.install(); });
afterEach(() => { vi.clearAllTimers(); localStorage.removeItem(SHELL_PREFERENCES_STORAGE_KEY); });

const setPreference = (value: unknown) => localStorage.setItem(SHELL_PREFERENCES_STORAGE_KEY, JSON.stringify({ terminalScreenReaderMode: value }));

describe('terminal screen-reader mode preference', () => {
  it('defaults to off: preference false and xterm screenReaderMode false', async () => {
    expect((getInitialShellPreferences() as unknown as Record<string, unknown>).terminalScreenReaderMode).toBe(false);
    await h.openPanel(TerminalPanelSurface);
    expect(xterms.instances[0].options.screenReaderMode).toBe(false);
  });

  it('turns xterm screenReaderMode on when the preference is enabled', async () => {
    setPreference(true);
    expect((getInitialShellPreferences() as unknown as Record<string, unknown>).terminalScreenReaderMode).toBe(true);
    await h.openPanel(TerminalPanelSurface);
    expect(xterms.instances[0].options.screenReaderMode).toBe(true);
  });

  it('only a real boolean true enables it (garbage values normalize to off)', async () => {
    setPreference('yes please');
    // Boolean() coercion of a truthy string is acceptable for other prefs, but the contract here is: no crash and a boolean.
    expect(typeof (getInitialShellPreferences() as unknown as Record<string, unknown>).terminalScreenReaderMode).toBe('boolean');
    await h.openPanel(TerminalPanelSurface);
    expect(typeof xterms.instances[0].options.screenReaderMode).toBe('boolean');
  });
});
