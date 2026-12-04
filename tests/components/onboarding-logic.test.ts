// PRD-55 first-run decision: pure rules for when the tour starts. `src/features/onboarding/onboarding.ts` owns them.
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { defaultShellPreferences, normalizeShellPreferences, setShellPreferences } from '../../src/lib/shellPreferences';
import { createUiStateIpc } from '../support/uiStateIpc';
import { tauriMocks } from './setup';
import {
  ONBOARDING_VERSION,
  claimOnboardingStart,
  isOnboardingComplete,
  onboardingPendingIn,
  resetOnboardingForTests,
  shouldStartOnboarding
} from '../../src/features/onboarding/onboarding';

const prefs = (completedVersion: unknown) => ({ onboarding: { completedVersion } });
const GARBAGE: unknown[] = ['1', 'yes', true, false, -1, 1.5, Number.NaN, Number.POSITIVE_INFINITY, [], {}, [1]];

beforeEach(() => resetOnboardingForTests());

describe('onboarding preference', () => {
  it('ships version 1 and defaults to not completed', () => {
    expect(ONBOARDING_VERSION).toBe(1);
    expect(defaultShellPreferences.onboarding).toEqual({ completedVersion: null });
    expect(normalizeShellPreferences(undefined).onboarding).toEqual({ completedVersion: null });
    expect(normalizeShellPreferences({}).onboarding).toEqual({ completedVersion: null });
  });

  it('keeps a valid completed version and drops everything else to null', () => {
    expect(normalizeShellPreferences(prefs(1)).onboarding).toEqual({ completedVersion: 1 });
    expect(normalizeShellPreferences(prefs(7)).onboarding).toEqual({ completedVersion: 7 });
    for (const bad of GARBAGE) expect(normalizeShellPreferences(prefs(bad)).onboarding, String(bad)).toEqual({ completedVersion: null });
    for (const bad of ['done', 1, true, null, [], [1]]) expect(normalizeShellPreferences({ onboarding: bad }).onboarding, String(bad)).toEqual({ completedVersion: null });
  });

  it('is idempotent and leaves other preferences alone', () => {
    const once = normalizeShellPreferences({ fontId: 'inter', ...prefs(1) });
    expect(once.fontId).toBe('inter');
    expect(normalizeShellPreferences(once)).toEqual(once);
  });
});

describe('shouldStartOnboarding', () => {
  it('starts for a confirmed snapshot with no, missing or garbage preference', () => {
    for (const value of [null, undefined, {}, prefs(null), 'junk', 7, ...GARBAGE.map(prefs)]) {
      expect(shouldStartOnboarding(value, { confirmed: true }), JSON.stringify(value)).toBe(true);
    }
  });

  it('starts when the completed version is below the current one', () => {
    expect(shouldStartOnboarding(prefs(0), { confirmed: true })).toBe(true);
  });

  it('does not start once completed at this or a newer version', () => {
    expect(shouldStartOnboarding(prefs(ONBOARDING_VERSION), { confirmed: true })).toBe(false);
    expect(shouldStartOnboarding(prefs(ONBOARDING_VERSION + 1), { confirmed: true })).toBe(false);
  });

  it('never starts before Rust confirmed a snapshot, whatever the cached value says', () => {
    for (const value of [null, undefined, {}, prefs(null), prefs(0), prefs(1)]) {
      expect(shouldStartOnboarding(value, { confirmed: false }), JSON.stringify(value)).toBe(false);
    }
  });

  it('isOnboardingComplete mirrors it', () => {
    expect(isOnboardingComplete(prefs(1))).toBe(true);
    expect(isOnboardingComplete(prefs(2))).toBe(true);
    for (const value of [null, undefined, {}, prefs(null), prefs(0), prefs('1')]) expect(isOnboardingComplete(value), JSON.stringify(value)).toBe(false);
  });
});

describe('claimOnboardingStart (once per boot)', () => {
  it('is true on the first call only', () => {
    expect(claimOnboardingStart()).toBe(true);
    expect(claimOnboardingStart()).toBe(false);
    expect(claimOnboardingStart()).toBe(false);
  });

  it('resetOnboardingForTests starts a new boot', () => {
    expect(claimOnboardingStart()).toBe(true);
    resetOnboardingForTests();
    expect(claimOnboardingStart()).toBe(true);
  });
});

describe('onboardingPendingIn (ui-state snapshot)', () => {
  const snapshot = (value: unknown, readOnly = false) => ({ revision: 1, readOnly, error: null, initial: false, preferences: { revision: 1, value } }) as any;

  it('is false without a snapshot (offline / not yet confirmed)', () => {
    expect(onboardingPendingIn(null)).toBe(false);
    expect(onboardingPendingIn(undefined)).toBe(false);
  });

  it('is false for a read-only snapshot, even when incomplete: completion could not be saved', () => {
    expect(onboardingPendingIn(snapshot(prefs(null), true))).toBe(false);
    expect(onboardingPendingIn(snapshot(null, true))).toBe(false);
  });

  it('is true for a writable snapshot that is incomplete, with or without saved preferences', () => {
    expect(onboardingPendingIn(snapshot(null))).toBe(true);
    expect(onboardingPendingIn(snapshot(prefs(null)))).toBe(true);
    expect(onboardingPendingIn(snapshot(prefs('garbage')))).toBe(true);
  });

  it('is false for a writable snapshot that completed this version or a newer one', () => {
    expect(onboardingPendingIn(snapshot(prefs(ONBOARDING_VERSION)))).toBe(false);
    expect(onboardingPendingIn(snapshot(prefs(ONBOARDING_VERSION + 1)))).toBe(false);
  });
});

describe('setShellPreferences keeps tour completion (Appearance Reset must not reopen the tour)', () => {
  function install(stored: unknown) {
    const ui = createUiStateIpc();
    ui.seed('preferences', stored);
    tauriMocks().listen.mockResolvedValue(vi.fn());
    tauriMocks().invoke.mockImplementation(ui.feed.wrap(async (command: string, args?: any) => ui.handlers[command]?.(args) ?? null, 'top-bar'));
    return ui;
  }

  it('a full replace that does not name onboarding preserves the stored completedVersion', async () => {
    const ui = install({ fontId: 'inter', compactDensity: true, onboarding: { completedVersion: 1 } });
    const { onboarding: _omitted, ...presentationOnly } = defaultShellPreferences;
    await setShellPreferences(presentationOnly);
    const saved = ui.value<any>('preferences');
    expect(saved.fontId).toBe(defaultShellPreferences.fontId);
    expect(saved.compactDensity).toBe(false);
    expect(saved.onboarding).toEqual({ completedVersion: 1 });
  });

  it('a partial replace also keeps it', async () => {
    const ui = install({ onboarding: { completedVersion: 1 } });
    await setShellPreferences({ fontId: 'inter' });
    expect(ui.value<any>('preferences').onboarding).toEqual({ completedVersion: 1 });
  });

  it('a caller that names onboarding explicitly wins', async () => {
    const ui = install({ onboarding: { completedVersion: 1 } });
    await setShellPreferences({ onboarding: { completedVersion: null } });
    expect(ui.value<any>('preferences').onboarding).toEqual({ completedVersion: null });
  });
});