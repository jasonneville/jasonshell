import { EVENTS } from '../../ipc/events.js';
import { AUDIO_PANEL_CLOSED_EVENT, hideAudioPanel, showAudioPanel } from '../../lib/audio';
import { CALENDAR_PANEL_CLOSED_EVENT, hideCalendarPanel, showCalendarPanel } from '../../lib/calendarPanel';
import { COMMAND_PANEL_CLOSED_EVENT, hideCommandPanel, showCommandPanel } from '../../lib/commandPanel';
import { createLauncherPressGuard, type LauncherPressGuard } from '../../lib/launcherPress';
import { prewarmPanel } from '../../lib/prewarmPanel';
import { showProcessManager } from '../../lib/processManager';
import { showSettingsPanel } from '../../lib/settingsPanel';
import { showStackPopup, requestStackPopupClose, toggleStackPopup } from '../../lib/stackPopup';
import { TERMINAL_PANEL_CLOSED_EVENT, hideTerminalPanel, showTerminalPanel } from '../../lib/terminalPanel';
import {
  TRAY_HOVER_HIDE_DELAY_MS,
  TRAY_HOVER_SHOW_DELAY_MS,
  TRAY_PANEL_CLOSED_EVENT,
  hideTrayPanel,
  showTrayPanel
} from '../../lib/trayPanel';
import type { TopBarRefs } from './topBarRefs';

export type AnchoredPanelKind = 'audio' | 'tray' | 'terminal' | 'command' | 'calendar';

/** How long a press waits for a reorder drag to start before it opens the Process Manager. */
const PROCESS_MANAGER_PRESS_DELAY_MS = 120;

type AnchorArgs ={ anchorLeft: number; anchorWidth: number };

type PanelDescriptor = {
  label: string;
  closedEvent: string;
  show(anchor: AnchorArgs): Promise<unknown>;
  hide(): Promise<unknown>;
};

const PANELS: Record<AnchoredPanelKind, PanelDescriptor> = {
  audio: { label: 'audio', closedEvent: AUDIO_PANEL_CLOSED_EVENT, show: showAudioPanel, hide: hideAudioPanel },
  tray: { label: 'tray', closedEvent: TRAY_PANEL_CLOSED_EVENT, show: showTrayPanel, hide: hideTrayPanel },
  terminal: { label: 'terminal', closedEvent: TERMINAL_PANEL_CLOSED_EVENT, show: showTerminalPanel, hide: hideTerminalPanel },
  command: { label: 'command', closedEvent: COMMAND_PANEL_CLOSED_EVENT, show: showCommandPanel, hide: hideCommandPanel },
  calendar: { label: 'calendar', closedEvent: CALENDAR_PANEL_CLOSED_EVENT, show: showCalendarPanel, hide: hideCalendarPanel }
};

/** `aria-controls` of the launchers whose panel a blur dismisses (matched from the window pointerdown). */
const LAUNCHER_PANEL_KINDS: Record<string, AnchoredPanelKind | undefined> = {
  'audio-panel': 'audio',
  'tray-panel': 'tray',
  'command-panel': 'command',
  'calendar-panel': 'calendar'
};

/** What a toggle closes before it opens its own panel, and in which order. */
type TogglePlan = {
  /** Close the search panel before (true) or after (false) the other closes. */
  searchFirst: boolean;
  /** Siblings hidden first; only those marked open (every native open goes through this bar, so the flag is reliable). */
  closes: AnchoredPanelKind[];
};

const TOGGLE_PLANS: Record<Exclude<AnchoredPanelKind, 'command'>, TogglePlan> = {
  audio: { searchFirst: false, closes: ['tray', 'command', 'calendar'] },
  tray: { searchFirst: true, closes: ['audio', 'command', 'terminal', 'calendar'] },
  terminal: { searchFirst: true, closes: ['audio', 'tray', 'command', 'calendar'] },
  calendar: { searchFirst: true, closes: ['audio', 'tray', 'command', 'terminal'] }
};

export type PanelsDeps = {
  refs: TopBarRefs;
  /** Hide the search panel and reset its state. */
  closeSearch(): Promise<void>;
  isSearchOpen(): boolean;
  reportSearchActionFailure(message: string): void;
  searchActionErrorMessage(prefix: string, error: unknown): string;
  firstPinPath(): string | undefined;
  isPinTarget(target: Node | null): boolean;
};

/** Open/close/toggle of every panel the top bar anchors, with their mutual exclusion. */
export class PanelsController {
  audioOpen = $state(false);
  trayOpen = $state(false);
  terminalOpen = $state(false);
  commandOpen = $state(false);
  calendarOpen = $state(false);
  stackBrowserOpen = $state(false);
  terminalCompletionPending = $state(false);
  /** closed, previewed by hover (non-activating, leaves on its own), or pinned (stays until closed). */
  trayMode = $state<'closed' | 'hover' | 'pinned'>('closed');
  disposed = false;
  /** Follows the Process Manager's open/closed notifications (any opener, any dismissal). */
  processManagerOpen = false;
  #trayShowTimer: ReturnType<typeof setTimeout> | undefined;
  #trayHideTimer: ReturnType<typeof setTimeout> | undefined;
  #commandRevision = 0;
  #processPress: { dragStarted: () => boolean; target: EventTarget | null; timer: ReturnType<typeof setTimeout> } | undefined;
  #transitions: Promise<void> = Promise.resolve();
  readonly #launcherGuards = new Map<AnchoredPanelKind, LauncherPressGuard>();
  #launcherClickCleanup: (() => void) | undefined;
  /** The tray last closed out of a hover preview (the native closed event arrives after the mode reset). */
  #trayHoverClosed = false;
  readonly #deps: PanelsDeps;

  constructor(deps: PanelsDeps) {
    this.#deps = deps;
  }

  isOpen(kind: AnchoredPanelKind): boolean {
    return this[`${kind}Open`];
  }

  #setOpen(kind: AnchoredPanelKind, open: boolean) {
    this[`${kind}Open`] = open;
    if (kind !== 'tray') return;
    this.#trayHoverClosed = open ? false : this.#trayHoverClosed || this.trayMode === 'hover';
    // Every close path resets the hover state; an explicit open is a pinned one.
    this.#clearTrayTimers();
    this.trayMode = open ? 'pinned' : 'closed';
  }

  #clearTrayTimers() {
    clearTimeout(this.#trayShowTimer);
    clearTimeout(this.#trayHideTimer);
    this.#trayShowTimer = undefined;
    this.#trayHideTimer = undefined;
  }

  #trayHoverBlocked(): boolean {
    return this.trayOpen || this.audioOpen || this.terminalOpen || this.commandOpen || this.calendarOpen
      || this.#deps.isSearchOpen();
  }

  /** Hover or focus on a launcher: build its hidden window ahead of the click, unless it is already open. */
  prewarm(kind: 'audio' | 'calendar' | 'tray') {
    if (!this.disposed && !this.isOpen(kind)) prewarmPanel(kind);
  }

  /** Pointer entered the tray button: preview the panel after a short delay, unless something else is open. */
  hoverEnterTray(target: EventTarget | null) {
    clearTimeout(this.#trayHideTimer);
    this.#trayHideTimer = undefined;
    clearTimeout(this.#trayShowTimer);
    this.#trayShowTimer = undefined;
    if (this.disposed || this.#trayHoverBlocked()) return;
    this.#trayShowTimer = setTimeout(() => {
      this.#trayShowTimer = undefined;
      void this.#showTrayPreview(target);
    }, TRAY_HOVER_SHOW_DELAY_MS);
  }

  async #showTrayPreview(target: EventTarget | null) {
    if (this.disposed || this.#trayHoverBlocked()) return;
    const rect = PanelsController.#anchorRect(target);
    if (!rect) return;
    this.trayOpen = true;
    this.trayMode = 'hover';
    this.#trayHoverClosed = false;
    await showTrayPanel({ anchorLeft: rect.left, anchorWidth: rect.width, activate: false }).catch((error) => {
      if (this.trayMode === 'hover') {
        this.trayOpen = false;
        this.trayMode = 'closed';
        this.#clearTrayTimers();
      }
      console.error('Failed to show tray panel preview', error);
    });
  }

  /** Pointer left the tray button: drop a pending preview, or start the grace period of a shown one. */
  hoverLeaveTray() {
    clearTimeout(this.#trayShowTimer);
    this.#trayShowTimer = undefined;
    this.#scheduleTrayHide();
  }

  #scheduleTrayHide() {
    if (this.trayMode !== 'hover') return;
    clearTimeout(this.#trayHideTimer);
    this.#trayHideTimer = setTimeout(() => {
      this.#trayHideTimer = undefined;
      if (this.trayMode === 'hover') void this.close('tray');
    }, TRAY_HOVER_HIDE_DELAY_MS);
  }

  /** EVENTS.trayPanelHover from the tray panel webview: its pointer, or a press/focus that pins it. */
  receiveTrayHover(payload: unknown) {
    const state = (payload as { state?: unknown } | null | undefined)?.state;
    if (state !== 'enter' && state !== 'leave' && state !== 'pin') return;
    if (this.trayMode === 'closed') return;
    if (state === 'pin') {
      clearTimeout(this.#trayHideTimer);
      this.#trayHideTimer = undefined;
      this.trayMode = 'pinned';
    } else if (state === 'enter') {
      if (this.trayMode === 'hover') {
        clearTimeout(this.#trayHideTimer);
        this.#trayHideTimer = undefined;
      }
    } else {
      this.#scheduleTrayHide();
    }
  }

  /** Native close notification: the panel closed itself. */
  markClosed(kind: AnchoredPanelKind) {
    if (kind === 'command') ++this.#commandRevision;
    // A hover-preview auto-close (read before #setOpen resets the mode) must not arm the press swallow.
    const hoverClose = kind === 'tray' && (this.trayMode === 'hover' || this.#trayHoverClosed);
    this.#setOpen(kind, false);
    if (kind === 'tray') this.#trayHoverClosed = false;
    if (!hoverClose) this.#launcherGuard(kind)?.markClosed();
  }

  /** The press guard of a blur-dismissed launcher (terminal is persistent and has none). */
  #launcherGuard(kind: AnchoredPanelKind): LauncherPressGuard | undefined {
    if (kind === 'terminal') return undefined;
    let guard = this.#launcherGuards.get(kind);
    if (!guard) {
      guard = createLauncherPressGuard({
        // A hover preview is not "open" for a press: the click pins it.
        isOpen: () => this.isOpen(kind) && !(kind === 'tray' && this.trayMode === 'hover'),
        close: () => {
          if (kind === 'audio' || kind === 'command') void this.queueTransition(() => this.close(kind));
          else void this.close(kind);
        },
        now: () => performance.now()
      });
      this.#launcherGuards.set(kind, guard);
    }
    return guard;
  }

  /**
   * A press on the launcher of an open panel (or one that closed <300 ms ago) closes it on pointerdown and swallows
   * the pointer click that follows, so the blur dismissal cannot be undone by the click reopening the panel.
   */
  #handleLauncherPress(event: MouseEvent, target: Node | null) {
    this.#launcherClickCleanup?.();
    this.#launcherClickCleanup = undefined;
    const launcher = target instanceof Element ? target.closest('[aria-controls]') : null;
    const kind = launcher ? LAUNCHER_PANEL_KINDS[launcher.getAttribute('aria-controls') ?? ''] : undefined;
    const guard = kind ? this.#launcherGuard(kind) : undefined;
    if (!launcher || !guard) return;
    guard.pointerdown(event as PointerEvent);
    const swallow = (click: MouseEvent) => {
      if (!(click.target instanceof Node) || !launcher.contains(click.target)) return;
      cleanup();
      if (!guard.consumeClick(click)) return;
      click.stopImmediatePropagation();
      click.preventDefault();
    };
    // The swallow window runs from the release, so a long hold still swallows its click.
    const released = (up: PointerEvent) => guard.pointerup(up);
    const cleanup = () => {
      window.removeEventListener('click', swallow, true);
      window.removeEventListener('pointerup', released, true);
      window.removeEventListener('pointercancel', cleanup, true);
      if (this.#launcherClickCleanup === cleanup) this.#launcherClickCleanup = undefined;
    };
    window.addEventListener('click', swallow, true);
    window.addEventListener('pointerup', released, true);
    window.addEventListener('pointercancel', cleanup, true);
    this.#launcherClickCleanup = cleanup;
  }

  closedEvent(kind: AnchoredPanelKind): string {
    return PANELS[kind].closedEvent;
  }

  async close(kind: AnchoredPanelKind) {
    if (kind === 'command') ++this.#commandRevision;
    this.#setOpen(kind, false);
    await PANELS[kind].hide().catch((error) => {
      console.error(`Failed to hide ${PANELS[kind].label} panel`, error);
    });
  }

  /** Serialises Sound and Quick Commands transitions, which race each other on outside presses. */
  queueTransition(transition: () => Promise<void>): Promise<void> {
    this.#transitions = this.#transitions.then(async () => {
      if (!this.disposed) await transition();
    }).catch((error) => console.error('Could not change Sound or Quick Commands panel', error));
    return this.#transitions;
  }

  static #anchorRect(target: EventTarget | null) {
    return (target instanceof HTMLElement ? target : null)?.getBoundingClientRect();
  }

  async toggle(kind: AnchoredPanelKind, target: EventTarget | null) {
    if (kind === 'command') return this.toggleCommand(target);
    if (kind === 'audio') return this.queueTransition(() => this.#togglePlanned(kind, target));
    if (kind === 'terminal') this.clearTerminalCompletion();
    return this.#togglePlanned(kind, target);
  }

  async #togglePlanned(kind: Exclude<AnchoredPanelKind, 'command'>, target: EventTarget | null) {
    const rect = PanelsController.#anchorRect(target);
    if (kind === 'tray' && this.trayMode === 'hover') {
      // A click on a previewed panel keeps it: pin it and activate the already-visible window.
      await this.#pinTrayPreview(rect);
      return;
    }
    if (this.isOpen(kind)) {
      await this.close(kind);
      return;
    }
    if (!rect) return;
    const plan = TOGGLE_PLANS[kind];
    const closeSearchIfOpen = () => (this.#deps.isSearchOpen() ? this.#deps.closeSearch() : undefined);
    if (plan.searchFirst) await closeSearchIfOpen();
    await Promise.all(plan.closes.filter((other) => this.isOpen(other)).map((other) => this.close(other)));
    if (!plan.searchFirst) await closeSearchIfOpen();
    this.#setOpen(kind, true);
    await PANELS[kind].show({ anchorLeft: rect.left, anchorWidth: rect.width }).catch((error) => {
      this.#setOpen(kind, false);
      console.error(`Failed to show ${PANELS[kind].label} panel`, error);
      this.#hideAfterFailedShow(kind);
    });
  }

  /** Sibling hides skip closed panels, so a show that failed (or timed out) may still land late: hide it, best effort. */
  #hideAfterFailedShow(kind: AnchoredPanelKind) {
    void PANELS[kind].hide().catch((error) => {
      console.error(`Failed to hide ${PANELS[kind].label} panel`, error);
    });
  }

  async #pinTrayPreview(rect: DOMRect | undefined) {
    this.#clearTrayTimers();
    this.trayMode = 'pinned';
    if (!rect) return;
    await showTrayPanel({ anchorLeft: rect.left, anchorWidth: rect.width }).catch((error) => {
      this.#setOpen('tray', false);
      console.error('Failed to focus tray panel', error);
      this.#hideAfterFailedShow('tray');
    });
  }

  toggleCommand(target: EventTarget | null): Promise<void> {
    return this.queueTransition(async () => {
      if (this.commandOpen) {
        await this.close('command');
        return;
      }
      await this.openCommand(target);
    });
  }

  async openCommand(
    target: EventTarget | null,
    notificationId?: string,
    commandId?: string,
    focusInputs?: boolean,
    centerNotificationId?: string
  ) {
    // A flyout activation has parked a run in Rust: without a command button it still opens, anchored like a reveal.
    const anchor = centerNotificationId === undefined
      ? target
      : target ?? document.querySelector('.command-button') ?? this.#deps.refs.search;
    const rect = PanelsController.#anchorRect(anchor);
    if (!rect) return;
    const revision = ++this.#commandRevision;
    // Search asked for this command: keep it open until the panel shows, to report a refusal.
    if (commandId === undefined) await this.#deps.closeSearch();
    await Promise.all([
      this.close('audio'),
      this.close('tray'),
      this.close('terminal'),
      this.close('calendar')
    ]);
    if (this.disposed || revision !== this.#commandRevision) return;
    const wasOpen = this.commandOpen;
    this.commandOpen = true;
    let shown = true;
    await showCommandPanel({
      anchorLeft: rect.left,
      anchorWidth: rect.width,
      ...(notificationId === undefined ? {} : { notificationId }),
      ...(centerNotificationId === undefined ? {} : { centerNotificationId }),
      ...(commandId === undefined ? {} : { commandId }),
      // Only ever a literal `true`: absent means "reveal as before".
      ...(commandId !== undefined && focusInputs === true ? { focusInputs: true } : {})
    }).catch((error) => {
      shown = false;
      if (!this.disposed && revision === this.#commandRevision) this.commandOpen = wasOpen;
      console.error('Failed to show command panel', error);
      if (commandId !== undefined && !this.disposed) {
        this.#deps.reportSearchActionFailure(this.#deps.searchActionErrorMessage('Could not open Quick Commands', error));
      }
    });
    if (commandId !== undefined && shown && !this.disposed) await this.#deps.closeSearch();
  }

  /** Search asked to show a Quick Command: serialised with the other command transitions. */
  revealQuickCommand(commandId: string, options?: { focusInputs?: boolean }) {
    return this.queueTransition(() => this.openCommand(
      document.querySelector('.command-button') ?? this.#deps.refs.search,
      undefined,
      commandId,
      options?.focusInputs
    ));
  }

  async openSettings(target: EventTarget | null) {
    const rect = PanelsController.#anchorRect(target);
    if (!rect) return;
    await this.#deps.closeSearch();
    await showSettingsPanel({ anchorLeft: rect.left, anchorWidth: rect.width, toggle: true }).catch((error) => {
      console.error('Failed to show settings panel', error);
    });
  }

  handleSettingsPointerDown = (event: PointerEvent) => {
    if (event.button !== 0 || !event.isPrimary) return;
    event.preventDefault();
    event.stopPropagation();
    void this.openSettings(event.currentTarget);
  };

  handleSettingsClick = (event: MouseEvent) => {
    // Pointer activation already happened on press, even after a long hold or cancel.
    // Keyboard and assistive/programmatic clicks have detail 0; no sticky suppression.
    if (event.detail === 0) void this.openSettings(event.currentTarget);
  };

  /** Opens (or toggles) the Process Manager anchored under the bar button; Search closes first. */
  async openProcessManager(target: EventTarget | null) {
    const rect = PanelsController.#anchorRect(target);
    if (!rect) return;
    await this.#deps.closeSearch();
    await showProcessManager({ anchorLeft: rect.left, anchorWidth: rect.width, focusPid: null, toggle: true }).catch((error) => {
      console.error('Failed to open process manager', error);
    });
  }

  /** Hotkey/automation request: anchor to the bar button, falling back to the search field. */
  openProcessManagerFromRequest() {
    return this.openProcessManager(document.querySelector('.process-manager-button') ?? this.#deps.refs.search);
  }

  /**
   * Press activates like Settings (so a cancelled long press still toggles), but the control is also
   * draggable: the open waits a short moment and is dropped when a reorder drag starts first. A release
   * with no drag opens at once.
   */
  handleProcessManagerPointerDown = (event: PointerEvent, dragStarted: () => boolean) => {
    if (event.button !== 0 || !event.isPrimary) return;
    event.preventDefault();
    this.cancelProcessManagerPress();
    const target = event.currentTarget;
    if (this.processManagerOpen) {
      // The press already blurred the open manager and its blur dismissal is only 150ms away: close it now,
      // before a delayed toggle could land after that dismissal and reopen it. Closing is safe even if a
      // reorder drag follows.
      void this.openProcessManager(target);
      return;
    }
    this.#processPress = {
      dragStarted,
      target,
      timer: setTimeout(() => this.#firePress(), PROCESS_MANAGER_PRESS_DELAY_MS)
    };
  };

  handleProcessManagerPointerUp = () => this.#firePress();

  cancelProcessManagerPress() {
    if (!this.#processPress) return;
    clearTimeout(this.#processPress.timer);
    this.#processPress = undefined;
  }

  #firePress() {
    const press = this.#processPress;
    if (!press) return;
    this.cancelProcessManagerPress();
    if (this.disposed || press.dragStarted()) return;
    void this.openProcessManager(press.target);
  }

  handleProcessManagerClick = (event: MouseEvent) => {
    // Pointer activation already happened on press; keyboard and assistive clicks have detail 0.
    if (event.detail === 0) void this.openProcessManager(event.currentTarget);
  };

  async toggleStackBrowser(target: EventTarget | null) {
    if (this.stackBrowserOpen) {
      // Native toggle sends a close request to the mounted popup. Only its
      // guarded close emits stack-popup:closed and clears stackBrowserOpen.
      await toggleStackPopup().catch((error) => {
        console.error('Failed to request stack popup close', error);
      });
      return;
    }
    const button = target instanceof HTMLElement ? target : null;
    try {
      const isOpen = await toggleStackPopup();
      if (isOpen === null) {
        const firstPin = this.#deps.firstPinPath();
        if (firstPin && button) await this.openStackPath(firstPin, button);
        return;
      }
      this.stackBrowserOpen = isOpen;
      if (isOpen) {
        await this.#deps.closeSearch();
        await Promise.all([
          this.close('audio'),
          this.close('tray'),
          this.close('command'),
          this.close('terminal'),
          this.close('calendar')
        ]);
      }
    } catch (error) {
      this.stackBrowserOpen = false;
      console.error('Failed to toggle stack popup', error);
    }
  }

  toggleStackBrowserFromHotkey() {
    return this.toggleStackBrowser(document.querySelector('.stack-browser-button'));
  }

  async openStackPath(path: string, target: EventTarget | null) {
    const button = target as HTMLElement | null;
    const rect = button?.getBoundingClientRect() ?? this.#deps.refs.search?.getBoundingClientRect();
    if (!rect) return;
    await this.#deps.closeSearch();
    await showStackPopup({ anchorLeft: rect.left, anchorWidth: rect.width, folderPath: path }).then(() => {
      this.stackBrowserOpen = true;
    }).catch((error) => {
      this.stackBrowserOpen = false;
      console.error('Failed to show stack popup', error);
    });
  }

  clearTerminalCompletion() {
    this.terminalCompletionPending = false;
  }

  /** EVENTS.terminalPanelActivity from the terminal webview. */
  receiveTerminalActivity(payload: { active?: boolean; completed?: boolean } | undefined) {
    if (payload?.active === false) {
      if (payload.completed) {
        this.terminalCompletionPending = true;
        playTerminalCompletionSound();
      }
      return;
    }
    this.terminalCompletionPending = false;
  }

  /** Any press outside a panel's own control dismisses that panel (and the search panel). */
  handleWindowPointerDown = (event: MouseEvent) => {
    const refs = this.#deps.refs;
    const target = event.target instanceof Node ? event.target : null;
    // Snipping captures deliberately open shell surfaces; it must not dismiss them.
    if (target instanceof Element && target.closest('.snip-button')) return;
    this.#handleLauncherPress(event, target);
    const stackBrowserTarget = target instanceof Element && target.closest('.stack-browser-button');
    if (!this.#deps.isPinTarget(target) && !stackBrowserTarget && this.stackBrowserOpen) {
      void requestStackPopupClose().catch((error) => {
        console.error('Failed to request Stack popup close after top bar pointer press', error);
      });
    }
    const dismissCommand = !target || !refs.command?.contains(target);
    const dismissSound = !target || !refs.sound?.contains(target);
    void this.queueTransition(async () => {
      if (dismissCommand && this.commandOpen) await this.close('command');
      if (dismissSound && this.audioOpen) await this.close('audio');
    });
    if (this.terminalOpen && (!target || !refs.terminal?.contains(target))) void this.close('terminal');
    if (this.trayOpen && (!target || !refs.tray?.contains(target))) void this.close('tray');
    if (!this.#deps.isSearchOpen() || !refs.search) return;
    if (target && refs.search.contains(target)) return;
    void this.#deps.closeSearch();
  };

  /** Teardown: ask native to hide every panel this bar may have opened (calendar closes itself). */
  hideAllNative() {
    this.#clearTrayTimers();
    this.cancelProcessManagerPress();
    this.#launcherClickCleanup?.();
    for (const kind of ['audio', 'tray', 'terminal', 'command'] as const) {
      void PANELS[kind].hide().catch(() => undefined);
    }
  }
}

function playTerminalCompletionSound() {
  try {
    const AudioContextCtor = window.AudioContext ?? (window as Window & { webkitAudioContext?: typeof AudioContext }).webkitAudioContext;
    if (!AudioContextCtor) return;
    const context = new AudioContextCtor();
    const oscillator = context.createOscillator();
    const gain = context.createGain();
    oscillator.type = 'sine';
    oscillator.frequency.value = 880;
    gain.gain.setValueAtTime(0.0001, context.currentTime);
    gain.gain.exponentialRampToValueAtTime(0.08, context.currentTime + 0.01);
    gain.gain.exponentialRampToValueAtTime(0.0001, context.currentTime + 0.18);
    oscillator.connect(gain);
    gain.connect(context.destination);
    oscillator.start();
    oscillator.stop(context.currentTime + 0.2);
    window.setTimeout(() => void context.close().catch(() => undefined), 260);
  } catch (error) {
    console.warn('Failed to play terminal completion sound', error);
  }
}
