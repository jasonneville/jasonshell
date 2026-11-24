export const STACK_CONTEXT_MENU_VIEWPORT_PADDING = 8;
const SUBMENU_GAP = 4;
const FALLBACK_SUBMENU_WIDTH = 144;

export type StackContextMenuPlacement = {
  x: number;
  y: number;
  maxHeight?: number;
  width?: number;
  submenuMaxHeight?: number;
  submenuTop?: number;
};

export type Viewport = { width: number; height: number };

export function availableContextMenuHeight(viewportHeight: number): number {
  return Math.max(0, viewportHeight - STACK_CONTEXT_MENU_VIEWPORT_PADDING * 2);
}

export function contextMenuMaxHeightCss(menu: StackContextMenuPlacement, viewportHeight: number): string {
  return `${Math.max(0, Math.round(menu.maxHeight ?? availableContextMenuHeight(viewportHeight)))}px`;
}

export function contextMenuWidthCss(menu: StackContextMenuPlacement): string {
  return `${Math.max(0, Math.round(menu.width ?? 0))}px`;
}

export function contextSubmenuMaxHeightCss(menu: StackContextMenuPlacement, viewportHeight: number): string {
  return `${Math.max(0, Math.round(menu.submenuMaxHeight ?? menu.maxHeight ?? availableContextMenuHeight(viewportHeight)))}px`;
}

export function contextSubmenuTopCss(menu: StackContextMenuPlacement): string {
  return `${Math.max(0, Math.round(menu.submenuTop ?? 0))}px`;
}

export type SubmenuPlacementInput = {
  /** Viewport-relative left/top of the (already clamped) parent menu: its `left`/`top` styles, never a transformed rect. */
  menuLeft: number;
  menuTop: number;
  /** Layout (untransformed) size of the parent menu. */
  menuWidth: number;
  /** Viewport-relative top of the "Open with" trigger, derived from layout offsets. */
  triggerTop: number;
  /** Layout size of the submenu panel, when mounted. */
  panelWidth?: number;
  panelHeight?: number;
  viewport: Viewport;
};

export type SubmenuPlacement = {
  opensLeft: boolean;
  position: { x: number; y: number };
  menu: { width: number; submenuMaxHeight: number; submenuTop: number };
};

/**
 * Where the Open-with submenu goes. Inputs are layout measurements only, so the result is identical
 * while the parent menu's open animation (a scale transform) is still running.
 */
export function placeOpenWithSubmenu(input: SubmenuPlacementInput): SubmenuPlacement {
  const padding = STACK_CONTEXT_MENU_VIEWPORT_PADDING;
  const width = input.panelWidth ?? FALLBACK_SUBMENU_WIDTH;
  const menuRight = input.menuLeft + input.menuWidth;
  const opensLeft = menuRight + width + SUBMENU_GAP > input.viewport.width
    && input.menuLeft > input.viewport.width - menuRight;
  const x = opensLeft ? input.menuLeft - width - SUBMENU_GAP : menuRight + SUBMENU_GAP;
  return {
    opensLeft,
    position: {
      x: Math.max(padding, Math.min(x, input.viewport.width - padding - width)),
      y: Math.max(padding, Math.min(input.triggerTop, input.viewport.height - padding - (input.panelHeight ?? 0)))
    },
    menu: {
      width: input.menuWidth,
      submenuMaxHeight: availableContextMenuHeight(input.viewport.height),
      submenuTop: Math.max(0, input.triggerTop - input.menuTop)
    }
  };
}

/** Sum of layout offsets from `el` up to `ancestor` (no transforms involved); NaN when `ancestor` is not on the offsetParent chain. */
export function layoutTopWithin(el: HTMLElement, ancestor: HTMLElement): number {
  let top = 0;
  let node: HTMLElement | null = el;
  while (node && node !== ancestor) {
    top += node.offsetTop;
    node = node.offsetParent as HTMLElement | null;
  }
  return node === ancestor ? top + ancestor.clientTop - ancestor.scrollTop : Number.NaN;
}
