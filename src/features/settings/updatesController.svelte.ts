import { tick, untrack } from 'svelte';
import { commands } from '../../ipc/bindings.js';
import type { ErrorCode, UpdaterStatus } from '../../ipc/bindings.js';
import { IpcError } from '../../ipc/invoke.js';
import { createLatest } from '../../lib/latest';
import { stateFeed } from '../../lib/stateFeed.svelte';
import type { ExitThemeHost } from './powerExitControllers.svelte';

const ERROR_TITLES: Record<ErrorCode, string> = {
  network: 'The update server was not reached',
  'verification-failed': 'The download was discarded',
  'size-mismatch': 'The download was discarded',
  'invalid-version': 'The update was refused',
  'downgrade-refused': 'The update was refused',
  'prerelease-refused': 'The update was refused',
  'insecure-download-url': 'The update was refused',
  'too-large': 'The update was refused',
  'install-incomplete': 'The last update was not installed',
  failed: 'The update failed'
};

/** Binary megabytes; updates are capped at 256 MB, so larger units never occur. */
export function formatMegabytes(bytes: number): string {
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

function isStatus(value: unknown): value is UpdaterStatus {
  return typeof (value as UpdaterStatus | null | undefined)?.state === 'string';
}

/** Native refusals carry fixed text; anything unclassified may hold URLs or paths and is never shown. */
function refusalText(error: unknown, fallback: string): string {
  return error instanceof IpcError && error.code !== 'internal' ? error.message : fallback;
}

/**
 * The native updater as Settings shows it. Rust owns every decision; this mirrors its status (the `updater` state
 * feed, whose first frame is the current status), keeps one request in flight, and confirms the exact version before
 * an install. A command's reply is never state: the status follows the feed, which Rust notifies inside the same
 * lock that changed the machine, so a late `readyToInstall` cannot follow a cancel.
 */
export class UpdatesController {
  status = $state.raw<UpdaterStatus | null>(null);
  readonly #feed = stateFeed('updater');
  #malformed = $state(false);
  /** The feed cannot deliver (or sent something that is no status): the real state is unknown until a frame arrives. */
  readonly readFailed = $derived(
    this.#malformed
      || this.#feed.status === 'error'
      || this.#feed.status === 'closed'
      || (this.#feed.error !== null && this.#feed.value === undefined)
  );
  retrying = $state(false);
  /** The running version (every status but `checking` carries it; it cannot change while JasonShell runs). */
  currentVersion = $state('');
  error = $state('');
  cancelling = $state(false);
  installRequested = $state(false);
  confirmingVersion = $state<string | null>(null);
  origin = $state.raw<HTMLElement | null>(null);

  /** What may be shown as fact; an unreadable status shows nothing stale or assumed. */
  readonly shown = $derived(this.readFailed ? null : this.status);
  readonly phase = $derived(this.readFailed ? 'unreadable' : (this.status?.state ?? 'reading'));
  /** Settings must stay open while JasonShell is closing for an install. */
  readonly closing = $derived(this.installRequested || this.status?.state === 'installing');
  readonly title = $derived.by(() => {
    const status = this.shown;
    switch (status?.state) {
      case undefined:
        return this.readFailed ? 'Could not read the update status' : 'Reading update status…';
      case 'disabled':
        return status.reason === 'not-configured' || status.reason === 'missing-endpoint'
          ? 'This build has no update source'
          : 'Updates are turned off in this build';
      case 'idle':
        return 'JasonShell checks for updates only when you ask';
      case 'checking':
        return 'Checking for updates…';
      case 'upToDate':
        return 'JasonShell is up to date';
      case 'available':
        return `Version ${status.version} is available`;
      case 'downloading':
        return `Downloading version ${status.version}…`;
      case 'readyToInstall':
        return `Version ${status.version} is ready to install`;
      case 'installing':
        return `Closing JasonShell to install version ${status.version}…`;
      case 'error':
        return ERROR_TITLES[status.code] ?? ERROR_TITLES.failed;
    }
  });

  #mounted = false;
  /** Frames applied so far: a refused command restores its pre-request status only if none arrived meanwhile. */
  #events = 0;
  /** True while this controller holds the theme editor's selection prompt back. */
  #themeDeferred = false;
  readonly #requests = createLatest();
  readonly #theme: () => ExitThemeHost | undefined;

  constructor(theme: () => ExitThemeHost | undefined = () => undefined) {
    this.#theme = theme;
  }

  /** Follow the status feed (its first frame is the current status); returns the disposer. Never checks by itself. */
  mount(): () => void {
    this.#mounted = true;
    const stop = this.#feed.onSnapshot((payload) => {
      if (!this.#mounted) return;
      if (!isStatus(payload)) {
        this.#malformed = true;
        this.cancelInstall();
        return;
      }
      this.#malformed = false;
      this.#events += 1;
      // A refusal describes the state it was made in.
      if (payload.state !== this.status?.state) this.error = '';
      this.#apply(payload);
    });
    const release = this.#feed.start();
    // The status is unknown while the feed cannot deliver: an open install confirmation is withdrawn, so an
    // install can never be confirmed on a status nobody can vouch for.
    const stopWatching = $effect.root(() => {
      $effect(() => {
        if (this.readFailed) untrack(() => this.cancelInstall());
      });
    });
    return () => {
      stopWatching();
      this.#mounted = false;
      this.#requests.retire();
      stop();
      release();
    };
  }

  /** Subscribes afresh: the first frame is Rust's current status (recovers a feed that ended in an error). */
  refresh = async () => {
    if (!this.#mounted) return;
    try {
      await this.#feed.refresh();
    } catch (error) {
      if (this.#mounted) console.error('Failed to read the update status', error);
    }
  };

  retry = async () => {
    if (this.retrying) return;
    this.retrying = true;
    await this.refresh();
    this.retrying = false;
  };

  check = () => {
    const state = this.status?.state;
    if (this.cancelling || (state !== 'idle' && state !== 'upToDate' && state !== 'available' && state !== 'error')) return;
    void this.#run(() => commands.checkForUpdate(), 'Could not check for updates.', { state: 'checking' });
  };

  download = () => {
    const status = this.status;
    if (this.cancelling || status?.state !== 'available') return;
    const { version, sizeBytes } = status;
    void this.#run(() => commands.downloadUpdate(version), 'Could not download the update.', {
      state: 'downloading',
      currentVersion: status.currentVersion,
      version,
      downloadedBytes: 0,
      totalBytes: sizeBytes
    });
  };

  /** Stop a check or download, or drop a finished download. */
  cancel = async () => {
    const state = this.status?.state;
    if (this.cancelling || this.installRequested) return;
    if (state !== 'checking' && state !== 'downloading' && state !== 'readyToInstall') return;
    this.cancelling = true;
    await this.#run(() => commands.cancelUpdate(), 'Could not cancel the update.');
    this.cancelling = false;
  };

  openInstall = (event: MouseEvent) => {
    const status = this.status;
    if (status?.state !== 'readyToInstall' || this.cancelling || this.installRequested || this.confirmingVersion !== null) return;
    const theme = this.#theme();
    // A cancel that is still restoring focus keeps its hold; reopening reuses it.
    if (theme && !this.#themeDeferred && !theme.deferSelectionPrompt()) {
      this.error = 'Answer the open theme prompt first, then install the update.';
      return;
    }
    this.#themeDeferred = Boolean(theme);
    this.origin = event.currentTarget instanceof HTMLElement ? event.currentTarget : null;
    this.error = '';
    this.confirmingVersion = status.version;
  };

  cancelInstall = () => {
    if (this.confirmingVersion === null) return;
    this.confirmingVersion = null;
    void this.#resumeTheme();
  };

  confirmInstall = async () => {
    const version = this.confirmingVersion;
    if (version === null || this.installRequested) return;
    this.installRequested = true;
    this.confirmingVersion = null;
    await this.#run(() => commands.installUpdate(version), 'Could not start the update. JasonShell is still running.');
    this.installRequested = false;
    await this.#resumeTheme();
  };

  async #resumeTheme() {
    await tick();
    if (!this.#themeDeferred || !this.#mounted || this.confirmingVersion !== null || this.closing) return;
    this.#themeDeferred = false;
    this.#theme()?.resumeSelectionPrompt();
  }

  #apply(status: UpdaterStatus) {
    this.status = status;
    if ('currentVersion' in status) this.currentVersion = status.currentVersion;
    // A download can expire or be dropped while its confirmation is open; that version is no longer confirmable.
    if (this.confirmingVersion !== null && !(status.state === 'readyToInstall' && status.version === this.confirmingVersion)) {
      this.cancelInstall();
    }
    // An accepted install can still fall back to another state; theme prompts must not stay held then.
    if (this.#themeDeferred) void this.#resumeTheme();
  }

  async #run(send: () => Promise<UpdaterStatus>, failure: string, starting?: UpdaterStatus) {
    const request = this.#requests.begin();
    const previous = this.status;
    const events = this.#events;
    this.error = '';
    // The assumed start shows at once; Rust's own frame (notified at the same step) replaces it.
    if (starting) this.status = starting;
    try {
      await send();
      return;
    } catch (error) {
      if (!this.#mounted) return;
      if (this.#requests.isCurrent(request)) {
        console.error(failure, error);
        this.error = refusalText(error, failure);
        // Nothing changed in Rust, so no frame will correct the assumed start: undo it unless a frame arrived.
        if (starting && this.status === starting && events === this.#events) this.status = previous;
      }
    }
    // Refused: only a fresh subscription is known to be current.
    await this.refresh();
  }
}
