// Browser-fixture stand-in for Rust's `panel_geometry` (set_panel_geometry + the `panel-geometry:placed` event), independent of the
// production math: it clamps like the contract says (margin 8, sizes clamped never rejected, centre kept inside both walls,
// docked within 1 px of the clamped anchor) and "moves the OS window" the way the specs can observe it: the window size is the
// page viewport (the spec binds `window.__rustResize` to page.setViewportSize) and the centre is recorded.
//
// Contract pinned here (mirrors src-tauri/src/panel_geometry.rs):
//   * request { centerX: finite number, width: whole number, height: whole number, commit: boolean }; anything else rejects with
//     { code: 'invalid' } and is recorded in `rejected` (a defect in the renderer, specs assert it stays empty).
//   * accepted requests are recorded as sent in `requests`; the answer is the clamped PanelGeometry.
//   * commit:true saves { width, height, centerX? } (centerX omitted while docked) in `saved`.
//   * `reopen()` restores from `saved` like show: absent centerX -> dock, stored -> clamp, `adjusted` = moved by more than 1 px;
//     it resizes the viewport and emits `panel-geometry:placed` with the PanelGeometry payload.
import { emit } from '@tauri-apps/api/event';

export interface FakeBounds { minWidth: number; minHeight: number; maxWidth: number; maxHeight: number; defaultWidth: number; defaultHeight: number }
export interface FakeRequest { centerX: number; width: number; height: number; commit: boolean }
export interface FakeOptions {
  label: string;
  bounds: FakeBounds;
  anchorLabel: string;
  anchorCenterX: number;
  workLeft?: number;
  workRight?: number;
  /** Logical y of the panel top and the work-area bottom (the height ceiling is `workBottom - top - 8`). */
  top?: number;
  workBottom?: number;
}

const M = 8;
const clamp = (value: number, low: number, high: number) => Math.min(Math.max(value, low), high);
const whole = (value: unknown) => typeof value === 'number' && Number.isInteger(value) && value >= 0;

export function createFakePanelGeometry(options: FakeOptions) {
  const b = options.bounds;
  let workLeft = options.workLeft ?? 0;
  let workRight = options.workRight ?? 1920;
  const top = options.top ?? 40;
  const workBottom = options.workBottom ?? 1080;
  const state = { centerX: 0, width: b.defaultWidth, height: b.defaultHeight };
  let saved: { width: number; height: number; centerX?: number } | null = null;
  const requests: FakeRequest[] = [];
  const rejected: unknown[] = [];

  const effW = () => Math.max(1, workRight - workLeft - 2 * M);
  const effH = () => Math.max(1, workBottom - top - M);
  const maxWidth = () => Math.min(b.maxWidth, effW());
  const maxHeight = () => Math.min(b.maxHeight, effH());
  const clampWidth = (width: number) => clamp(width, Math.min(b.minWidth, effW()), maxWidth());
  const clampHeight = (height: number) => clamp(height, Math.min(b.minHeight, effH()), maxHeight());
  const clampCenter = (centerX: number, width: number) => clamp(centerX, workLeft + M + width / 2, workRight - M - width / 2);
  const dockCenter = (width: number) => clampCenter(options.anchorCenterX, width);
  state.centerX = dockCenter(state.width);

  const geometry = (adjusted = false) => ({
    centerX: state.centerX, width: state.width, height: state.height,
    anchorCenterX: options.anchorCenterX, dockCenterX: dockCenter(state.width), workLeft, workRight,
    maxWidth: maxWidth(), maxHeight: maxHeight(), bounds: { ...b }, anchorLabel: options.anchorLabel,
    docked: Math.abs(state.centerX - dockCenter(state.width)) < 1, adjusted
  });
  const moveWindow = () => (window as unknown as { __rustResize?: (w: number, h: number) => unknown }).__rustResize?.(state.width, state.height);

  return {
    requests: () => requests.map((request) => ({ ...request })),
    rejected: () => structuredClone(rejected),
    saved: () => (saved ? { ...saved } : null),
    state: () => ({ ...state }),
    geometry,
    /** The `set_panel_geometry { request }` command. */
    handle(payload: { request?: Partial<FakeRequest> } | undefined) {
      const request = payload?.request;
      if (!request || typeof request.centerX !== 'number' || !Number.isFinite(request.centerX) || !whole(request.width) || !whole(request.height) || typeof request.commit !== 'boolean') {
        rejected.push(structuredClone(payload?.request));
        throw { code: 'invalid', message: 'bad panel geometry request' };
      }
      requests.push({ centerX: request.centerX, width: request.width as number, height: request.height as number, commit: request.commit });
      const width = clampWidth(request.width as number);
      const height = clampHeight(request.height as number);
      const changedSize = width !== state.width || height !== state.height;
      state.width = width; state.height = height; state.centerX = clampCenter(request.centerX, width);
      if (changedSize) void moveWindow();
      const answer = geometry();
      if (request.commit) saved = { width, height, ...(answer.docked ? {} : { centerX: Math.round(state.centerX) }) };
      return answer;
    },
    /** Rust showed the panel: place from the saved record (or the dock) and tell the renderer. */
    async reopen() {
      const record = saved;
      state.width = clampWidth(record?.width ?? b.defaultWidth);
      state.height = clampHeight(record?.height ?? b.defaultHeight);
      const wanted = record?.centerX ?? dockCenter(state.width);
      state.centerX = clampCenter(wanted, state.width);
      await moveWindow();
      const adjusted = record?.centerX !== undefined && Math.abs(state.centerX - wanted) > 1;
      await emit('panel-geometry:placed', geometry(adjusted));
    },
    /** Emit the current placement (the first show). */
    async placed() { await emit('panel-geometry:placed', geometry(false)); },
    setWorkArea(left: number, right: number) { workLeft = left; workRight = right; },
    /** Test seam: put the panel somewhere without a request (not recorded). */
    seed(record: { width: number; height: number; centerX?: number } | null) { saved = record; }
  };
}
