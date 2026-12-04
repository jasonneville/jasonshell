import '../../../src/app.css';
import { mount, type Component } from 'svelte';
import Settings from '../../../src/components/SettingsPanelSurface.svelte';
import { SETTINGS_REGISTRY } from '../../../src/features/settings/settingsRegistry';
import { ledger, currentSettings } from './bridge';
import { applyShellTheme, installShellThemeSync, storedShellThemeId } from '../../../src/lib/themes';
import { applyShellPreferences, storedShellPreferences, installShellPreferencesSync } from '../../../src/lib/shellPreferences';
import { uiState } from '../../../src/lib/uiState';
import { seedCompletedOnboarding } from '../support/mockRustUiState';

seedCompletedOnboarding(); // these journeys are about the other pages (see mockRustUiState.ts)
applyShellTheme(storedShellThemeId(), { storage: null });
applyShellPreferences(storedShellPreferences());
// App.svelte starts the shared UI-state sync in every real window; the fixture does the same.
uiState().start();
installShellThemeSync();
installShellPreferencesSync();
const target = document.getElementById('app')!;
mount(Settings as unknown as Component<Record<string, never>>, { target });
Object.assign(window, { overhaulFixture: { ledger, registry: SETTINGS_REGISTRY, settings: currentSettings } });
