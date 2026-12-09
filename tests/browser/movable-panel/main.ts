import '../../../src/app.css';
import { mount } from 'svelte';
import { mockIPC, mockWindows } from '@tauri-apps/api/mocks';
import { MovablePanelController } from '../../../src/ui/movablePanel/MovablePanelController.svelte';
import { listenPanelGeometryPlaced } from '../../../src/lib/panelGeometryIpc';
import Host from '../../components/movable-panel-host.svelte';
import { createFakePanelGeometry } from '../support/fakePanelGeometry';
import { EVENTS } from '../../../src/ipc/events.js';
// Fixture-only: until `npm run bindings:generate` lands the constant, name the event the way contracts.rs will. The real constant
// wins (`??=`), and tests/movablePanelWiring.test.mjs pins that it exists in the generated bindings.
(EVENTS as Record<string, string>).panelGeometryPlaced ??= 'panel-geometry:placed';

// Movable-panel journey: the PRODUCTION MovablePanelController + chrome + stylesheet around a neutral host panel that fills the
// window (tests/components/movable-panel-host.svelte: header with grab dots, tabs, chip, close; body with an input and a terminal
// stand-in), behind the real @tauri-apps/api transport as window `movable-panel`. Rust is the fake in
// tests/browser/support/fakePanelGeometry.ts (the spec binds `window.__rustResize` to page.setViewportSize).
//   `?w=<n>&h=<n>` start size is the default 460x420 (min 416x320, max 1200x900, anchor "Commands" at x=960 of a 0..1920 work area).
// `window.fixture`: requests() / rejected() / saved() / reopen() / seedSaved(record) / setWorkArea(l, r) / clicks().
const fake = createFakePanelGeometry({
  label: 'movable-panel', anchorLabel: 'Commands', anchorCenterX: 960,
  bounds: { minWidth: 416, minHeight: 320, maxWidth: 1200, maxHeight: 900, defaultWidth: 460, defaultHeight: 420 }
});
const clicks = { tab: 0, close: 0, header: 0 };

mockWindows('movable-panel');
mockIPC((command, args) => {
  if (command === 'set_panel_geometry') return fake.handle((args ?? {}) as never);
  return undefined;
}, { shouldMockEvents: true });

const controller = new MovablePanelController();
await listenPanelGeometryPlaced((geometry) => controller.applyPlaced(geometry));

const host = window as unknown as Record<string, unknown>;
host.fixture = {
  requests: () => fake.requests(),
  rejected: () => fake.rejected(),
  saved: () => fake.saved(),
  seedSaved: (record: { width: number; height: number; centerX?: number } | null) => fake.seed(record),
  setWorkArea: (left: number, right: number) => fake.setWorkArea(left, right),
  reopen: () => fake.reopen(),
  clicks: () => ({ ...clicks }),
  /** Mirrors the surface closing: Rust hides the window, the controller flushes a pending commit. */
  close: () => controller.flush()
};

mount(Host, {
  target: document.querySelector<HTMLElement>('#surface')!,
  props: {
    controller,
    onclose: () => { clicks.close += 1; controller.flush(); },
    ontab: () => { clicks.tab += 1; },
    onclick: () => { clicks.header += 1; }
  }
});
await new Promise((resolve) => setTimeout(resolve, 50));
await fake.placed();
document.documentElement.dataset.ready = 'true';
