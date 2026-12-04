/**
 * First-run tour rules (PRD-55). The tour is offered while the Rust-confirmed UI preferences say it was not
 * completed at this version (`preferences.onboarding.completedVersion`). Bump ONBOARDING_VERSION only when the
 * tour changes enough that everyone should see it again.
 *
 * The first-paint localStorage cache is never consulted: only a snapshot Rust confirmed can start the tour, and a
 * read-only snapshot (a newer schema this build cannot write) never does, because completion could not be saved and
 * the tour would come back on every boot.
 */
import { normalizeOnboardingPreference } from '../../lib/shellPreferences';
import type { UiStateSnapshot } from '../../lib/uiState';

export const ONBOARDING_VERSION = 1;

/** True when the preferences record the tour as completed at this or a newer version. */
export function isOnboardingComplete(prefs: unknown): boolean {
  const onboarding = prefs && typeof prefs === 'object' ? (prefs as { onboarding?: unknown }).onboarding : undefined;
  const { completedVersion } = normalizeOnboardingPreference(onboarding);
  return completedVersion !== null && completedVersion >= ONBOARDING_VERSION;
}

/** The tour starts only from a snapshot Rust confirmed, and only while it is incomplete. */
export function shouldStartOnboarding(prefs: unknown, { confirmed }: { confirmed: boolean }): boolean {
  return confirmed && !isOnboardingComplete(prefs);
}

/** The same decision for a ui-state snapshot: absent (offline) or read-only snapshots never start the tour. */
export function onboardingPendingIn(snapshot: UiStateSnapshot | null | undefined): boolean {
  if (!snapshot || snapshot.readOnly) return false;
  return shouldStartOnboarding(snapshot.preferences?.value ?? null, { confirmed: true });
}

let claimed = false;
let landed = false;

/** True exactly once per boot (per window): the first caller may auto-open the tour. */
export function claimOnboardingStart(): boolean {
  if (claimed) return false;
  claimed = true;
  return true;
}

/**
 * True exactly once per boot of the Settings window: the first show while the tour is pending lands on Get started;
 * later shows open normally even if the user closed Settings without finishing.
 */
export function claimWelcomeLanding(): boolean {
  if (landed) return false;
  landed = true;
  return true;
}

/** Test seam: a new boot of the Settings window only (the top-bar latch is untouched). */
export function resetSettingsLandingForTests(): void {
  landed = false;
}

/** Test seam: start a new boot. */
export function resetOnboardingForTests(): void {
  claimed = false;
  landed = false;
}
