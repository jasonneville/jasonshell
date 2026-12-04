import { showSettingsPanel } from '../../lib/settingsPanel';
import { uiState, type UiStateClient, type UiStateSnapshot } from '../../lib/uiState';
import { claimOnboardingStart, onboardingPendingIn } from '../onboarding/onboarding';

/**
 * First run (PRD-55): the top bar opens Settings (which lands on Get started) once per boot, decided by the first
 * ui-state snapshot Rust confirms after the bar mounts. The first-paint cache never decides; offline (no snapshot)
 * and read-only snapshots never open it; later snapshots never re-decide, so a mid-session preference change cannot
 * pop Settings open. Opening is a plain show anchored to the Settings button, never a toggle.
 */
export function followFirstRun(anchor: () => Element | null, client: UiStateClient = uiState()): () => void {
  let decided = false;
  const decide = (snapshot: UiStateSnapshot | null) => {
    if (decided || !snapshot) return;
    decided = true;
    if (!onboardingPendingIn(snapshot) || !claimOnboardingStart()) return;
    const rect = anchor()?.getBoundingClientRect();
    void showSettingsPanel({ anchorLeft: rect?.left ?? 0, anchorWidth: rect?.width ?? 0 }).catch((error) => {
      console.error('Failed to open Settings for the first-run tour', error);
    });
  };
  const stop = client.subscribe((snapshot) => decide(snapshot));
  decide(client.snapshot);
  return () => {
    decided = true;
    stop();
  };
}
