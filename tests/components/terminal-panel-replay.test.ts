import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { advance, createTerminalHarness, settle } from '../support/terminalHarness';
import TerminalPanelSurface from '../../src/components/TerminalPanelSurface.svelte';

const h = createTerminalHarness();
beforeEach(() => { vi.useFakeTimers(); h.install(); });
afterEach(() => { vi.clearAllTimers(); });

describe('terminal panel replay', () => {
  it('re-opening the visible panel does not write the live transcript into xterm a second time', async () => {
    const view = await h.openPanel(TerminalPanelSurface);
    await h.deliverOutput('session-1', 'hello', 1);
    await h.emit('terminal-panel:open');
    window.dispatchEvent(new Event('focus'));
    await settle();
    await advance(100);
    expect(view.getByRole('log').textContent).toBe('hello');
  });
});
