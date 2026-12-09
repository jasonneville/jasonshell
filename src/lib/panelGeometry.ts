// Pure geometry for the movable top-bar panels (mockup concept #1, "whole header is the handle":
// docs/mockups/resizable-panel-move-symmetric-mockups.html section m1). Every value is a logical px; x is relative to the
// left edge of the monitor that holds the top bar, exactly like `PanelGeometry` from Rust. The clamps mirror Rust's
// `panel_geometry::math` so the readout shows what the window will do; Rust still clamps every request itself.

/** Margin kept between a panel and either side of the work area. */
export const EDGE_MARGIN = 8;
/** Horizontal travel before a header press becomes a move (under it, the press is a click). */
export const MOVE_THRESHOLD = 4;
/** One keyboard step: Alt+Shift+arrows move this far, Alt+arrows change the width or height by this much. */
export const KEY_STEP = 20;
/** Quiet time after the last key step before the geometry is committed. */
export const KEY_COMMIT_DELAY_MS = 400;
/** How long the state chip shows `Saved` after a commit. */
export const FLASH_MS = 1100;
/** How long the readout stays after a gesture or action ends. */
export const READOUT_FADE_MS = 1100;
/** How long the readout and edge hits stay after a key step. */
export const KEY_READOUT_MS = 900;

export interface PanelBoundsLike {
  minWidth: number;
  minHeight: number;
  maxWidth: number;
  maxHeight: number;
  defaultWidth: number;
  defaultHeight: number;
}

/** The parts of `PanelGeometry` the gesture math reads. */
export interface PanelGeometryLike {
  centerX: number;
  width: number;
  height: number;
  anchorCenterX: number;
  dockCenterX: number;
  workLeft: number;
  workRight: number;
  /** Largest width that fits (bounds max, work area). */
  maxWidth: number;
  /** Largest height that fits under the bar (bounds max, work area). */
  maxHeight: number;
  bounds: PanelBoundsLike;
  anchorLabel: string;
  docked: boolean;
  adjusted: boolean;
}

export interface PanelView {
  centerX: number;
  width: number;
  height: number;
}

export type HitX = 'left' | 'right';
export type HitSize = 'min' | 'max' | 'edge';
export type ResizeDir = 'l' | 'r' | 'b' | 'bl' | 'br';

export interface ReadoutSegment {
  t: 'text' | 'b' | 'em';
  v: string;
}

const MINUS = '−';

/** Left and right limits a panel edge may reach. */
function lane(geo: PanelGeometryLike) {
  return { L: geo.workLeft + EDGE_MARGIN, R: geo.workRight - EDGE_MARGIN };
}

function effectiveWidth(geo: PanelGeometryLike) {
  return Math.max(1, geo.workRight - geo.workLeft - 2 * EDGE_MARGIN);
}

/** Width limits for this work area: Rust's `w = clamp(req, min(minW, effW), min(maxW, effW))`. */
export function widthLimits(geo: PanelGeometryLike) {
  const eff = effectiveWidth(geo);
  return { min: Math.min(geo.bounds.minWidth, eff), max: Math.min(geo.maxWidth, geo.bounds.maxWidth, eff) };
}

/** Height limits under the bar: `maxHeight` already carries the work-area limit. */
export function heightLimits(geo: PanelGeometryLike) {
  const max = Math.max(1, Math.min(geo.maxHeight, geo.bounds.maxHeight));
  return { min: Math.min(geo.bounds.minHeight, max), max };
}

/** Center that keeps a panel of `width` inside the work area margins. */
export function clampCenter(centerX: number, width: number, geo: PanelGeometryLike): number {
  const { L, R } = lane(geo);
  return Math.min(Math.max(centerX, L + width / 2), R - width / 2);
}

/** Center under the anchor for this width (the docked spot). */
export function dockCenter(width: number, geo: PanelGeometryLike): number {
  return clampCenter(geo.anchorCenterX, width, geo);
}

export function isDocked(centerX: number, width: number, geo: PanelGeometryLike): boolean {
  return Math.abs(centerX - dockCenter(width, geo)) < 1;
}

export function isDefaultSize(view: Pick<PanelView, 'width' | 'height'>, geo: PanelGeometryLike): boolean {
  return Math.round(view.width) === geo.bounds.defaultWidth && Math.round(view.height) === geo.bounds.defaultHeight;
}

/** A header drag: x is clamped to the work area; `hitX` names the edge the raw position pushed past. */
export function moveTo(rawCx: number, width: number, geo: PanelGeometryLike): { centerX: number; hitX: HitX | null } {
  const { L, R } = lane(geo);
  const hitX: HitX | null = rawCx - width / 2 < L - 0.5 ? 'left' : rawCx + width / 2 > R + 0.5 ? 'right' : null;
  return { centerX: clampCenter(rawCx, width, geo), hitX };
}

/**
 * A rail drag, symmetric around the panel's current center. Side rails move both edges by the pointer's outward travel;
 * at a work-area edge both sides stop together (the mockup's `clamp` rule), which reports `edge` over `max`.
 */
export function resizeSymmetric(dir: ResizeDir, dx: number, dy: number, start: PanelView, geo: PanelGeometryLike):
  { width: number; height: number; centerX: number; hitW: HitSize | null; hitH: HitSize | null } {
  const { L: laneL, R: laneR } = lane(geo);
  let hitW: HitSize | null = null;
  let hitH: HitSize | null = null;
  let width = start.width;
  let centerX = start.centerX;
  let height = start.height;
  if (dir.includes('l') || dir.includes('r')) {
    const { min: minW, max: maxW } = widthLimits(geo);
    let d = dir.includes('l') ? -dx : dx; // outward travel of the dragged edge
    const W0 = start.width;
    let Wsym = W0 + 2 * d;
    if (Wsym > maxW) { Wsym = maxW; hitW = 'max'; }
    if (Wsym < minW) { Wsym = minW; hitW = 'min'; }
    d = (Wsym - W0) / 2;
    let L = start.centerX - W0 / 2 - d;
    let R = start.centerX + W0 / 2 + d;
    if (L < laneL || R > laneR) {
      const room = Math.min(start.centerX - W0 / 2 - laneL, laneR - start.centerX - W0 / 2);
      d = Math.max(Math.min(d, room), (minW - W0) / 2);
      L = start.centerX - W0 / 2 - d;
      R = start.centerX + W0 / 2 + d;
      hitW = 'edge';
    }
    width = R - L;
    centerX = (L + R) / 2;
  }
  if (dir.includes('b')) {
    const { min: minH, max: maxH } = heightLimits(geo);
    let H = start.height + dy;
    if (H > maxH) { H = maxH; hitH = 'max'; }
    if (H < minH) { H = minH; hitH = 'min'; }
    height = H;
  }
  return { width, height, centerX, hitW, hitH };
}

function offset(centerX: number, geo: PanelGeometryLike) {
  return Math.round(centerX - geo.anchorCenterX);
}

/** Position relative to the anchor: `on Search`, `+120 from Search`, `−40 from Search` (U+2212). */
export function relText(centerX: number, geo: PanelGeometryLike): string {
  const d = offset(centerX, geo);
  return d === 0 ? `on ${geo.anchorLabel}` : `${d > 0 ? '+' : MINUS}${Math.abs(d)} from ${geo.anchorLabel}`;
}

/** The spoken form: `docked under Search`, `120 right of Search`. */
export function relSpoken(centerX: number, geo: PanelGeometryLike): string {
  const d = offset(centerX, geo);
  return d === 0 ? `docked under ${geo.anchorLabel}` : `${Math.abs(d)} ${d > 0 ? 'right' : 'left'} of ${geo.anchorLabel}`;
}

export function sizeText(view: Pick<PanelView, 'width' | 'height'>): string {
  return `${Math.round(view.width)} × ${Math.round(view.height)}`;
}

/** State chip: `Default` (docked at the default size), `Adjusted`, `Moved · x N`, else `Remembered`. */
export function chipState(view: PanelView, geo: PanelGeometryLike, adjusted: boolean): { label: string; icon: boolean } {
  const docked = isDocked(view.centerX, view.width, geo);
  if (docked && isDefaultSize(view, geo)) return { label: 'Default', icon: false };
  if (adjusted) return { label: 'Adjusted', icon: true };
  if (!docked) return { label: `Moved · x ${Math.round(view.centerX)}`, icon: true };
  return { label: 'Remembered', icon: true };
}

// ------------------------------------------------------------------------------------------------ readouts

/** While moving: `x N · <rel>` plus `EDGE` when the pointer pushes past the work area. */
export function moveReadout(centerX: number, geo: PanelGeometryLike, hitX: HitX | null = null): ReadoutSegment[] {
  const out: ReadoutSegment[] = [{ t: 'text', v: `x ${Math.round(centerX)} · ${relText(centerX, geo)}` }];
  if (hitX) out.push({ t: 'b', v: 'edge' });
  return out;
}

/** While resizing: `W × H`, the limit hit, then `center N`. */
export function resizeReadout(view: PanelView, hit: HitSize | null = null): ReadoutSegment[] {
  const out: ReadoutSegment[] = [{ t: 'text', v: sizeText(view) }];
  if (hit) out.push({ t: 'b', v: hit });
  out.push({ t: 'em', v: `center ${Math.round(view.centerX)}` });
  return out;
}

export function cancelledReadout(): ReadoutSegment[] {
  return [{ t: 'text', v: 'cancelled' }];
}

export function defaultSizeReadout(view: PanelView): ReadoutSegment[] {
  return [{ t: 'text', v: sizeText(view) }, { t: 'em', v: 'DEFAULT SIZE' }];
}

export function dockedReadout(geo: PanelGeometryLike): ReadoutSegment[] {
  return [{ t: 'em', v: 'DOCKED' }, { t: 'text', v: ` ${geo.anchorLabel}` }];
}

/** The polite announcement after a commit. */
export function commitAnnouncement(kind: 'move' | 'size', view: PanelView, geo: PanelGeometryLike): string {
  return kind === 'move'
    ? `Center ${Math.round(view.centerX)}, ${relSpoken(view.centerX, geo)}`
    : `Width ${Math.round(view.width)}, height ${Math.round(view.height)}`;
}
