import { beforeEach, expect, it } from 'vitest';
import { EVENTS } from '../../src/ipc/events';
import * as trayPanel from '../../src/lib/trayPanel';
import { tauriMocks } from './setup';

beforeEach(() => { tauriMocks().invoke.mockReset().mockResolvedValue(undefined); });

it('exports the hover timings and event name', () => {
  const lib = trayPanel as Record<string, unknown>;
  expect(lib.TRAY_HOVER_SHOW_DELAY_MS).toBe(180);
  expect(lib.TRAY_HOVER_HIDE_DELAY_MS).toBe(140);
  expect(lib.TRAY_PANEL_HOVER_EVENT).toBe('tray-panel:hover');
  expect((EVENTS as Record<string, unknown>).trayPanelHover).toBe('tray-panel:hover');
});

it.each(['enter', 'leave', 'pin'] as const)('emitTrayHover(%s) relays tray-panel:hover with the state', async (state) => {
  const emit = (trayPanel as Record<string, unknown>).emitTrayHover as (state: string) => Promise<void>;
  expect(typeof emit).toBe('function');
  await emit(state);
  // The test bridge (relayBridge.ts) stands in for the Rust relay: tray-panel:hover is delivered to the top bar.
  expect(tauriMocks().emitTo).toHaveBeenCalledWith('top-bar', 'tray-panel:hover', { state });
});

it('showTrayPanel forwards activate:false untouched', async () => {
  await trayPanel.showTrayPanel({ anchorLeft: 1, anchorWidth: 2, activate: false } as never);
  expect(tauriMocks().invoke).toHaveBeenCalledWith('show_tray_panel', { request: { anchorLeft: 1, anchorWidth: 2, activate: false } });
});
