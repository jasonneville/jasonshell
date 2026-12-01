// RED-first contract for "hover the tray button to preview the tray panel". PanelsController owns a
// closed | hover | pinned mode: hover shows a non-activating panel after a delay and hides it after a grace
// period; any click on the button, or a pin message from the panel, makes it stay open.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const mocks = vi.hoisted(() => ({
  showTray: vi.fn(),
  hideTray: vi.fn(),
  hideOther: vi.fn(),
  showOther: vi.fn()
}));

vi.mock('../../src/lib/audio', () => ({ AUDIO_PANEL_CLOSED_EVENT: 'audio:closed', hideAudioPanel: mocks.hideOther, showAudioPanel: mocks.showOther }));
vi.mock('../../src/lib/terminalPanel', () => ({ TERMINAL_PANEL_CLOSED_EVENT: 'terminal:closed', hideTerminalPanel: mocks.hideOther, showTerminalPanel: mocks.showOther }));
vi.mock('../../src/lib/commandPanel', () => ({ COMMAND_PANEL_CLOSED_EVENT: 'command:closed', hideCommandPanel: mocks.hideOther, showCommandPanel: mocks.showOther }));
vi.mock('../../src/lib/calendarPanel', () => ({ CALENDAR_PANEL_CLOSED_EVENT: 'calendar:closed', hideCalendarPanel: mocks.hideOther, showCalendarPanel: mocks.showOther }));
vi.mock('../../src/lib/settingsPanel', () => ({ showSettingsPanel: vi.fn() }));
vi.mock('../../src/lib/stackPopup', () => ({ showStackPopup: vi.fn(), requestStackPopupClose: vi.fn(), toggleStackPopup: vi.fn() }));
vi.mock('../../src/lib/trayPanel', async (importOriginal) => ({
  ...(await importOriginal<typeof import('../../src/lib/trayPanel')>()),
  showTrayPanel: mocks.showTray,
  hideTrayPanel: mocks.hideTray
}));

import { PanelsController, type PanelsDeps } from '../../src/features/top-bar/topBarPanels.svelte';

type Hover = PanelsController & {
  trayMode: 'closed' | 'hover' | 'pinned';
  hoverEnterTray(target: EventTarget | null): void;
  hoverLeaveTray(): void;
  receiveTrayHover(payload: unknown): void;
};

let searchOpen = false;
let panels: Hover;
const button = () => {
  const el = document.createElement('button');
  el.getBoundingClientRect = () => ({ left: 120, width: 40, top: 0, right: 160, bottom: 30, height: 30, x: 120, y: 0, toJSON: () => ({}) });
  return el;
};
const advance = (ms: number) => vi.advanceTimersByTimeAsync(ms);

beforeEach(() => {
  vi.useFakeTimers();
  searchOpen = false;
  for (const fn of Object.values(mocks)) fn.mockReset().mockResolvedValue(undefined);
  const deps: PanelsDeps = {
    refs: {} as PanelsDeps['refs'],
    closeSearch: vi.fn(async () => undefined) as unknown as PanelsDeps['closeSearch'],
    isSearchOpen: () => searchOpen,
    reportSearchActionFailure: vi.fn(),
    searchActionErrorMessage: (prefix, error) => `${prefix}: ${String(error)}`,
    firstPinPath: () => undefined,
    isPinTarget: () => false
  };
  panels = new PanelsController(deps) as Hover;
});
afterEach(() => { vi.useRealTimers(); });

async function openByHover() {
  panels.hoverEnterTray(button());
  await advance(180);
  mocks.showTray.mockClear();
}

describe('hover open', () => {
  it('shows a non-activating tray panel after 180ms anchored to the target, without closing anything else', async () => {
    panels.hoverEnterTray(button());
    await advance(179);
    expect(mocks.showTray).not.toHaveBeenCalled();
    await advance(1);
    expect(mocks.showTray).toHaveBeenCalledTimes(1);
    expect(mocks.showTray).toHaveBeenCalledWith({ anchorLeft: 120, anchorWidth: 40, activate: false });
    expect(panels.trayOpen).toBe(true);
    expect(panels.trayMode).toBe('hover');
    expect(mocks.hideOther).not.toHaveBeenCalled();
  });

  it('does not show when the pointer leaves before the delay', async () => {
    panels.hoverEnterTray(button());
    await advance(100);
    panels.hoverLeaveTray();
    await advance(500);
    expect(mocks.showTray).not.toHaveBeenCalled();
    expect(panels.trayMode).toBe('closed');
    expect(panels.trayOpen).toBe(false);
  });

  for (const kind of ['audio', 'terminal', 'command', 'calendar'] as const) {
    it(`does nothing while the ${kind} panel is open`, async () => {
      panels[`${kind}Open`] = true;
      panels.hoverEnterTray(button());
      await advance(1000);
      expect(mocks.showTray).not.toHaveBeenCalled();
      expect(panels.trayMode).toBe('closed');
    });
  }

  it('does nothing while search is open and never closes it', async () => {
    searchOpen = true;
    panels.hoverEnterTray(button());
    await advance(1000);
    expect(mocks.showTray).not.toHaveBeenCalled();
    expect(panels.trayMode).toBe('closed');
  });

  it('does nothing when the tray is already open (pinned)', async () => {
    await panels.toggle('tray', button());
    mocks.showTray.mockClear();
    panels.hoverEnterTray(button());
    await advance(1000);
    expect(mocks.showTray).not.toHaveBeenCalled();
    expect(panels.trayMode).toBe('pinned');
  });
});

describe('hover close', () => {
  it('hides 140ms after the pointer leaves', async () => {
    await openByHover();
    panels.hoverLeaveTray();
    await advance(139);
    expect(mocks.hideTray).not.toHaveBeenCalled();
    await advance(1);
    expect(mocks.hideTray).toHaveBeenCalledTimes(1);
    expect(panels.trayOpen).toBe(false);
    expect(panels.trayMode).toBe('closed');
  });

  it('stays open when the pointer moves onto the panel (enter relay) and hides after the panel leave', async () => {
    await openByHover();
    panels.hoverLeaveTray();
    await advance(100);
    panels.receiveTrayHover({ state: 'enter' });
    await advance(1000);
    expect(mocks.hideTray).not.toHaveBeenCalled();
    expect(panels.trayMode).toBe('hover');
    panels.receiveTrayHover({ state: 'leave' });
    await advance(139);
    expect(mocks.hideTray).not.toHaveBeenCalled();
    await advance(1);
    expect(mocks.hideTray).toHaveBeenCalledTimes(1);
    expect(panels.trayMode).toBe('closed');
  });

  it('re-entering the button within the grace period cancels the hide', async () => {
    await openByHover();
    panels.hoverLeaveTray();
    await advance(100);
    panels.hoverEnterTray(button());
    await advance(1000);
    expect(mocks.hideTray).not.toHaveBeenCalled();
    expect(panels.trayMode).toBe('hover');
  });
});

describe('pinning', () => {
  it('clicking the button during a hover pins it: cancels the pending hide, activates, never hides', async () => {
    await openByHover();
    panels.hoverLeaveTray();
    await advance(50);
    await panels.toggle('tray', button());
    expect(mocks.hideTray).not.toHaveBeenCalled();
    expect(mocks.showTray).toHaveBeenCalledTimes(1);
    expect(mocks.showTray.mock.calls[0][0].activate).not.toBe(false);
    expect(panels.trayMode).toBe('pinned');
    expect(panels.trayOpen).toBe(true);
    await advance(1000);
    expect(mocks.hideTray).not.toHaveBeenCalled();
    panels.hoverLeaveTray();
    panels.receiveTrayHover({ state: 'leave' });
    await advance(1000);
    expect(mocks.hideTray).not.toHaveBeenCalled();
    expect(panels.trayOpen).toBe(true);
  });

  it('a further toggle closes a pinned tray as before', async () => {
    await openByHover();
    await panels.toggle('tray', button());
    await panels.toggle('tray', button());
    expect(mocks.hideTray).toHaveBeenCalledTimes(1);
    expect(panels.trayOpen).toBe(false);
    expect(panels.trayMode).toBe('closed');
  });

  it('a pin message from the panel pins it and cancels a pending hide', async () => {
    await openByHover();
    panels.hoverLeaveTray();
    await advance(50);
    panels.receiveTrayHover({ state: 'pin' });
    expect(panels.trayMode).toBe('pinned');
    await advance(1000);
    panels.receiveTrayHover({ state: 'leave' });
    panels.hoverLeaveTray();
    await advance(1000);
    expect(mocks.hideTray).not.toHaveBeenCalled();
    expect(panels.trayOpen).toBe(true);
  });

  it('toggle from closed opens pinned (existing behaviour, focused)', async () => {
    await panels.toggle('tray', button());
    expect(mocks.showTray).toHaveBeenCalledTimes(1);
    expect(mocks.showTray.mock.calls[0][0].activate).not.toBe(false);
    expect(panels.trayMode).toBe('pinned');
    expect(panels.trayOpen).toBe(true);
  });
});

describe('teardown and malformed input', () => {
  it('markClosed cancels a pending hover show', async () => {
    panels.hoverEnterTray(button());
    await advance(100);
    panels.markClosed('tray');
    await advance(500);
    expect(mocks.showTray).not.toHaveBeenCalled();
    expect(panels.trayMode).toBe('closed');
  });

  it('markClosed cancels a pending hover hide and resets the mode', async () => {
    panels.hoverEnterTray(button());
    await advance(180);
    panels.hoverLeaveTray();
    panels.markClosed('tray');
    await advance(500);
    expect(mocks.hideTray).not.toHaveBeenCalled();
    expect(panels.trayMode).toBe('closed');
    expect(panels.trayOpen).toBe(false);
  });

  it('close(tray) resets the mode and cancels timers', async () => {
    panels.hoverEnterTray(button());
    await advance(180);
    panels.hoverLeaveTray();
    await panels.close('tray');
    mocks.hideTray.mockClear();
    await advance(500);
    expect(mocks.hideTray).not.toHaveBeenCalled();
    expect(panels.trayMode).toBe('closed');
  });

  it('ignores malformed hover payloads', async () => {
    panels.hoverEnterTray(button());
    await advance(180);
    panels.hoverLeaveTray();
    for (const payload of [undefined, null, {}, { state: 'bogus' }, { state: 7 }]) panels.receiveTrayHover(payload);
    expect(panels.trayMode).toBe('hover');
    await advance(140);
    expect(mocks.hideTray).toHaveBeenCalledTimes(1);
  });

  it('ignores panel messages while the tray is closed', async () => {
    panels.receiveTrayHover({ state: 'pin' });
    panels.receiveTrayHover({ state: 'enter' });
    await advance(500);
    expect(panels.trayMode).toBe('closed');
    expect(mocks.hideTray).not.toHaveBeenCalled();
  });

  it('a hover hide that fails to reach native does not throw', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    mocks.hideTray.mockRejectedValue(new Error('boom'));
    panels.hoverEnterTray(button());
    await advance(180);
    panels.hoverLeaveTray();
    await advance(140);
    expect(panels.trayMode).toBe('closed');
  });
});

describe('in-flight and failure paths', () => {
  const deferred = () => {
    let resolve!: () => void;
    let reject!: (error: unknown) => void;
    const promise = new Promise<void>((res, rej) => { resolve = res; reject = rej; });
    return { promise, resolve, reject };
  };

  it('a leave while the hover show is still pending hides after 140ms and ends closed', async () => {
    const gate = deferred();
    mocks.showTray.mockReturnValueOnce(gate.promise);
    panels.hoverEnterTray(button());
    await advance(180);
    panels.hoverLeaveTray();
    await advance(139);
    expect(mocks.hideTray).not.toHaveBeenCalled();
    await advance(1);
    expect(mocks.hideTray).toHaveBeenCalledTimes(1);
    gate.resolve();
    await advance(0);
    expect(panels.trayMode).toBe('closed');
    expect(panels.trayOpen).toBe(false);
  });

  it('a click while the hover show is pending ends pinned with no hide', async () => {
    const gate = deferred();
    mocks.showTray.mockReturnValueOnce(gate.promise);
    panels.hoverEnterTray(button());
    await advance(180);
    panels.hoverLeaveTray();
    const toggling = panels.toggle('tray', button());
    gate.resolve();
    await toggling;
    await advance(1000);
    expect(mocks.hideTray).not.toHaveBeenCalled();
    expect(panels.trayMode).toBe('pinned');
    expect(panels.trayOpen).toBe(true);
  });

  it('a rejected hover show leaves the tray closed without throwing', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    mocks.showTray.mockRejectedValueOnce(new Error('boom'));
    panels.hoverEnterTray(button());
    await advance(180);
    expect(panels.trayOpen).toBe(false);
    expect(panels.trayMode).toBe('closed');
    await advance(1000);
    expect(mocks.hideTray).not.toHaveBeenCalled();
  });

  it('a rejected pinning show during a toggle from hover resets to closed', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    await openByHover();
    mocks.showTray.mockRejectedValueOnce(new Error('boom'));
    await panels.toggle('tray', button());
    expect(panels.trayOpen).toBe(false);
    expect(panels.trayMode).toBe('closed');
  });

  for (const kind of ['audio', 'terminal', 'command', 'calendar'] as const) {
    it(`no show when ${kind} opens during the 180ms delay`, async () => {
      panels.hoverEnterTray(button());
      await advance(100);
      panels[`${kind}Open`] = true;
      await advance(200);
      expect(mocks.showTray).not.toHaveBeenCalled();
      expect(panels.trayMode).toBe('closed');
    });
  }

  it('no show when search opens during the 180ms delay', async () => {
    panels.hoverEnterTray(button());
    await advance(100);
    searchOpen = true;
    await advance(200);
    expect(mocks.showTray).not.toHaveBeenCalled();
    expect(panels.trayMode).toBe('closed');
  });

  it('hideAllNative clears a pending hover show', async () => {
    panels.hoverEnterTray(button());
    await advance(100);
    panels.hideAllNative();
    await advance(500);
    expect(mocks.showTray).not.toHaveBeenCalled();
  });

  it('hideAllNative clears a pending hover hide', async () => {
    await openByHover();
    panels.hoverLeaveTray();
    panels.hideAllNative();
    mocks.hideTray.mockClear();
    await advance(500);
    expect(mocks.hideTray).not.toHaveBeenCalled();
  });
});
