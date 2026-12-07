import { EVENTS } from '../../ipc/events.js';
import {
  hideTaskGallery as hideTaskGalleryNative,
  showTaskGallery as showTaskGalleryNative,
  type TaskGalleryLayout
} from '../../lib/taskGallery';
import { taskGroupGalleryItems, type TaskWindowGroup } from '../../lib/taskbarGroups';
import {
  TASK_PREVIEW_HIDE_DELAY_MS,
  acknowledgeTaskGalleryTransition,
  shouldCancelTaskGalleryClose,
  shouldDeferTaskGalleryClose,
  type TaskPreviewHoverEnter
} from '../../lib/taskbarUi';
import type { TaskbarWarmClock } from './taskbarWarmClock';

export type GalleryDeps = {
  /** Cold/warm hover clock shared with the tile preview (the hover dwell is 180 ms cold, 30 ms warm). */
  clock: TaskbarWarmClock;
  group(key: string): TaskWindowGroup | undefined;
  /** Whether the group is currently shown as a capsule (only capsules open a gallery). */
  isCapsule(group: TaskWindowGroup): boolean;
  capsuleElement(groupKey: string): HTMLElement | null;
  latestMenuToken(): string | null;
  isDragging(groupKey: string): boolean;
  dragPointerActive(): boolean;
  clearPreviewHideTimer(): void;
};

/** The native gallery flyout of a grouped capsule: nonce, anchor, layout and hover timers. */
export class TaskGalleryController {
  openGroupKey = $state<string | null>(null);
  openLayout = $state.raw<TaskGalleryLayout | null>(null);
  openNonce: string | null = null;
  #clickTransitionNonce: string | null = null;
  /** The open gallery was asked to take focus (opened by click, or a click on the hover-opened one). */
  #focusRequested = false;
  #anchor: { left: number; width: number } | null = null;
  #layoutRequest = 0;
  #openTimer: number | null = null;
  #closeTimer: number | null = null;
  readonly #deps: GalleryDeps;

  constructor(deps: GalleryDeps) {
    this.#deps = deps;
  }

  /** Layout mode shown on the capsule (native layout once known, otherwise a size-based guess). */
  mode(group: TaskWindowGroup) {
    return this.openGroupKey === group.key && this.openLayout
      ? this.openLayout.mode
      : group.windows.length <= 3 ? 'ribbon' : 'matrix';
  }

  resolveOpenGroup(groupKey: string) {
    const next = this.#deps.group(groupKey);
    return next && this.#deps.isCapsule(next) ? next : null;
  }

  cancelOpen = () => {
    if (this.#openTimer === null) return;
    window.clearTimeout(this.#openTimer);
    this.#openTimer = null;
  };

  cancelClose = () => {
    if (this.#closeTimer === null) return;
    window.clearTimeout(this.#closeTimer);
    this.#closeTimer = null;
  };

  dispose() {
    this.cancelOpen();
    this.cancelClose();
    void hideTaskGalleryNative().catch(() => undefined);
  }

  #clearOpenState() {
    this.openGroupKey = null;
    this.openNonce = null;
    this.#clickTransitionNonce = null;
    this.#focusRequested = false;
    this.#anchor = null;
    this.openLayout = null;
    this.#deps.clock.setGalleryActive(false);
  }

  close = async () => {
    this.cancelOpen();
    this.cancelClose();
    const nonce = this.openNonce;
    this.#clearOpenState();
    this.#layoutRequest += 1;
    if (!nonce) return;
    await hideTaskGalleryNative(nonce).catch((error) => {
      console.error('Failed to hide task gallery', error);
    });
  };

  async open(group: TaskWindowGroup, anchor: HTMLElement | null, focusGallery: boolean) {
    this.cancelOpen();
    if (this.#deps.isDragging(group.key)) return;
    const menuTokenAtOpen = this.#deps.latestMenuToken();
    const rect = anchor?.getBoundingClientRect();
    const nonce = crypto.randomUUID();
    const windows = taskGroupGalleryItems(group);
    if (this.openNonce) await this.close();
    if (this.#deps.latestMenuToken() !== menuTokenAtOpen) return;
    this.openGroupKey = group.key;
    this.openNonce = nonce;
    this.#clickTransitionNonce = focusGallery ? nonce : null;
    this.#focusRequested = focusGallery;
    this.#anchor = rect ? { left: rect.left, width: rect.width } : null;
    this.openLayout = null;
    this.#deps.clock.setGalleryActive(true);
    const layoutRequest = ++this.#layoutRequest;
    try {
      const nativeLayout = await showTaskGalleryNative({
        nonce,
        groupKey: group.key,
        label: group.label,
        anchorLeft: rect?.left ?? 0,
        anchorWidth: rect?.width ?? 0,
        focusGallery,
        refreshExisting: false,
        windows
      });
      if (this.openNonce === nonce && this.#layoutRequest === layoutRequest && nativeLayout) {
        this.openLayout = nativeLayout;
      }
    } catch (error) {
      if (this.openNonce === nonce) {
        this.#clearOpenState();
      }
      console.error(`Failed to show task gallery for ${group.key}`, error);
    }
  }

  /**
   * A click on a capsule: open its gallery focused; on a gallery that hover already opened, hand it focus
   * (same session, no hide, no reopen); on one that already has focus, close it.
   */
  clickToggle(group: TaskWindowGroup, anchor: HTMLElement | null) {
    if (this.openGroupKey !== group.key || !this.openNonce) {
      void this.open(group, anchor, true);
      return;
    }
    if (this.#focusRequested) {
      void this.close();
      return;
    }
    this.cancelOpen();
    this.cancelClose();
    const nonce = this.openNonce;
    // Like a click-open: keep it up while the pointer travels from the capsule into the gallery.
    this.#clickTransitionNonce = nonce;
    this.#focusRequested = true;
    const rect = anchor?.getBoundingClientRect();
    if (rect) this.#anchor = { left: rect.left, width: rect.width };
    const layoutRequest = ++this.#layoutRequest;
    void showTaskGalleryNative({
      nonce,
      groupKey: group.key,
      label: group.label,
      anchorLeft: rect?.left ?? this.#anchor?.left ?? 0,
      anchorWidth: rect?.width ?? this.#anchor?.width ?? 0,
      focusGallery: true,
      refreshExisting: true,
      windows: taskGroupGalleryItems(group)
    }).then((nativeLayout) => {
      if (this.openNonce === nonce && this.#layoutRequest === layoutRequest && nativeLayout) {
        this.openLayout = nativeLayout;
      }
    }).catch((error) => console.error(`Failed to focus task gallery for ${group.key}`, error));
  }

  scheduleClose(groupKey: string) {
    this.cancelOpen();
    this.cancelClose();
    if (this.openGroupKey !== groupKey) return;
    if (shouldDeferTaskGalleryClose(this.#clickTransitionNonce, this.openNonce)) return;
    this.#closeTimer = window.setTimeout(() => {
      this.#closeTimer = null;
      if (this.openGroupKey === groupKey) void this.close();
    }, TASK_PREVIEW_HIDE_DELAY_MS);
  }

  scheduleOpen(group: TaskWindowGroup, event: MouseEvent) {
    this.cancelClose();
    if (this.openGroupKey === group.key || this.#deps.dragPointerActive()) return;
    this.cancelOpen();
    const anchor = event.currentTarget as HTMLElement | null;
    this.#openTimer = window.setTimeout(() => {
      this.#openTimer = null;
      const next = this.resolveOpenGroup(group.key);
      if (next) void this.open(next, anchor, false);
    }, this.#deps.clock.delay());
  }

  /** The window list changed: close a gallery whose group stopped being a capsule, else refresh it in place. */
  syncAfterSnapshot(nextGroups: TaskWindowGroup[]) {
    const openKey = this.openGroupKey;
    const galleryGroup = openKey ? nextGroups.find((group) => group.key === openKey) : null;
    if (openKey && (!galleryGroup || galleryGroup.windows.length < 2 || !this.#deps.isCapsule(galleryGroup))) {
      void this.close();
      return;
    }
    if (!galleryGroup || !this.openNonce) return;
    const galleryRect = this.#deps.capsuleElement(galleryGroup.key)?.getBoundingClientRect();
    this.#anchor = galleryRect ? { left: galleryRect.left, width: galleryRect.width } : this.#anchor;
    const nonce = this.openNonce;
    const layoutRequest = ++this.#layoutRequest;
    void showTaskGalleryNative({
      nonce,
      groupKey: galleryGroup.key,
      label: galleryGroup.label,
      anchorLeft: galleryRect?.left ?? this.#anchor?.left ?? 0,
      anchorWidth: galleryRect?.width ?? this.#anchor?.width ?? 0,
      focusGallery: false,
      refreshExisting: true,
      windows: taskGroupGalleryItems(galleryGroup)
    }).then((nativeLayout) => {
      if (this.openNonce === nonce && this.#layoutRequest === layoutRequest && nativeLayout) {
        this.openLayout = nativeLayout;
      }
    }).catch((error) => console.error(`Failed to refresh task gallery for ${galleryGroup.key}`, error));
  }

  /** Native EVENTS.taskGalleryClosed. */
  handleNativeClosed = (payload: { nonce: string | null }) => {
    if (payload.nonce && payload.nonce !== this.openNonce) return;
    this.#clearOpenState();
    this.#layoutRequest += 1;
  };

  handleHoverEnter = (payload: TaskPreviewHoverEnter) => {
    this.#deps.clearPreviewHideTimer();
    if (!shouldCancelTaskGalleryClose(payload, this.openNonce)) return;
    this.cancelClose();
    if (payload.source === 'gallery') {
      this.#clickTransitionNonce = acknowledgeTaskGalleryTransition(this.#clickTransitionNonce, payload.nonce);
    }
  };
}
