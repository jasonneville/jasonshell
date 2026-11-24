import { IPC_EVENTS } from '../../ipc/events.js';
import { listenHere, subscribeAll } from '../../ipc/subscriptions';
import { createLatest } from '../../lib/latest';
import {
  beginStandardHotkeyCapture,
  endStandardHotkeyCapture,
  getStandardHotkeyStatus,
  HOTKEY_ACTIONS,
  hotkeyDraftError,
  isCanonicalHotkey,
  renewStandardHotkeyCapture,
  saveStandardHotkeys,
  type HotkeyCaptureEvent,
  type HotkeyCaptureLease,
  type StandardHotkeyStatus
} from '../../lib/standardHotkeys';
import {
  defaultStandardHotkeySettings,
  type ShellSettings,
  type StandardHotkeyAction,
  type StandardHotkeySettings
} from '../../lib/settings';

export type HotkeyApi = {
  getStatus: typeof getStandardHotkeyStatus;
  save: typeof saveStandardHotkeys;
  begin: typeof beginStandardHotkeyCapture;
  renew: typeof renewStandardHotkeyCapture;
  end: typeof endStandardHotkeyCapture;
};

const defaultApi: HotkeyApi = {
  getStatus: getStandardHotkeyStatus,
  save: saveStandardHotkeys,
  begin: beginStandardHotkeyCapture,
  renew: renewStandardHotkeyCapture,
  end: endStandardHotkeyCapture
};

/** What the hotkey controller needs from the surrounding shell settings. */
export type HotkeySettingsHost = {
  settingsLoaded(): boolean;
  currentHotkeys(): StandardHotkeySettings;
  replaceSettings(settings: ShellSettings): void;
};

const CAPTURE_RENEW_MS = 500;

function canonicalKey(event: KeyboardEvent): string | null {
  if (event.code === 'Space') return 'Space';
  if (event.code === 'Backquote') return 'Backquote';
  if (/^Key[A-Z]$/.test(event.code)) return event.code.slice(3);
  if (/^Digit[0-9]$/.test(event.code)) return event.code.slice(5);
  return null;
}

/**
 * Standard hotkey draft, native capture lease lifecycle and save.
 *
 * Safety contracts preserved from the original surface: a capture lease is always released
 * (including late acknowledgements) before Save, native capture events are accepted only for the
 * live lease and sequence, and persisted bindings are never presented as runtime-verified unless
 * the native status confirms them.
 */
export class HotkeyController {
  draft = $state<StandardHotkeySettings>(defaultStandardHotkeySettings());
  status = $state.raw<StandardHotkeyStatus | null>(null);
  error = $state('');
  notice = $state('');
  busy = $state(false);
  listenerReady = $state(false);
  captureAction = $state<StandardHotkeyAction | null>(null);
  capturePending = $state(false);

  readonly draftValidation = $derived(hotkeyDraftError(this.draft));
  readonly inactiveHotkeys = $derived(
    this.status?.bindings.filter((binding) => !binding.active && binding.state !== 'capturePaused') ?? []
  );

  #mounted = false;
  #captureRevision = 0;
  #lease: HotkeyCaptureLease | null = null;
  #deadline = 0;
  #renewTimer: ReturnType<typeof setTimeout> | undefined;
  #expiryTimer: ReturnType<typeof setTimeout> | undefined;
  #pendingEnd: Promise<void> | null = null;
  #statusReads = createLatest();
  readonly #api: HotkeyApi;
  readonly #host: HotkeySettingsHost;

  constructor(host: HotkeySettingsHost, api: Partial<HotkeyApi> = {}) {
    this.#host = host;
    this.#api = { ...defaultApi, ...api };
  }

  /** Register the native capture listener and read status; returns the disposer. */
  mount(): () => void {
    this.#mounted = true;
    const unsubscribe = subscribeAll([
      async () => {
        const unlisten = await listenHere<HotkeyCaptureEvent>(IPC_EVENTS.standardHotkeyCapture, (event) => this.#receiveNativeCapture(event.payload));
        if (this.#mounted) this.listenerReady = true;
        return unlisten;
      }
    ], () => {
      if (this.#mounted) this.error = 'Shortcut capture unavailable. Reopen Settings to try again.';
    });
    void this.refreshStatus();
    return () => {
      this.#mounted = false;
      this.#statusReads.retire();
      void this.#retireCapture().catch(() => undefined);
      unsubscribe();
    };
  }

  /** Replace the draft with the persisted chords (settings load, save, cancel). */
  setDraft(hotkeys: StandardHotkeySettings) {
    this.draft = { ...hotkeys };
  }

  #acceptStatus(status: StandardHotkeyStatus) {
    if (this.#mounted && (!this.status || status.revision >= this.status.revision)) this.status = status;
  }

  async refreshStatus() {
    const token = this.#statusReads.begin();
    try {
      const status = await this.#api.getStatus();
      if (this.#statusReads.isCurrent(token)) this.#acceptStatus(status);
    } catch {
      if (this.#mounted && this.#statusReads.isCurrent(token)) {
        this.status = null;
        this.error = 'Could not check active shortcuts. Reopen Settings to try again.';
      }
    }
  }

  async #retireCapture() {
    ++this.#captureRevision;
    this.captureAction = null;
    this.capturePending = false;
    clearTimeout(this.#renewTimer);
    clearTimeout(this.#expiryTimer);
    const lease = this.#lease;
    this.#lease = null;
    this.#deadline = 0;
    if (lease) await this.#releaseLease(lease);
    await this.#waitForEnds();
  }

  async #releaseLease(lease: HotkeyCaptureLease) {
    // Late begin acknowledgements own a lease too. Track their release alongside
    // normal retirement so Save cannot race a native registration/status change.
    const ending = (this.#pendingEnd ?? Promise.resolve()).catch(() => undefined)
      .then(() => this.#api.end(lease));
    this.#pendingEnd = ending;
    try {
      await ending;
    } finally {
      if (this.#pendingEnd === ending) this.#pendingEnd = null;
    }
  }

  async #waitForEnds() {
    // A stale ACK may enqueue another release while the current one completes.
    while (this.#pendingEnd) await this.#pendingEnd;
  }

  stopCapture = () => {
    void this.#retireCapture().catch(() => {
      if (this.#mounted) this.error = 'Could not end shortcut capture. Shortcuts resume when the capture lease expires.';
    });
  };

  #scheduleLease(lease: HotkeyCaptureLease) {
    clearTimeout(this.#expiryTimer);
    this.#deadline = performance.now() + lease.expiresInMs;
    this.#expiryTimer = setTimeout(() => {
      if (this.#lease !== lease) return;
      this.stopCapture();
      this.error = 'Shortcut capture expired. Click the shortcut to try again.';
    }, lease.expiresInMs);
    this.#renewTimer = setTimeout(() => void this.#renew(lease), CAPTURE_RENEW_MS);
  }

  async #renew(lease: HotkeyCaptureLease) {
    try {
      const renewed = await this.#api.renew(lease);
      if (!this.#mounted || this.#lease !== lease) return;
      if (performance.now() >= this.#deadline || renewed.leaseId !== lease.leaseId || renewed.revision !== lease.revision || renewed.sequence < lease.sequence) throw new Error('Capture expired');
      this.#lease = renewed;
      this.#scheduleLease(renewed);
    } catch {
      if (this.#lease !== lease) return;
      this.stopCapture();
      this.error = 'Shortcut capture stopped. Click the shortcut to try again.';
    }
  }

  startCapture = async (action: StandardHotkeyAction) => {
    if (!this.#host.settingsLoaded() || this.busy || !this.listenerReady) return;
    const retiring = this.#retireCapture();
    const revision = this.#captureRevision;
    try {
      await retiring;
      if (!this.#mounted || revision !== this.#captureRevision) return;
      this.captureAction = action;
      this.capturePending = true;
      this.error = '';
      this.notice = '';
      const lease = await this.#api.begin(revision);
      if (!this.#mounted || revision !== this.#captureRevision || this.captureAction !== action) {
        await this.#releaseLease(lease);
        return;
      }
      if (lease.revision !== revision || !lease.leaseId || !Number.isSafeInteger(lease.sequence)
        || !Array.isArray(lease.registeredBindings) || !lease.registeredBindings.every(isCanonicalHotkey)
        || !Number.isFinite(lease.expiresInMs) || lease.expiresInMs <= 0) {
        await this.#releaseLease(lease);
        throw new Error('Invalid capture acknowledgement');
      }
      this.#lease = lease;
      this.capturePending = false;
      this.#scheduleLease(lease);
    } catch {
      if (!this.#mounted || revision !== this.#captureRevision) return;
      this.stopCapture();
      this.error = 'Could not start shortcut capture. Click the shortcut to try again.';
    }
  };

  #stageBinding(binding: string) {
    if (!this.captureAction || !isCanonicalHotkey(binding)) return;
    this.draft = { ...this.draft, [this.captureAction]: binding };
    this.error = '';
    this.notice = 'Shortcut staged. Save shortcuts to apply.';
    this.stopCapture();
  }

  #receiveNativeCapture(event: HotkeyCaptureEvent) {
    const lease = this.#lease;
    if (!this.#mounted || !lease || !this.captureAction || performance.now() >= this.#deadline
      || event?.leaseId !== lease.leaseId || event.revision !== lease.revision
      || !Number.isSafeInteger(event.sequence) || event.sequence <= lease.sequence
      || !HOTKEY_ACTIONS.includes(event.action) || !isCanonicalHotkey(event.binding)
      || !(lease.registeredBindings ?? []).includes(event.binding)) return;
    this.#lease = { ...lease, sequence: event.sequence };
    this.#stageBinding(event.binding);
  }

  save = async () => {
    if (!this.#host.settingsLoaded() || this.busy) return;
    if (this.draftValidation) { this.error = this.draftValidation; return; }
    this.busy = true;
    this.error = '';
    this.notice = '';
    try {
      await this.#retireCapture();
      // Beginning/retiring capture changes native status revisions even though
      // configured chords stay unchanged. Save against the post-retirement truth.
      await this.refreshStatus();
      if (!this.#mounted) return;
      const status = this.status;
      if (!status) throw new Error('Active shortcut status unavailable. Try again.');
      const result = await this.#api.save({ ...this.draft }, status.revision);
      if (!this.#mounted) return;
      this.#host.replaceSettings(result.settings);
      this.draft = { ...result.settings.hotkeys };
      // Persistence succeeded even if native observation did not. Retire older
      // reads and never present cached registrations as verification of this Save.
      this.#statusReads.retire();
      this.error = '';
      if (result.status && result.status.revision >= status.revision) {
        this.#acceptStatus(result.status);
        this.notice = 'Shortcuts saved.';
      } else {
        this.status = null;
        this.notice = result.statusError ?? 'Shortcuts saved; runtime status unavailable. Refresh shortcut status.';
      }
    } catch (error) {
      if (!this.#mounted) return;
      const saveError = typeof error === 'string' ? error : error instanceof Error ? error.message : 'Shortcuts could not be saved.';
      await this.refreshStatus();
      if (this.#mounted) this.error = this.status ? saveError : `${saveError} Active shortcut status unavailable.`;
    } finally {
      this.busy = false;
    }
  };

  captureBinding = (event: KeyboardEvent) => {
    if (!this.captureAction) return;
    if (event.key === 'Tab') { this.stopCapture(); return; }
    event.preventDefault();
    event.stopImmediatePropagation();
    if (event.key === 'Escape') { this.stopCapture(); return; }
    const lease = this.#lease;
    if (!lease || this.capturePending || performance.now() >= this.#deadline || event.repeat) return;
    if (['Control', 'Alt', 'Shift', 'Meta'].includes(event.key)) return;

    const key = canonicalKey(event);
    if (event.metaKey) {
      this.error = 'Windows key shortcuts are not supported. Use Ctrl or Alt.';
      return;
    }
    if (event.ctrlKey && event.altKey) {
      this.error = 'Ctrl+Alt shortcuts conflict with AltGr. Use Ctrl or Alt.';
      return;
    }
    if (event.shiftKey || (!event.ctrlKey && !event.altKey)) {
      this.error = 'Invalid shortcut. Use Ctrl or Alt with a letter, number, Space, or Backquote.';
      return;
    }
    if (!key) {
      this.error = 'Invalid shortcut key. Use a letter, number, Space, or Backquote.';
      return;
    }

    const binding = `${event.ctrlKey ? 'Ctrl' : 'Alt'}+${key}`;
    // Registered chords are authoritative only through the targeted native event.
    if ((lease.registeredBindings ?? []).includes(binding)) return;
    this.#stageBinding(binding);
  };

  reset = () => {
    this.stopCapture();
    this.draft = defaultStandardHotkeySettings();
    this.error = '';
    this.notice = 'Defaults staged. Save shortcuts to apply.';
  };

  cancel = () => {
    this.stopCapture();
    this.draft = { ...this.#host.currentHotkeys() };
    this.error = '';
    this.notice = 'Shortcut changes cancelled.';
  };
}
