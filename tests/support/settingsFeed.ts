// State-feed server for the Settings surfaces (window `settings-panel`): the `settings`, `speech-model` and `updater`
// topics Rust owns, so a test starts a surface from the feed alone and publishes later changes the way Rust notifies them.
import { defaultShellSettings } from '../../src/lib/settings';
import { resetStateFeedsForTests } from '../../src/lib/stateFeed.svelte';
import { createFakeStateFeed, type FakeStateFeed } from './mockStateFeed';

export const FEED_COMMAND_NAMES = ['subscribe_state', 'ack_state', 'unsubscribe_state'] as const;
export const isFeedCommand = (command: unknown) => (FEED_COMMAND_NAMES as readonly unknown[]).includes(command);
export const MISSING_SPEECH_MODEL = { state: 'missing', source: null, error: null } as const;
export const IDLE_UPDATER = { state: 'idle', currentVersion: '0.1.0' } as const;

/** A fresh feed server (and fresh renderer stores) holding default settings, a missing speech model and an idle updater. */
export function createSettingsFeed(overrides: Record<string, unknown> = {}): FakeStateFeed {
  resetStateFeedsForTests();
  return createFakeStateFeed({
    settings: defaultShellSettings(),
    'speech-model': { ...MISSING_SPEECH_MODEL },
    updater: { ...IDLE_UPDATER },
    ...overrides
  });
}

export const EMPTY_UI_STATE = {
  revision: 0, readOnly: false, error: null, initial: true,
  preferences: { revision: 0, value: null }, themes: { revision: 0, value: null }, launcherOrder: { revision: 0, value: null },
  controlOrder: { revision: 0, value: null }, searchUsage: { revision: 0, value: null }, searchPanel: { revision: 0, value: null }
};

/**
 * A window whose surfaces follow several topics at once (the top bar, the bottom bar): every topic Rust owns for it
 * has a first snapshot, so no store waits on a frame the fake never sends. Pass `overrides` to start from other state.
 */
export function createShellFeed(overrides: Record<string, unknown> = {}): FakeStateFeed {
  return createSettingsFeed({
    'ui-state': structuredClone(EMPTY_UI_STATE),
    'stack-pins': [],
    'taskbar-windows': { windows: [] },
    'taskbar-launchers': [],
    'speech-status': { status: 'idle', nonce: null },
    'quick-command-history': [],
    ...overrides
  });
}
