// Top-bar status widgets (PRD-34): which widgets are on, the latest valid `system-status` snapshot, and the
// feed subscription. The feed is held only while at least one widget is enabled, so turning every widget off
// costs nothing in Rust (the topic polls only while subscribed). Presentation lives in TopBarStatusWidgets.svelte.
import { stateFeed } from '../../lib/stateFeed.svelte';
import { getInitialShellPreferences, TOP_BAR_WIDGET_KEYS, type TopBarWidgetsPreference } from '../../lib/shellPreferences';
import { parseSystemStatus, type SystemStatus } from './systemStatus';
import { followConfirmedPreferences } from './topBarWidgetPreferences';

export class StatusWidgetsController {
  readonly #feed = stateFeed('system-status');
  widgets = $state.raw<TopBarWidgetsPreference>(getInitialShellPreferences().topBarWidgets);
  /** The preference has been read from Rust (or Rust is unreachable and the first-paint cache stands). */
  ready = $state(false);

  /**
   * True while any widget is switched on: the subscription follows this. It waits for the confirmed preference so
   * a window whose saved choice is "all off" never subscribes on the way up from the defaults.
   */
  readonly anyEnabled = $derived(this.ready && TOP_BAR_WIDGET_KEYS.some((key) => this.widgets[key]));

  /**
   * The snapshot to render, or null. A malformed payload, an outstanding error frame or a feed that gave up all
   * hide the widgets; the next valid snapshot clears the error and brings them back.
   */
  readonly status: SystemStatus | null = $derived.by(() => {
    if (this.#feed.error !== null || this.#feed.status === 'error') return null;
    return parseSystemStatus(this.#feed.value);
  });

  /** Follow the `topBarWidgets` preference (confirmed value, then every accepted change). Returns the stop function. */
  followPreferences(): () => void {
    return followConfirmedPreferences((preferences) => {
      this.widgets = preferences.topBarWidgets;
      this.ready = true;
    }, 'Top bar status widgets');
  }

  /** Subscribe to the feed (reference counted). Returns the idempotent release. */
  retain(): () => void {
    return this.#feed.start();
  }
}
