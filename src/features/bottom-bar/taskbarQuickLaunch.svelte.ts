import { EVENTS } from '../../ipc/events.js';
import { prewarmPanel } from '../../lib/prewarmPanel';
import { hideQuickLaunchPanel, showQuickLaunchPanel } from '../../lib/quickLaunchPanel';
import type { PinnedTaskbarLauncher } from '../../lib/taskbarLaunchers';
import type { TaskStripController } from './taskStrip.svelte';

export const QUICK_LAUNCH_CLOSED_EVENT = EVENTS.quickLaunchPanelClosed;
const QUICK_LAUNCH_ERROR_MS = 6_000;

export type QuickLaunchDeps = {
  strip: TaskStripController;
  launchers(): PinnedTaskbarLauncher[];
};

function isClosedPayload(payload: unknown): payload is { nonce: string } {
  return !!payload && typeof payload === 'object' && typeof (payload as { nonce?: unknown }).nonce === 'string';
}

/** Quick Launch button: opens the native launcher list for this session and reports failures briefly. */
export class QuickLaunchController {
  panelOpen = $state(false);
  error = $state('');
  #sessionNonce: string | null = null;
  #openInFlight = false;
  #suppressNextClick = false;
  #errorTimer: ReturnType<typeof setTimeout> | null = null;
  readonly #deps: QuickLaunchDeps;

  constructor(deps: QuickLaunchDeps) {
    this.#deps = deps;
  }

  dispose() {
    if (this.#errorTimer !== null) clearTimeout(this.#errorTimer);
  }

  #showError(message: string, error?: unknown) {
    if (error !== undefined) console.error(message, error);
    if (this.#errorTimer !== null) clearTimeout(this.#errorTimer);
    this.error = message;
    this.#errorTimer = message ? setTimeout(() => this.#showError(''), QUICK_LAUNCH_ERROR_MS) : null;
  }

  close = async () => {
    try {
      await hideQuickLaunchPanel();
    } catch (error) {
      this.#showError('Quick Launch could not close', error);
    }
  };

  async #open() {
    if (this.#openInFlight) return;
    this.#showError('');
    if (this.panelOpen) {
      await this.close();
      return;
    }
    this.#openInFlight = true;
    const nonce = crypto.randomUUID();
    const rect = this.#deps.strip.launcherStrip?.querySelector<HTMLButtonElement>('.quick-launch-button')?.getBoundingClientRect();
    const rows = [...this.#deps.launchers()].sort((left, right) => left.name.localeCompare(right.name));
    this.#sessionNonce = nonce;
    this.panelOpen = true;
    try {
      await showQuickLaunchPanel({ anchorLeft: rect?.left ?? 0, anchorWidth: rect?.width ?? 0, nonce, rows });
    } catch (error) {
      if (this.#sessionNonce === nonce) {
        this.#sessionNonce = null;
        this.panelOpen = false;
      }
      this.#showError('Quick Launch could not open', error);
    } finally {
      this.#openInFlight = false;
    }
  }

  /** Hover or focus on the button: build the hidden panel window ahead of the click, unless it is open. */
  prewarm = () => {
    if (!this.panelOpen) prewarmPanel('quickLaunch');
  };

  handlePointerDown = (event: PointerEvent) => {
    if (event.button !== 0 || !this.panelOpen) return;
    event.preventDefault();
    event.stopPropagation();
    this.#suppressNextClick = true;
    void this.close();
  };

  handleClick = () => {
    if (this.#suppressNextClick) {
      this.#suppressNextClick = false;
      return;
    }
    void this.#open();
  };

  /** Native EVENTS.quickLaunchPanelClosed: only the session this bar opened may clear the state. */
  handleNativeClosed = (payload: unknown) => {
    if (!isClosedPayload(payload) || payload.nonce !== this.#sessionNonce) return;
    this.#sessionNonce = null;
    this.panelOpen = false;
  };
}
