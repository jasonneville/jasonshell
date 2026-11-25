import { listenHere, subscribeAll } from '../../ipc/subscriptions';
import {
  BACKDROP_CHANGED_EVENT,
  getBackdropStatus,
  SURFACE_SHOWN_EVENT,
  type BackdropEffect,
  type BackdropReason,
  type BackdropStatus
} from '../../ipc/surfaceVisuals';
import { backdropAlphaFor } from '../../lib/backdropTint';
import { createLatest } from '../../lib/latest';
import { addShellPreferencesChangeListener, type ShellBackdropPreference, type ShellPreferences } from '../../lib/shellPreferences';
import { getPresetThemePalette } from '../../lib/themePalette';
import { getSavedThemeState, subscribeShellThemes } from '../../lib/themes';

export const BACKDROP_OPTIONS: readonly { value: ShellBackdropPreference; label: string }[] = [
  { value: 'auto', label: 'Auto' },
  { value: 'on', label: 'On (experimental on Windows 10)' },
  { value: 'off', label: 'Off' }
];

export function isBackdropPreference(value: string): value is ShellBackdropPreference {
  return BACKDROP_OPTIONS.some((option) => option.value === value);
}

const ACTIVE_TEXT: Record<Exclude<BackdropEffect, 'opaque'>, string> = {
  acrylic: 'Acrylic is on.',
  mica: 'Mica is on.',
  blurFallback: 'Experimental blur is on.'
};

const OPAQUE_TEXT: Record<BackdropReason, string> = {
  userOff: 'Off. Panels are opaque.',
  osUnsupported: 'Auto needs Windows 11 22H2 or later. Choose On to try the experimental blur.',
  transparencyOff: 'Panels are opaque because Windows transparency effects are off.',
  highContrast: 'Panels are opaque because high contrast is on.',
  batterySaver: 'Panels are opaque while battery saver is on.',
  remoteSession: 'Panels are opaque during a remote session.',
  effectFailed: 'Windows could not apply the backdrop. Panels are opaque.'
};

const REDUCED_TEXT = 'Panels are opaque because Reduce transparency is on.';
const THEME_TEXT = 'Panels are opaque because this theme needs a solid surface to stay readable.';
/** Settings is never rebuilt while it holds state; flyouts are, on their next open. */
const RESTART_TEXT = 'Takes effect here after JasonShell restarts. This window stays opaque until then; other panels may change sooner.';

/** Native re-decides a moment after a save (a 150 ms quiet period), so its answer is read after that. */
const PREFERENCE_SETTLE_MS = 400;

function selectedPalette(): Readonly<Record<string, string>> {
  const { selectedId, customThemes } = getSavedThemeState();
  return customThemes.find((theme) => theme.id === selectedId)?.palette ?? getPresetThemePalette(selectedId);
}

function isStatus(value: unknown): value is BackdropStatus {
  const status = value as Partial<BackdropStatus> | null;
  if (!status || typeof status !== 'object' || typeof status.active !== 'string') return false;
  return status.active === 'opaque' || Object.hasOwn(ACTIVE_TEXT, status.active);
}

/** What the panel backdrop really is right now: native's effect, then what this theme paints over it. */
export class BackdropController {
  /** Empty until the first answer, so the status line appears once with real text. */
  readonly message: string = $derived.by(() => this.#describe());

  #status = $state.raw<BackdropStatus | null>(null);
  #failed = $state(false);
  #themeHolds = $state(true);
  #latest = createLatest();
  #settle: ReturnType<typeof setTimeout> | undefined;
  readonly #preferences: () => ShellPreferences;

  constructor(preferences: () => ShellPreferences) {
    this.#preferences = preferences;
  }

  mount(): () => void {
    const stopThemes = subscribeShellThemes(() => { this.#themeHolds = backdropAlphaFor(selectedPalette()) !== null; });
    const stopPreferences = addShellPreferencesChangeListener(() => this.#refreshSettled());
    // The event reports an effect that came or went. A window that stays opaque gets none when only
    // the reason changes, so the status is also read after a save and whenever Settings is returned to.
    const refresh = () => void this.#refresh();
    const unsubscribe = subscribeAll([
      () => listenHere(BACKDROP_CHANGED_EVENT, refresh),
      () => listenHere(SURFACE_SHOWN_EVENT, refresh)
    ]);
    window.addEventListener('focus', refresh);
    refresh();
    return () => {
      this.#latest.retire();
      clearTimeout(this.#settle);
      window.removeEventListener('focus', refresh);
      stopPreferences();
      stopThemes();
      unsubscribe();
    };
  }

  #refreshSettled() {
    clearTimeout(this.#settle);
    this.#settle = setTimeout(() => void this.#refresh(), PREFERENCE_SETTLE_MS);
  }

  async #refresh() {
    const mine = this.#latest.begin();
    try {
      const status: unknown = await getBackdropStatus();
      if (!this.#latest.isCurrent(mine)) return;
      this.#status = isStatus(status) ? status : null;
      this.#failed = this.#status === null;
    } catch {
      if (!this.#latest.isCurrent(mine)) return;
      this.#status = null;
      this.#failed = true;
    }
  }

  #describe(): string {
    if (this.#failed) return 'Panel backdrop status is not available.';
    if (!this.#status) return '';
    const { backdrop, reducedTransparency } = this.#preferences();
    const { active, reason, appliesAfterRestart } = this.#status;
    if (active === 'opaque') {
      if (backdrop === 'off') return OPAQUE_TEXT.userOff;
      if (reason === 'userOff') return 'Off until the new choice is applied.';
      // Native treats the Reduce transparency preference like the Windows setting.
      if (reason === 'transparencyOff' && reducedTransparency) return REDUCED_TEXT;
      if (reason === 'osUnsupported' && backdrop === 'on') return 'This version of Windows has no panel backdrop. Panels are opaque.';
      if (reason) return OPAQUE_TEXT[reason] ?? 'Panels are opaque.';
      if (!this.#themeHolds) return THEME_TEXT;
      return appliesAfterRestart === true ? RESTART_TEXT : 'The backdrop is not applied yet. This window is opaque.';
    }
    if (reducedTransparency) return REDUCED_TEXT;
    if (!this.#themeHolds) return THEME_TEXT;
    return ACTIVE_TEXT[active];
  }
}
