import { IPC_EVENTS } from '../../ipc/events.js';
import { listenHere, subscribeAll } from '../../ipc/subscriptions';
import {
  createCustomHotkeyId,
  customHotkeyDraftError,
  customHotkeyName,
  customHotkeysForSave,
  customHotkeyTargetKind,
  defaultCustomHotkeyTarget,
  isVoiceHotkey,
  listHotkeyActionTargets,
  MAX_CUSTOM_HOTKEYS,
  orderCustomHotkeys,
  reservedHotkeyMessage,
  VOICE_COMMAND_ACTION,
  type CustomHotkey,
  type HotkeyActionTargets,
  type HotkeyTargetKind
} from '../../lib/customHotkeys';
import { createLatest } from '../../lib/latest';
import {
  beginStandardHotkeyCapture,
  endStandardHotkeyCapture,
  getStandardHotkeyStatus,
  HOTKEY_ACTION_NAMES,
  hotkeyDraftError,
  isCanonicalHotkey,
  isStandardHotkeyAction,
  renewStandardHotkeyCapture,
  saveStandardHotkeys,
  type HotkeyCaptureEvent,
  type HotkeyCaptureLease,
  type HotkeyOwner,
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
  targets: typeof listHotkeyActionTargets;
};

const defaultApi: HotkeyApi = {
  getStatus: getStandardHotkeyStatus,
  save: saveStandardHotkeys,
  begin: beginStandardHotkeyCapture,
  renew: renewStandardHotkeyCapture,
  end: endStandardHotkeyCapture,
  targets: listHotkeyActionTargets
};

/** What the hotkey controller needs from the surrounding shell settings. */
export type HotkeySettingsHost = {
  settingsLoaded(): boolean;
  currentHotkeys(): StandardHotkeySettings;
  currentCustomHotkeys(): CustomHotkey[];
  replaceSettings(settings: ShellSettings): void;
};

/** What a capture fills in: a standard action, one custom row, or the voice command row (which may not exist yet). */
export type HotkeyCaptureTarget = HotkeyOwner | 'voiceCommand';

export const VOICE_CAPTURE = 'voiceCommand';
export const customCapture = (id: string): HotkeyOwner => `custom:${id}`;

const CAPTURE_RENEW_MS = 500;
const LISTED_TARGETS: readonly HotkeyTargetKind[] = ['quickCommand', 'theme', 'snap'];
const CUSTOM_OWNER = /^custom:[a-z0-9]+(?:-[a-z0-9]+)*$/;
// Rust reports every binding it could not register by its position, which is also the row number here.
const FAILED_ROW = /\(custom shortcut (\d+)\)/g;

function canonicalKey(event: KeyboardEvent): string | null {
  if (event.code === 'Space') return 'Space';
  if (event.code === 'Backquote') return 'Backquote';
  if (/^Key[A-Z]$/.test(event.code)) return event.code.slice(3);
  if (/^Digit[0-9]$/.test(event.code)) return event.code.slice(5);
  return null;
}

/**
 * Standard and custom hotkey draft, native capture lease lifecycle and save (one transaction).
 *
 * Safety contracts preserved from the original surface: a capture lease is always released
 * (including late acknowledgements) before Save, native capture events are accepted only for the
 * live lease and sequence, and persisted bindings are never presented as runtime-verified unless
 * the native status confirms them.
 */
export class HotkeyController {
  draft = $state<StandardHotkeySettings>(defaultStandardHotkeySettings());
  customDraft = $state.raw<CustomHotkey[]>([]);
  targets = $state.raw<HotkeyActionTargets | null>(null);
  targetsError = $state('');
  status = $state.raw<StandardHotkeyStatus | null>(null);
  error = $state('');
  notice = $state('');
  busy = $state(false);
  listenerReady = $state(false);
  captureAction = $state<HotkeyCaptureTarget | null>(null);
  capturePending = $state(false);

  readonly customRows = $derived(this.customDraft.filter((entry) => !isVoiceHotkey(entry)));
  readonly voiceHotkey = $derived(this.customDraft.find(isVoiceHotkey) ?? null);
  readonly needsTargets = $derived(this.customDraft.some((entry) => LISTED_TARGETS.includes(customHotkeyTargetKind(entry.action))));
  readonly atCustomLimit = $derived(this.customDraft.length >= MAX_CUSTOM_HOTKEYS);
  readonly #customIssue = $derived(customHotkeyDraftError(this.draft, this.customDraft));
  /** Conflicts are shown while editing; what is merely unfinished waits for Save. */
  readonly draftValidation = $derived(
    hotkeyDraftError(this.draft) || (this.#customIssue?.kind === 'conflict' ? this.#customIssue.message : '')
  );
  readonly inactiveHotkeys = $derived(
    this.status?.bindings.flatMap((binding) => {
      const { action } = binding;
      return !binding.active && binding.state !== 'capturePaused' && isStandardHotkeyAction(action) ? [{ ...binding, action }] : [];
    }) ?? []
  );
  readonly captureName = $derived.by(() => {
    const target = this.captureAction;
    if (!target) return '';
    if (target === VOICE_CAPTURE) return 'Voice command shortcut';
    if (isStandardHotkeyAction(target)) return `${HOTKEY_ACTION_NAMES[target]} shortcut`;
    return customHotkeyName(this.customDraft, target.slice('custom:'.length));
  });

  #failedRows = $state.raw<readonly number[]>([]);
  #unfinishedIds = $state.raw<readonly string[]>([]);
  #mounted = false;
  #captureRevision = 0;
  #lease: HotkeyCaptureLease | null = null;
  #deadline = 0;
  #renewTimer: ReturnType<typeof setTimeout> | undefined;
  #expiryTimer: ReturnType<typeof setTimeout> | undefined;
  #pendingEnd: Promise<void> | null = null;
  #statusReads = createLatest();
  #targetReads = createLatest();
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
      this.#targetReads.retire();
      void this.#retireCapture().catch(() => undefined);
      unsubscribe();
    };
  }

  /** Replace the draft with the persisted shortcuts (settings load, save, cancel). */
  setDraft(hotkeys: StandardHotkeySettings, customHotkeys: readonly CustomHotkey[]) {
    this.draft = { ...hotkeys };
    this.customDraft = orderCustomHotkeys(customHotkeys);
    this.refreshTargets();
  }

  /** Reread the choices, but only while a row needs them. */
  refreshTargets = () => {
    if (this.needsTargets) void this.loadTargets();
  };

  /** Quick Command, theme and snap choices. Stored targets stay editable without them. */
  loadTargets = async () => {
    const token = this.#targetReads.begin();
    try {
      const targets = await this.#api.targets();
      if (!this.#targetReads.isCurrent(token)) return;
      this.targets = targets;
      this.targetsError = '';
    } catch {
      if (this.#targetReads.isCurrent(token)) this.targetsError = 'Could not load Quick Commands, themes and window positions.';
    }
  };

  /** True when this row breaks a draft rule or its last registration failed. */
  isFlagged(id: string): boolean {
    if (this.#customIssue?.kind === 'conflict' && this.#customIssue.ids.includes(id)) return true;
    if (this.#unfinishedIds.includes(id)) return true;
    const index = this.customDraft.findIndex((entry) => entry.id === id);
    return this.#failedRows.includes(index + 1);
  }

  /** Why the saved chord of this row does not work right now, or ''. */
  inactiveReason(entry: CustomHotkey): string {
    const binding = this.status?.bindings.find((candidate) => candidate.action === customCapture(entry.id));
    if (!binding || binding.active || binding.state === 'capturePaused' || binding.binding !== entry.binding) return '';
    return binding.reason ?? 'Shortcut unavailable. Choose another shortcut and save.';
  }

  #setError(message: string) {
    this.error = message;
    this.#failedRows = [];
    this.#unfinishedIds = [];
  }

  #editCustom(entries: CustomHotkey[], notice: string) {
    this.customDraft = orderCustomHotkeys(entries);
    this.#setError('');
    this.notice = notice;
  }

  #patchCustom(id: string, patch: Partial<CustomHotkey>) {
    this.#editCustom(this.customDraft.map((entry) => entry.id === id ? { ...entry, ...patch } : entry), '');
  }

  addCustom = (): string | null => {
    if (this.busy || this.atCustomLimit) return null;
    this.stopCapture();
    const id = createCustomHotkeyId(this.customDraft);
    this.#editCustom([...this.customDraft, { id, binding: '', action: 'showSearch', target: null }], 'Custom shortcut added. Choose its action and shortcut, then save.');
    return id;
  };

  removeCustom = (id: string) => {
    if (this.busy) return;
    this.stopCapture();
    const name = customHotkeyName(this.customDraft, id);
    this.#editCustom(this.customDraft.filter((entry) => entry.id !== id), `Removed ${name}. Save shortcuts to apply.`);
  };

  setCustomAction = (id: string, action: CustomHotkey['action']) => {
    const current = this.customDraft.find((entry) => entry.id === id);
    if (!current || this.busy) return;
    const kind = customHotkeyTargetKind(action);
    const keepTarget = kind === customHotkeyTargetKind(current.action);
    this.#patchCustom(id, { action, target: keepTarget ? current.target : defaultCustomHotkeyTarget(kind) });
    if (!this.targets) this.refreshTargets();
  };

  setCustomTarget = (id: string, target: string) => {
    if (!this.busy) this.#patchCustom(id, { target });
  };

  clearVoice = () => {
    if (this.voiceHotkey) this.removeCustom(this.voiceHotkey.id);
  };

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

  startCapture = async (action: HotkeyCaptureTarget) => {
    if (!this.#host.settingsLoaded() || this.busy || !this.listenerReady) return;
    const retiring = this.#retireCapture();
    const revision = this.#captureRevision;
    try {
      await retiring;
      if (!this.#mounted || revision !== this.#captureRevision) return;
      this.captureAction = action;
      this.capturePending = true;
      this.#setError('');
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
    const target = this.captureAction;
    if (!target || !isCanonicalHotkey(binding)) return;
    if (isStandardHotkeyAction(target)) {
      this.draft = { ...this.draft, [target]: binding };
      this.#setError('');
    } else {
      const reserved = reservedHotkeyMessage(binding);
      // Still listening, like every other chord that cannot be used.
      if (reserved) { this.error = reserved; return; }
      this.#stageCustomBinding(target, binding);
    }
    this.notice = 'Shortcut staged. Save shortcuts to apply.';
    this.stopCapture();
  }

  #stageCustomBinding(target: Exclude<HotkeyCaptureTarget, StandardHotkeyAction>, binding: string) {
    if (target !== VOICE_CAPTURE) {
      this.#patchCustom(target.slice('custom:'.length), { binding });
    } else if (this.voiceHotkey) {
      this.#patchCustom(this.voiceHotkey.id, { binding });
    } else if (!this.atCustomLimit) {
      this.#editCustom([...this.customDraft, { id: createCustomHotkeyId(this.customDraft), binding, action: VOICE_COMMAND_ACTION, target: null }], '');
    }
  }

  #receiveNativeCapture(event: HotkeyCaptureEvent) {
    const lease = this.#lease;
    if (!this.#mounted || !lease || !this.captureAction || performance.now() >= this.#deadline
      || event?.leaseId !== lease.leaseId || event.revision !== lease.revision
      || !Number.isSafeInteger(event.sequence) || event.sequence <= lease.sequence
      || !(isStandardHotkeyAction(event.action) || CUSTOM_OWNER.test(event.action)) || !isCanonicalHotkey(event.binding)
      || !(lease.registeredBindings ?? []).includes(event.binding)) return;
    this.#lease = { ...lease, sequence: event.sequence };
    this.#stageBinding(event.binding);
  }

  save = async () => {
    if (!this.#host.settingsLoaded() || this.busy) return;
    if (this.draftValidation) { this.#setError(this.draftValidation); return; }
    if (this.#customIssue) {
      this.#setError(this.#customIssue.message);
      this.#unfinishedIds = this.#customIssue.ids;
      return;
    }
    this.busy = true;
    this.#setError('');
    this.notice = '';
    try {
      await this.#retireCapture();
      // Beginning/retiring capture changes native status revisions even though
      // configured chords stay unchanged. Save against the post-retirement truth.
      await this.refreshStatus();
      if (!this.#mounted) return;
      const status = this.status;
      if (!status) throw new Error('Active shortcut status unavailable. Try again.');
      const result = await this.#api.save({ ...this.draft }, customHotkeysForSave(this.customDraft), status.revision);
      if (!this.#mounted) return;
      this.#host.replaceSettings(result.settings);
      this.setDraft(result.settings.hotkeys, result.settings.customHotkeys ?? []);
      // Persistence succeeded even if native observation did not. Retire older
      // reads and never present cached registrations as verification of this Save.
      this.#statusReads.retire();
      this.#setError('');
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
      if (!this.#mounted) return;
      this.#setError(this.status ? saveError : `${saveError} Active shortcut status unavailable.`);
      this.#failedRows = Array.from(saveError.matchAll(FAILED_ROW), ([, row]) => Number(row));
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
    this.setDraft(defaultStandardHotkeySettings(), []);
    this.#setError('');
    this.notice = 'Defaults staged. Save shortcuts to apply.';
  };

  cancel = () => {
    this.stopCapture();
    this.setDraft(this.#host.currentHotkeys(), this.#host.currentCustomHotkeys());
    this.#setError('');
    this.notice = 'Shortcut changes cancelled.';
  };
}
