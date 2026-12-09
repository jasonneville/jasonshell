<script lang="ts">
  import './SettingsPanelSurface.css';
  import { onMount, tick } from 'svelte';
  import { MediaQuery } from 'svelte/reactivity';
  import { IconButton, SearchField, panelEnter, panelExit } from '../ui';
  import type ThemeEditor from './ThemeEditor.svelte';
  import { hideSettingsPanel } from '../lib/settingsPanel';
  import { listenHere, subscribeAll } from '../ipc/subscriptions';
  import { SURFACE_SHOWN_EVENT } from '../ipc/surfaceVisuals';
  import { orderCustomHotkeys } from '../lib/customHotkeys';
  import { HOTKEY_ACTIONS } from '../lib/standardHotkeys';
  import ExitSection from '../features/settings/ExitSection.svelte';
  import SettingsSidebar, { type SidebarBadge } from '../features/settings/frame/SettingsSidebar.svelte';
  import SettingsSearchResults from '../features/settings/frame/SettingsSearchResults.svelte';
  import { SettingsSearchState, resultOptionId } from '../features/settings/frame/settingsSearch.svelte';
  import AdvancedPage from '../features/settings/pages/AdvancedPage.svelte';
  import AppearancePage from '../features/settings/pages/AppearancePage.svelte';
  import AutomationPage from '../features/settings/pages/AutomationPage.svelte';
  import BarsClockPage from '../features/settings/pages/BarsClockPage.svelte';
  import SearchPage from '../features/settings/pages/SearchPage.svelte';
  import ShortcutsPage from '../features/settings/pages/ShortcutsPage.svelte';
  import SpeechPage from '../features/settings/pages/SpeechPage.svelte';
  import UpdatesPowerPage from '../features/settings/pages/UpdatesPowerPage.svelte';
  import WelcomePage from '../features/settings/pages/WelcomePage.svelte';
  import { claimWelcomeLanding, onboardingPendingIn } from '../features/onboarding/onboarding';
  import { stateFeed } from '../lib/stateFeed.svelte';
  import { uiState } from '../lib/uiState';
  import { AutomationController } from '../features/settings/automationController.svelte';
  import { HotkeyController } from '../features/settings/hotkeyController.svelte';
  import { BackdropController } from '../features/settings/backdropController.svelte';
  import { ExitController, PowerController } from '../features/settings/powerExitControllers.svelte';
  import { SearchPluginsController } from '../features/settings/searchPluginsController.svelte';
  import { ShellSettingsController } from '../features/settings/shellSettingsController.svelte';
  import { SpeechModelController } from '../features/settings/speechModelController.svelte';
  import { UpdatesController } from '../features/settings/updatesController.svelte';
  import { createSettingsInlineControls } from '../features/settings/settingsInlineControls';
  import { DEFAULT_SETTINGS_PAGE, type SettingsPageId } from '../features/settings/settingsPages';
  import type { SettingsRegistryEntry } from '../features/settings/settingsRegistry';
  import { MovablePanelChrome, MovablePanelController, PanelGrabDots, PanelStateChip } from '../ui/movablePanel';
  import { listenPanelGeometryPlaced } from '../lib/panelGeometryIpc';

  let themeEditor = $state<ReturnType<typeof ThemeEditor>>();
  // The titlebar is the move handle; Rust places the window and remembers the committed spot.
  const movable = new MovablePanelController();

  // Hotkeys need the loaded shell settings; the shell settings seed the hotkey draft once loaded.
  const shell = new ShellSettingsController({ onLoaded: (settings) => hotkeys.setDraft(settings.hotkeys, settings.customHotkeys ?? []) });
  const hotkeys: HotkeyController = new HotkeyController({
    settingsLoaded: () => shell.loaded,
    currentHotkeys: () => shell.shellSettings.hotkeys,
    currentCustomHotkeys: () => shell.shellSettings.customHotkeys ?? [],
    replaceSettings: (settings) => shell.replaceSettings(settings)
  });
  const automation = new AutomationController(shell);
  const backdrop = new BackdropController(() => shell.preferences);
  const speech = new SpeechModelController();
  const power = new PowerController();
  const exit = new ExitController(() => themeEditor);
  const updates = new UpdatesController(() => themeEditor);
  // Lifted out of the Search page so plugin errors can badge the sidebar.
  const searchPlugins = new SearchPluginsController();
  const inlineControls = createSettingsInlineControls(shell);
  const search = new SettingsSearchState();
  const RESULTS_ID = 'settings-search-results';
  const HIGHLIGHT_MS = 2000;
  const FOCUSABLE = 'button:not([disabled]), input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])';

  // Below 720px the sidebar is a 52px icon rail (SettingsPanelSurface.css uses the same breakpoint).
  const narrow = new MediaQuery('(max-width: 719.98px)');

  let activePage = $state<SettingsPageId>(DEFAULT_SETTINGS_PAGE);
  let content = $state<HTMLDivElement>();
  let searchInput = $state<HTMLInputElement | null>(null);
  let searchBox = $state<HTMLDivElement>();
  let sheet = $state<HTMLDivElement>();
  let highlightTimer: ReturnType<typeof setTimeout> | undefined;
  let highlighted: Element | null = null;

  onMount(() => {
    const disposers = [
      hotkeys.mount(), shell.mount(), backdrop.mount(), speech.mount(), updates.mount(), searchPlugins.mount(),
      // Every show starts fresh on the search field, like the first open (the first show of a pending tour lands on Get started).
      subscribeAll([() => listenHere(SURFACE_SHOWN_EVENT, () => { search.clear(); if (!landOnWelcome()) searchInput?.focus(); })]),
      followFirstSnapshot(),
      subscribeAll([() => listenPanelGeometryPlaced((geometry) => movable.applyPlaced(geometry))]),
      () => movable.flush()
    ];
    // Spotlight: Settings opens on its search field, which shows the browse tiles.
    if (!landOnWelcome()) searchInput?.focus();
    return () => {
      for (const dispose of disposers) dispose();
      clearHighlight();
    };
  });

  /**
   * First run (PRD-55): once per boot of this window, while a Rust-confirmed, writable ui-state snapshot says the tour
   * is incomplete, Settings opens on Get started with focus on its heading (the search sheet would cover it). No
   * snapshot (offline) or a read-only one keeps the default page, and later shows never re-land. Returns whether it landed.
   */
  function landOnWelcome(): boolean {
    if (!onboardingPendingIn(uiState().snapshot) || !claimWelcomeLanding()) return false;
    void browse('welcome');
    return true;
  }

  /**
   * The window may mount before its first snapshot: land then, unless the user already moved or typed. Settings
   * also holds its own reference on the shared `ui-state` feed from mount, so the first snapshot does not wait for
   * the client's lazily created transport (the feed is refcounted and the client drops duplicate revisions).
   */
  function followFirstSnapshot(): () => void {
    const client = uiState();
    let waiting = client.snapshot === null;
    const stop = client.subscribe(() => {
      if (!waiting) return;
      waiting = false;
      if (activePage !== DEFAULT_SETTINGS_PAGE || search.trimmed) return;
      const moved = document.activeElement !== searchInput && document.activeElement !== document.body;
      if (moved) return;
      landOnWelcome();
    });
    const feed = stateFeed('ui-state');
    const stopFeed = feed.onSnapshot((snapshot) => { client.accept(snapshot); });
    const release = feed.start();
    if (feed.value) client.accept(feed.value);
    return () => {
      stop();
      stopFeed();
      release();
    };
  }

  // Sidebar badges and unsaved dots (contract §3).
  const hotkeysDirty = $derived.by(() => {
    const saved = shell.shellSettings.hotkeys;
    if (HOTKEY_ACTIONS.some((action) => hotkeys.draft[action] !== saved[action])) return true;
    return JSON.stringify(hotkeys.customDraft) !== JSON.stringify(orderCustomHotkeys(shell.shellSettings.customHotkeys ?? []));
  });
  const themeDirty = $derived(themeEditor?.isDirty() ?? false);
  const unsaved = $derived<Partial<Record<SettingsPageId, boolean>>>({ shortcuts: hotkeysDirty, appearance: themeDirty });

  const badges = $derived.by(() => {
    const next: Partial<Record<SettingsPageId, SidebarBadge>> = {};
    if (themeEditor?.notice?.()) next.appearance = { short: 'Notice', text: 'Theme notice', tone: 'accent' };
    const update = updates.shown?.state;
    if (update === 'available') next['updates-power'] = { short: 'New', text: 'Update available', tone: 'accent' };
    else if (update === 'readyToInstall') next['updates-power'] = { short: 'Ready', text: 'Update ready to install', tone: 'accent' };

    const model = speech.model?.state;
    if (model === 'missing') next.speech = { short: 'Missing', text: 'Speech model missing', tone: 'danger' };
    else if (model === 'error') next.speech = { short: 'Error', text: 'Speech model error', tone: 'danger' };

    const list = searchPlugins.list;
    if (searchPlugins.error || (list && (list.loadErrors.length > 0 || list.plugins.some((plugin) => plugin.errors.length > 0)))) {
      next.search = { short: 'Error', text: 'Search plugin errors', tone: 'danger' };
    }

    if (hotkeys.draftValidation) next.shortcuts = { short: 'Conflict', text: 'Shortcut conflict', tone: 'danger' };
    else if (hotkeys.error || hotkeys.inactiveHotkeys.length > 0) next.shortcuts = { short: 'Error', text: 'Shortcut error', tone: 'danger' };
    return next;
  });

  const activeOption = $derived(search.open && search.activeIndex >= 0 ? search.results[search.activeIndex] : undefined);

  async function selectPage(id: SettingsPageId, focusNav = false) {
    if (id !== activePage) {
      // A hidden page must not keep a native capture lease (as blur and visibility changes do).
      hotkeys.stopCapture();
      activePage = id;
      if (content) content.scrollTop = 0;
    }
    if (focusNav) {
      await tick();
      document.querySelector<HTMLElement>(`[data-settings-nav="${id}"]`)?.focus();
    }
  }

  function clearHighlight() {
    clearTimeout(highlightTimer);
    highlighted?.removeAttribute('data-highlighted');
    highlighted = null;
  }

  // Jump to a result: switch page, scroll its row into view, mark it for about 2s and move focus into it.
  async function revealSetting(entry: SettingsRegistryEntry) {
    search.dismissed = true;
    await selectPage(entry.page);
    await tick();
    const row = content?.querySelector<HTMLElement>(`section[data-settings-page="${entry.page}"] [data-setting-id="${entry.id}"]`);
    if (!row) return;
    clearHighlight();
    const reduce = typeof matchMedia === 'function' && matchMedia('(prefers-reduced-motion: reduce)').matches;
    row.scrollIntoView({ block: 'center', behavior: reduce ? 'auto' : 'smooth' });
    row.setAttribute('data-highlighted', 'true');
    highlighted = row;
    highlightTimer = setTimeout(clearHighlight, HIGHLIGHT_MS);
    const target = row.matches(FOCUSABLE) ? row : row.querySelector<HTMLElement>(FOCUSABLE);
    if (target) {
      target.focus({ preventScroll: true });
      return;
    }
    // Nothing to operate in the row: focus the row itself for as long as it holds focus.
    if (!row.hasAttribute('tabindex')) {
      row.setAttribute('tabindex', '-1');
      row.addEventListener('blur', () => row.removeAttribute('tabindex'), { once: true });
    }
    row.focus({ preventScroll: true });
  }

  /** Where Tab from the field lands: the first browse tile, or the active (else first) result's control or option. */
  function sheetEntry(): HTMLElement | null {
    if (!sheet) return null;
    if (!search.trimmed) return sheet.querySelector<HTMLElement>('.settings-search-tile');
    const result = search.results[search.activeIndex] ?? search.results[0];
    const option = result ? document.getElementById(resultOptionId(result.entry.id)) : null;
    return option?.querySelector<HTMLElement>('.settings-result-control :is(button, select):not([disabled])') ?? option;
  }

  const SHEET_TABBABLE = 'button:not([disabled]), select:not([disabled]), input:not([disabled]), [tabindex]:not([tabindex="-1"])';

  /** Shift+Tab from the first stop in the sheet (or from an option, which is not a tab stop) returns to the field. */
  function leaveSheetBackwards(event: KeyboardEvent) {
    const active = document.activeElement as HTMLElement | null;
    if (!sheet || !active || !sheet.contains(active)) return;
    const first = sheet.querySelector<HTMLElement>(SHEET_TABBABLE);
    if (active !== first && active !== sheet && active.getAttribute('role') !== 'option') return;
    event.preventDefault();
    searchInput?.focus();
  }

  async function browse(id: SettingsPageId) {
    await selectPage(id);
    await tick();
    content?.querySelector<HTMLElement>(`#settings-page-${id}-title`)?.focus();
  }

  function focusSearch() {
    searchInput?.focus();
    searchInput?.select();
  }

  function handleSearchKeydown(event: KeyboardEvent) {
    if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
      if (!search.trimmed) return;
      event.preventDefault();
      search.dismissed = false;
      search.move(event.key === 'ArrowDown' ? 1 : -1);
      const option = search.results[search.activeIndex];
      if (option) document.getElementById(resultOptionId(option.entry.id))?.scrollIntoView({ block: 'nearest' });
    } else if (event.key === 'Tab' && !event.shiftKey && search.open) {
      const entry = sheetEntry();
      if (!entry) return;
      event.preventDefault();
      entry.focus();
    } else if (event.key === 'Enter') {
      const result = search.results[search.activeIndex] ?? search.results[0];
      if (!result) return;
      event.preventDefault();
      void revealSetting(result.entry);
    }
  }

  // The sheet stays open while focus is in the field or in the sheet itself. Focus-out reads where focus is
  // going (relatedTarget), so moving between the field and the sheet never closes it for a frame.
  function trackFocus(target: EventTarget | null) {
    const node = target instanceof Node ? target : null;
    search.fieldFocused = Boolean(node && searchBox?.contains(node));
    search.focused = search.fieldFocused || Boolean(node && sheet?.contains(node));
    if (search.focused) search.dismissed = false;
  }

  function handlePointerDown(event: PointerEvent) {
    const target = event.target as Node | null;
    if (target && (searchBox?.contains(target) || sheet?.contains(target))) return;
    search.dismissed = true;
  }

  function closePanel() {
    if (exit.confirming || exit.exiting || updates.closing) return;
    movable.flush();
    hotkeys.stopCapture();
    void hideSettingsPanel().catch((error) => {
      console.error('Failed to hide settings panel', error);
    });
  }

  function isEditable(target: EventTarget | null) {
    if (!(target instanceof HTMLElement)) return false;
    return target.isContentEditable || target.closest('input, textarea, select, [contenteditable=""], [contenteditable="true"], [role="textbox"]') !== null;
  }

  function handleWindowKeydown(event: KeyboardEvent) {
    if (event.defaultPrevented) return;
    if (event.key === 'Escape') {
      handleEscape(event);
      return;
    }
    if (event.key === 'Tab' && event.shiftKey) {
      leaveSheetBackwards(event);
      return;
    }
    if (document.querySelector('[aria-modal="true"]')) return;
    const find = event.ctrlKey && !event.altKey && !event.shiftKey && !event.metaKey && event.key.toLowerCase() === 'f';
    const slash = event.key === '/' && !event.ctrlKey && !event.altKey && !event.metaKey && !isEditable(event.target);
    if (!find && !slash) return;
    event.preventDefault();
    focusSearch();
  }

  // Escape order (contract §3), after the existing rules: held repeats are swallowed, exit confirming cancels and
  // exiting ignores. Then an open dialog handles its own Escape, a typed query clears, and finally the panel closes.
  function handleEscape(event: KeyboardEvent) {
    if (event.repeat) {
      event.preventDefault();
      return;
    }
    if (exit.confirming) {
      event.preventDefault();
      exit.cancel();
      return;
    }
    if (exit.exiting) {
      event.preventDefault();
      return;
    }
    if (document.querySelector('[aria-modal="true"]')) return;
    event.preventDefault();
    if (search.clearable) {
      const fromSheet = Boolean(sheet?.contains(document.activeElement));
      search.clear();
      // The focused result goes away with the query: bring focus back to the field.
      if (fromSheet) searchInput?.focus();
      return;
    }
    closePanel();
  }

  // A held Escape must not repeat through to nested dialogs before the window handler decides.
  function swallowRepeatedEscape(event: KeyboardEvent) {
    if (event.key === 'Escape' && event.repeat) {
      event.preventDefault();
      event.stopPropagation();
    }
  }
</script>

<svelte:window onblur={hotkeys.stopCapture} onkeydown={handleWindowKeydown} />
<svelte:document
  onvisibilitychange={() => { if (document.hidden) { hotkeys.stopCapture(); movable.flush(); } }}
  onkeydowncapture={swallowRepeatedEscape}
  onfocusin={(event) => trackFocus(event.target)}
  onfocusout={(event) => trackFocus(event.relatedTarget)}
  onpointerdown={handlePointerDown}
/>

<main class={['settings-panel', narrow.current && 'settings-panel--rail']} {@attach panelEnter()} {@attach panelExit()} {@attach movable.root} aria-labelledby="settings-panel-title">
  <header class="settings-titlebar" {@attach movable.handle}>
    <PanelGrabDots />
    <div class="settings-titlebar-crumb">
      <span class="settings-titlebar-app">JasonShell</span>
      <span class="settings-titlebar-sep" aria-hidden="true">/</span>
      <h1 id="settings-panel-title">Settings</h1>
    </div>
    <div class="settings-titlebar-search" bind:this={searchBox}>
      <!-- The field's icon and padding are part of the control: a press there never drags the panel. -->
      <div class="settings-titlebar-search-field" data-no-drag>
      <SearchField
        label="Search settings"
        placeholder="Search settings"
        bind:element={searchInput}
        value={search.query}
        autocomplete="off"
        spellcheck="false"
        aria-controls={search.open && search.results.length ? RESULTS_ID : undefined}
        aria-activedescendant={activeOption ? resultOptionId(activeOption.entry.id) : undefined}
        oninput={(event: Event) => search.input((event.currentTarget as HTMLInputElement).value)}
        onclear={() => search.clear()}
        onkeydown={handleSearchKeydown}
      />
      </div>
    </div>
    <PanelStateChip controller={movable} />
    <IconButton label="Close settings" icon="close" onclick={closePanel} />
  </header>

  <div class="settings-body">
    <SettingsSidebar active={activePage} compact={narrow.current} {badges} {unsaved} onselect={selectPage}>
      {#snippet footer()}<ExitSection {exit} compact={narrow.current} />{/snippet}
    </SettingsSidebar>

    <div class="settings-content-column">
      <SettingsSearchResults
        {search}
        adapters={inlineControls}
        listId={RESULTS_ID}
        bind:element={sheet}
        onactivate={(entry) => void revealSetting(entry)}
        onbrowse={(id) => void browse(id)}
      />
      <div class="settings-content" bind:this={content}>
        <WelcomePage {shell} {hotkeys} active={activePage === 'welcome'} onopenpage={(id) => void browse(id)} />
        <AppearancePage {shell} {backdrop} active={activePage === 'appearance'} bind:themeEditor />
        <BarsClockPage {shell} active={activePage === 'bars-clock'} />
        <ShortcutsPage {shell} {hotkeys} active={activePage === 'shortcuts'} />
        <SpeechPage {speech} active={activePage === 'speech'} />
        <SearchPage {shell} plugins={searchPlugins} active={activePage === 'search'} />
        <AutomationPage {automation} settingsLoaded={shell.loaded} active={activePage === 'automation'} />
        <UpdatesPowerPage {updates} {power} active={activePage === 'updates-power'} />
        <AdvancedPage {shell} active={activePage === 'advanced'} />
      </div>
    </div>
  </div>
</main>
<MovablePanelChrome controller={movable} />
