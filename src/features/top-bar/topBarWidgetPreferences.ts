// Shared by the top-bar widgets (status, now playing): follow the shell preferences, but report them only once the
// confirmed `preferences` section is known (or the load failed and the first-paint cache stands). A widget gates its
// feed subscription on that, so a saved "off" never subscribes on the way up from the defaults.
import { getInitialShellPreferences, type ShellPreferences } from '../../lib/shellPreferences';
import { uiState } from '../../lib/uiState';

/** Calls `apply` with the confirmed preferences, then on every accepted change. Returns the stop function. */
export function followConfirmedPreferences(apply: (preferences: ShellPreferences) => void, label: string): () => void {
  const client = uiState();
  let disposed = false;
  const report = () => {
    if (!disposed) apply(getInitialShellPreferences());
  };
  const stop = client.subscribe((_snapshot, changed) => {
    if (changed.has('preferences')) report();
  });
  if (client.snapshot) report();
  else {
    void client.load().then(report, (error) => {
      console.warn(`${label} is using the first-paint preferences`, error);
      report();
    });
  }
  return () => {
    disposed = true;
    stop();
  };
}
