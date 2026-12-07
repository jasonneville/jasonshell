import { tick } from 'svelte';
import {
  taskGroupDisplayMode,
  taskbarStripPressureState,
  type TaskWindowGroup
} from '../../lib/taskbarGroups';
import { keyboardReorderStep, moveOrderedItem, reorderAnnouncement, type KeyboardReorderStep } from '../../lib/keyboardReorder';
import { LiveAnnouncer } from '../../lib/liveAnnouncer.svelte';
import { nextTaskbarFocusIndex, taskbarOverflowState } from './taskbarUxState';
import type { TaskbarModel } from './taskbarModel.svelte';

/** Width of one directly shown task tile; a capsule collapses a group of 2+ windows to this. */
const DIRECT_TILE_WIDTH = 160;
const CAPSULE_WIDTH = 96;
const PRESSURE_ENTER_PX = 24;
const PRESSURE_EXIT_PX = 48;

const NAV_KEYS = ['ArrowLeft', 'ArrowRight', 'ArrowUp', 'ArrowDown', 'Home', 'End'];

export const tileStopId = (hwnd: string) => `w:${hwnd}`;
export const capsuleStopId = (groupKey: string) => `g:${groupKey}`;

/** The scrolling task strip: width, overflow summary, direct/capsule display pressure and roving focus. */
export class TaskStripController {
  el: HTMLElement | null = null;
  launcherStrip: HTMLElement | null = null;
  width = $state(0);
  overflow = $state.raw(taskbarOverflowState(0, 0, 0));
  /** Polite region text for keyboard group moves (kept apart from the overflow summary). */
  readonly announcer = new LiveAnnouncer();
  #pressure = false;
  pressure = $derived.by(() => {
    const next = taskbarStripPressureState({
      previousPressure: this.#pressure,
      availableWidth: this.width,
      requiredDirectWidth: this.#model.groups.reduce((total, group) => {
        const base = group.windows.length === 1 ? DIRECT_TILE_WIDTH : DIRECT_TILE_WIDTH * group.windows.length;
        return total + (group.windows.length >= 2 ? CAPSULE_WIDTH : base);
      }, 0),
      enterThreshold: PRESSURE_ENTER_PX,
      exitThreshold: PRESSURE_EXIT_PX
    });
    this.#pressure = next;
    return next;
  });
  /** Roving tabindex: the strip is one Tab stop, held by the last focused tile (else the first). */
  tabStopId = $state<string | null>(null);
  readonly #model: TaskbarModel;
  #stopIds = $derived.by(() => this.#model.groups.flatMap((group) => this.display(group) === 'direct'
    ? group.windows.map((taskWindow) => tileStopId(taskWindow.hwnd))
    : [capsuleStopId(group.key)]));
  #effectiveTabStop = $derived.by(() => {
    const ids = this.#stopIds;
    return this.tabStopId !== null && ids.includes(this.tabStopId) ? this.tabStopId : (ids[0] ?? null);
  });
  readonly #isPointerDragActive: () => boolean;

  constructor(model: TaskbarModel, options: { isPointerDragActive?: () => boolean } = {}) {
    this.#model = model;
    this.#isPointerDragActive = options.isPointerDragActive ?? (() => false);
  }

  display(group: TaskWindowGroup) {
    return taskGroupDisplayMode(group, { policy: 'auto', pressure: this.pressure });
  }

  /** `tabindex` of a tile or capsule: 0 for the strip's one Tab stop, -1 for the rest (arrows still reach them). */
  tabIndexFor(stopId: string): 0 | -1 {
    return this.#effectiveTabStop === stopId ? 0 : -1;
  }

  /** Make `button` the Tab stop. The DOM is updated synchronously so a Tab pressed right after sees it. */
  setTabStop(button: HTMLElement) {
    const id = button.dataset.stopId;
    if (!id) return;
    this.tabStopId = id;
    for (const item of this.el?.querySelectorAll<HTMLElement>('.task-button') ?? []) {
      item.tabIndex = item === button ? 0 : -1;
    }
  }

  displayClass(group: TaskWindowGroup) {
    return this.display(group) === 'capsule' ? 'task-group-capsule' : 'task-group-direct';
  }

  /** The group's capsule button, found through the strip rather than the whole document. */
  capsuleElement(groupKey: string): HTMLElement | null {
    return this.el?.querySelector<HTMLElement>(`[data-task-group-key="${CSS.escape(groupKey)}"] .task-capsule`) ?? null;
  }

  groupRects() {
    return Array.from(this.el?.querySelectorAll<HTMLElement>('[data-task-group-key]') ?? [])
      .map((element) => {
        const rect = element.getBoundingClientRect();
        return { key: element.dataset.taskGroupKey ?? '', left: rect.left, width: rect.width };
      })
      .filter((rect) => rect.key);
  }

  update = () => {
    const groupCount = this.#model.groups.length;
    if (!this.el) {
      this.overflow = taskbarOverflowState(0, 0, groupCount);
      return;
    }
    this.width = this.el.clientWidth;
    this.overflow = taskbarOverflowState(this.el.clientWidth, this.el.scrollWidth, groupCount);
  };

  /** Re-measure; with `afterRender` wait for the DOM to reflect new windows first. */
  scheduleUpdate(afterRender: boolean) {
    if (afterRender) void tick().then(this.update);
    else this.update();
  }

  handleKeydown = (event: KeyboardEvent) => {
    // Alt+Shift+ArrowLeft/Right reorders; it is checked before roving focus so it never moves focus.
    const reorderStep = keyboardReorderStep(event);
    if (reorderStep !== null) {
      event.preventDefault();
      event.stopPropagation();
      // A pointer drag owns the order until it finishes or is cancelled (which restores the original order).
      if (!this.#isPointerDragActive()) this.#moveGroup(event.target, reorderStep);
      return;
    }
    if (!NAV_KEYS.includes(event.key)) return;
    const buttons = Array.from(this.el?.querySelectorAll<HTMLButtonElement>('.task-button') ?? []);
    if (!buttons.length) return;
    const currentIndex = Math.max(0, buttons.indexOf(document.activeElement as HTMLButtonElement));
    const nextIndex = nextTaskbarFocusIndex(currentIndex, buttons.length, event.key);
    if (nextIndex < 0) return;
    event.preventDefault();
    const next = buttons[nextIndex];
    if (!next) return;
    this.setTabStop(next);
    next.focus();
    next.scrollIntoView({ block: 'nearest', inline: 'nearest' });
    this.update();
  };

  /**
   * Moves the focused tile's whole group (a capsule or every direct tile of it) one slot in the in-memory
   * group order, exactly as a pointer drag does; nothing is saved. Window snapshots keep that order.
   */
  #moveGroup(target: EventTarget | null, step: KeyboardReorderStep) {
    const button = target instanceof Element ? target.closest<HTMLElement>('.task-button') : null;
    const groupElement = button?.closest<HTMLElement>('[data-task-group-key]');
    const key = groupElement?.dataset.taskGroupKey;
    if (!button || !groupElement || !key || !this.el?.contains(groupElement)) return;
    const moved = moveOrderedItem(this.#model.groupOrder, key, step);
    if (!moved) return;
    const buttonIndex = Array.from(groupElement.querySelectorAll('.task-button')).indexOf(button);
    const label = this.#model.groups.find((group) => group.key === key)?.label ?? key;
    this.#model.groupOrder = moved.order;
    this.announcer.announce(reorderAnnouncement(label, moved.index, moved.order.length));
    void tick().then(() => {
      const next = button.isConnected
        ? button
        : this.el?.querySelector(`[data-task-group-key="${CSS.escape(key)}"]`)
          ?.querySelectorAll<HTMLElement>('.task-button')[Math.max(0, buttonIndex)];
      if (!next) return;
      if (document.activeElement !== next) next.focus();
      next.scrollIntoView({ block: 'nearest', inline: 'nearest' });
      this.update();
    });
  }
}
