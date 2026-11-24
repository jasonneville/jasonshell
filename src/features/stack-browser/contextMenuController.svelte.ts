import { tick } from 'svelte';
import { createLatest } from '../../lib/latest';
import type { StackEntry, StackOpenWithCandidate } from '../../lib/stackPopup';
import { positionScrollableContextMenuInViewport } from '../../lib/contextMenuPosition';
import { selectStackEntry } from '../../lib/stackPopupState';
import {
  STACK_CONTEXT_MENU_VIEWPORT_PADDING,
  layoutTopWithin,
  placeOpenWithSubmenu,
  type StackContextMenuPlacement
} from './contextMenuLayout';
import { STACK_BROWSER_BACKGROUND_CONTEXT_MENU_IGNORE_SELECTORS } from './viewModel';
import { operationErrorMessage } from './stackBrowserHelpers';
import type { StackBrowserApi } from './stackBrowserApi';
import type { StackPopupCore } from './popupCore.svelte';

const OPEN_WITH_CLOSE_DELAY_MS = 220;

/**
 * Row and background context menus and the "Open with" submenu: opening, viewport placement,
 * hover/keyboard intent, and launching the chosen app. Placement reads layout geometry only, so it
 * is stable while the menu's open animation (a transform) is still running.
 */
export class ContextMenuController {
  openWithOpen = $state(false);
  openWithStatus = $state<'loading' | 'ready' | 'error'>('ready');
  openWithCandidates = $state.raw<StackOpenWithCandidate[]>([]);
  openWithPending = $state.raw<StackOpenWithCandidate[] | null>(null);
  openWithPosition = $state({ x: 8, y: 8 });
  submenuOpensLeft = $state(false);

  /** Bound by the menu view; plain on purpose. */
  elements: {
    rowMenu: HTMLDivElement | null;
    backgroundMenu: HTMLDivElement | null;
    submenu: HTMLDivElement | null;
    submenuPanel: HTMLDivElement | null;
    trigger: HTMLButtonElement | null;
  } = { rowMenu: null, backgroundMenu: null, submenu: null, submenuPanel: null, trigger: null };

  private launching = false;
  private closeTimer: number | null = null;
  private readonly candidateLoads = createLatest();

  constructor(private readonly core: StackPopupCore, private readonly api: StackBrowserApi) {}

  dispose(): void {
    this.closeMenus();
  }

  // ----- open / close -----

  closeMenus = (): void => {
    this.candidateLoads.retire();
    this.closeOpenWith();
    this.openWithCandidates = [];
    this.openWithPending = null;
    this.core.rowMenu = null;
    this.core.backgroundMenu = null;
  };

  /** Show the row menu for `entry` at a viewport point. */
  openRowMenu(entry: StackEntry, x: number, y: number): void {
    const core = this.core;
    this.closeMenus();
    core.rowMenu = { x, y, path: entry.path };
    void this.loadCandidates(entry);
    core.backgroundMenu = null;
    void this.position();
  }

  handleRowContextMenu = (event: MouseEvent, entry: StackEntry): void => {
    const core = this.core;
    if (core.hasRetainedRows) return;
    event.preventDefault();
    event.stopPropagation();
    if (!core.view.selectedPaths.includes(entry.path)) core.view = selectStackEntry(core.view, entry.path);
    this.openRowMenu(entry, event.clientX, event.clientY);
  };

  private shouldIgnoreBackground(event: MouseEvent): boolean {
    const target = event.target instanceof HTMLElement ? event.target : null;
    return !!target?.closest(STACK_BROWSER_BACKGROUND_CONTEXT_MENU_IGNORE_SELECTORS.join(','));
  }

  handleBackgroundContextMenu = (event: MouseEvent): void => {
    const core = this.core;
    if (core.gitStatusPopupOpen || this.shouldIgnoreBackground(event)) return;
    event.preventDefault();
    event.stopPropagation();
    this.closeMenus();
    core.backgroundMenu = { x: event.clientX, y: event.clientY };
    void this.position();
  };

  // ----- open-with candidates and launch -----

  private async loadCandidates(entry: StackEntry): Promise<void> {
    const core = this.core;
    const token = this.candidateLoads.begin();
    this.openWithCandidates = [];
    if (entry.entryType !== 'File') {
      this.openWithStatus = 'ready';
      return;
    }
    this.openWithStatus = 'loading';
    try {
      const candidates = await this.api.listOpenWithCandidates(entry.path);
      if (this.candidateLoads.isCurrent(token) && core.rowMenu?.path === entry.path) {
        // Never insert rows underneath an engaged pointer or keyboard focus.
        if (this.openWithOpen) this.openWithPending = candidates;
        else this.openWithCandidates = candidates;
        this.openWithStatus = 'ready';
        void this.position();
      }
    } catch (error) {
      console.error('Failed to load Open With candidates', error);
      if (this.candidateLoads.isCurrent(token) && core.rowMenu?.path === entry.path) this.openWithStatus = 'error';
    }
  }

  private async launch(open: (path: string) => Promise<void>, logLabel: string, fallback: string): Promise<void> {
    const core = this.core;
    const path = core.rowMenu?.path;
    if (!path || core.selectedEntry?.entryType !== 'File' || this.launching) return;
    this.launching = true;
    this.closeMenus();
    try {
      await open(path);
      core.errorMessage = '';
    } catch (error) {
      console.error(logLabel, error);
      core.errorMessage = operationErrorMessage(error, fallback);
    } finally {
      this.launching = false;
    }
  }

  openWithPicker = (): Promise<void> =>
    this.launch((path) => this.api.openItemWithPicker(path), 'Failed to open stack item with picker', 'Open with unavailable');

  openWithApp = (app: StackOpenWithCandidate): Promise<void> =>
    this.launch((path) => this.api.openItemWithApp(path, app.id), 'Failed to open stack item with app', `Open with ${app.label} unavailable`);

  // ----- submenu intent -----

  cancelOpenWithClose(): void {
    if (this.closeTimer !== null) window.clearTimeout(this.closeTimer);
    this.closeTimer = null;
  }

  closeOpenWith = (restoreFocus = false): void => {
    this.cancelOpenWithClose();
    this.openWithOpen = false;
    if (this.openWithPending) {
      this.openWithCandidates = this.openWithPending;
      this.openWithPending = null;
    }
    if (restoreFocus) this.elements.trigger?.focus({ preventScroll: true });
  };

  scheduleOpenWithClose = (): void => {
    // Movement across neighboring rows is transit, not an immediate dismissal.
    // Keep the original deadline so settling over another action still closes.
    if (!this.openWithOpen || this.closeTimer !== null) return;
    this.closeTimer = window.setTimeout(() => this.closeOpenWith(), OPEN_WITH_CLOSE_DELAY_MS);
  };

  openOpenWith = async (focus = false): Promise<void> => {
    const core = this.core;
    if (!core.rowMenu || core.selectedEntry?.entryType !== 'File') return;
    this.cancelOpenWithClose();
    this.openWithOpen = true;
    await this.position();
    if (focus && this.openWithOpen) this.elements.submenuPanel?.querySelector<HTMLElement>('button:not(:disabled)')?.focus();
  };

  handleParentMenuPointer = (event: PointerEvent): void => {
    if ((event.target as HTMLElement).closest('.context-submenu')) this.cancelOpenWithClose();
    else this.scheduleOpenWithClose();
  };

  handleRowMenuKeydown = async (event: KeyboardEvent): Promise<void> => {
    // The folder's window-level shortcuts must not activate files behind a menu.
    event.stopPropagation();
    const panel = this.elements.submenuPanel;
    if (event.key === 'Escape') {
      event.preventDefault();
      if (this.openWithOpen) this.closeOpenWith(true);
      else this.closeMenus();
      return;
    }
    const inSubmenu = panel?.contains(event.target as Node);
    if (inSubmenu && event.key === 'ArrowLeft') {
      event.preventDefault();
      this.closeOpenWith(true);
    } else if (inSubmenu && ['ArrowDown', 'ArrowUp', 'Home', 'End'].includes(event.key)) {
      event.preventDefault();
      const buttons = Array.from(panel!.querySelectorAll<HTMLButtonElement>('button:not(:disabled)'));
      const index = buttons.indexOf(document.activeElement as HTMLButtonElement);
      const next = event.key === 'Home' ? 0 : event.key === 'End' ? buttons.length - 1 : (index + (event.key === 'ArrowUp' ? -1 : 1) + buttons.length) % buttons.length;
      buttons[next]?.focus();
    } else if (event.target === this.elements.trigger && ['ArrowRight', 'Enter', ' '].includes(event.key)) {
      event.preventDefault();
      await this.openOpenWith(event.key === 'ArrowRight');
    }
  };

  /** Re-place the submenu whenever its content changes size. */
  observeSubmenuContent = (node: HTMLElement) => {
    const observer = new ResizeObserver(() => { if (this.openWithOpen) void this.position(); });
    observer.observe(node);
    return () => observer.disconnect();
  };

  // ----- placement -----

  async position(): Promise<void> {
    const core = this.core;
    await tick();
    const els = this.elements;
    if (core.rowMenu && els.rowMenu) {
      core.rowMenu = this.placeMenu(core.rowMenu, els.rowMenu);
      await tick();
      if (core.rowMenu && els.rowMenu) core.rowMenu = this.placeSubmenu(core.rowMenu, els.rowMenu);
    }
    if (core.backgroundMenu && els.backgroundMenu) core.backgroundMenu = this.placeMenu(core.backgroundMenu, els.backgroundMenu);
  }

  private placeMenu<T extends StackContextMenuPlacement>(menu: T, element: HTMLElement): T {
    // Layout size, not getBoundingClientRect(): the open animation scales the menu.
    const placement = positionScrollableContextMenuInViewport(
      menu,
      { width: element.offsetWidth, height: element.offsetHeight },
      { width: window.innerWidth, height: window.innerHeight },
      STACK_CONTEXT_MENU_VIEWPORT_PADDING
    );
    return { ...menu, ...placement, width: element.offsetWidth, submenuMaxHeight: placement.maxHeight };
  }

  private placeSubmenu<T extends StackContextMenuPlacement>(menu: T, element: HTMLElement): T {
    const els = this.elements;
    const measured = els.trigger ? layoutTopWithin(els.trigger, element) : Number.NaN;
    const triggerTop = Number.isNaN(measured)
      ? (els.trigger?.getBoundingClientRect().top ?? element.getBoundingClientRect().top)
      : menu.y + measured;
    const placement = placeOpenWithSubmenu({
      menuLeft: menu.x,
      menuTop: menu.y,
      menuWidth: element.offsetWidth,
      triggerTop,
      panelWidth: els.submenuPanel?.offsetWidth,
      panelHeight: els.submenuPanel?.offsetHeight,
      viewport: { width: window.innerWidth, height: window.innerHeight }
    });
    this.submenuOpensLeft = placement.opensLeft;
    this.openWithPosition = placement.position;
    return { ...menu, ...placement.menu };
  }
}
