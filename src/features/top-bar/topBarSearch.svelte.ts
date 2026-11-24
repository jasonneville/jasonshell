import { SvelteSet } from 'svelte/reactivity';
import {
  hideSearchPanel,
  isSearchPanelQueryPayload,
  publishSearchPanel,
  readCenteredSearchPanelSize,
  showCenteredSearchPanel,
  showSearchPanel,
  type SearchPanelPayload,
  type SearchPanelQueryPayload,
  type SearchPanelResult
} from '../../lib/searchPanel';
import { isAppSearchIndexRefreshedPayload, type SearchIndexRefreshedPayload } from '../../lib/searchEngine';
import type { SearchMode } from '../../lib/searchSettings';
import { loadShellSettings, type ShellSettings } from '../../lib/settings';
import {
  searchPanelAnchorState,
  searchPanelPayloadSignature,
  shouldPublishSearchPanelPayload,
  shouldShowSearchPanelForAnchor,
  type SearchPanelAnchorState
} from '../../lib/systemSearchState';
import { listPinnedTaskbarLaunchers, type PinnedTaskbarLauncher } from '../../lib/taskbarLaunchers';
import { listOpenTaskWindows, normalizeTaskbarWindow, type TaskbarWindow } from '../../lib/taskbarWindows';
import {
  DEFAULT_VISIBLE_GROUP_LIMIT,
  buildVisibleSearchRows,
  nextVisibleRowIndex,
  resolveVisibleSearchRowResultIndex,
  searchModeFromSettings,
  searchPanelKeyboardAction,
  selectedVisibleRowIndex,
  type SearchEngineQueryRequestState,
  type SearchExpandableGroupId,
  type SearchVisibleRowIdentity
} from '../search/searchUxState';
import type { TopBarRefs } from './topBarRefs';
import { SearchActivator, searchActionErrorMessage } from './topBarSearchActivation';
import { SearchEngineRunner, type SearchEngineHost } from './topBarSearchEngine';

type OpenOptions = { publishCurrentPayload?: boolean };

export type SearchDeps = {
  refs: TopBarRefs;
  /** Close whichever of Sound, Tray, Quick Commands and Terminal is open (search takes the bar). */
  closeOtherPanels(): Promise<void>;
  revealQuickCommand(commandId: string): Promise<void>;
  openSettings(): Promise<void>;
};

/**
 * The search session this bar runs on behalf of the search panel webview: query state, engine
 * execution, the payload published to the panel, selection and activation.
 */
export class SearchController implements SearchEngineHost {
  open = $state(false);
  results = $state.raw<SearchPanelResult[]>([]);
  selectedIndex = $state(0);
  readonly expandedGroups = new SvelteSet<SearchExpandableGroupId>();
  visibleRows = $derived(buildVisibleSearchRows(this.results, {
    expandedGroups: this.expandedGroups,
    perGroupLimit: DEFAULT_VISIBLE_GROUP_LIMIT
  }));
  selectedVisibleIndex = $derived(selectedVisibleRowIndex(this.visibleRows, this.selectedIndex));
  selectedVisibleResult = $derived(
    this.selectedVisibleIndex >= 0 ? this.visibleRows[this.selectedVisibleIndex]?.result : undefined
  );

  query = '';
  resultsQuery = '';
  status = 'Loading search catalog...';
  presentation: 'anchored' | 'centered' = 'centered';
  chosenRow: SearchPanelResult | null = null;
  openWindows: TaskbarWindow[] = [];
  launchers: PinnedTaskbarLauncher[] = [];
  mode: SearchMode = 'centeredHotkey';
  readonly runner = new SearchEngineRunner(this);
  readonly activator: SearchActivator;
  #draft = '';
  #anchor: SearchPanelAnchorState | null = null;
  #lastSignature: string | null = null;
  #payloadSequence = 0;
  #lastPanelInputSequence = 0;
  #lastIndexRefreshGeneration = 0;
  #lastSnapshotSequence = 0;
  readonly #deps: SearchDeps;

  constructor(deps: SearchDeps) {
    this.#deps = deps;
    this.activator = new SearchActivator({
      openWindows: () => this.openWindows,
      reportFailure: (message) => this.reportActionFailure(message),
      revealQuickCommand: (commandId) => deps.revealQuickCommand(commandId),
      closePanel: () => this.close(),
      openSettings: () => deps.openSettings(),
      loadCatalog: () => this.loadCatalog(),
      rerunQuery: () => void this.runner.schedule(this.query)
    });
  }

  // ---- state helpers -----------------------------------------------------------------------

  /** Replace the result list; the selection can never point past the end. */
  setResults(results: SearchPanelResult[], resultsQuery: string) {
    this.results = results;
    this.resultsQuery = resultsQuery;
    this.selectedIndex = Math.min(this.selectedIndex, Math.max(results.length - 1, 0));
  }

  #setSelected(index: number) {
    this.selectedIndex = Math.min(index, Math.max(this.results.length - 1, 0));
  }

  currentPayload(): SearchPanelPayload {
    return {
      query: this.query,
      results: this.results,
      selectedIndex: this.selectedIndex,
      statusMessage: this.status,
      presentation: this.presentation
    };
  }

  queuePublish(payload: SearchPanelPayload = this.currentPayload()) {
    const signature = searchPanelPayloadSignature(payload);
    if (!shouldPublishSearchPanelPayload(this.#lastSignature, payload)) return;
    this.#lastSignature = signature;
    const sequenced = { ...payload, sequence: payload.sequence ?? ++this.#payloadSequence };
    this.#payloadSequence = Math.max(this.#payloadSequence, sequenced.sequence ?? 0);
    void publishSearchPanel(sequenced).catch((error) => {
      console.error('Failed to update search panel', error);
      this.#lastSignature = null;
    });
  }

  reportActionFailure(message: string) {
    if (!this.open) {
      console.error('Search action failed', message);
      return;
    }
    this.status = message;
    this.queuePublish();
  }

  searchActionErrorMessage = searchActionErrorMessage;

  // ---- catalog and settings ----------------------------------------------------------------

  async loadCatalog() {
    try {
      [this.launchers, this.openWindows] = await Promise.all([listPinnedTaskbarLaunchers(), listOpenTaskWindows()]);
      this.status = 'Type to search apps, settings, and Everything';
    } catch (error) {
      console.error('Failed to load search catalog', error);
      this.launchers = [];
      this.openWindows = [];
      this.status = 'Everything search ready';
    }
  }

  /** Load the search mode; `apply` also lets the bar take the rest of the settings from the same read. */
  async loadMode(apply: (settings: ShellSettings) => Promise<void>) {
    try {
      const settings = await loadShellSettings();
      await apply(settings);
      this.mode = searchModeFromSettings(settings.ui.searchMode);
    } catch (error) {
      console.error('Failed to load search mode', error);
      this.mode = 'centeredHotkey';
    }
  }

  applySettings(settings: ShellSettings) {
    this.mode = searchModeFromSettings(settings.ui.searchMode);
  }

  applyWindowsSnapshot(payload: { sequence: number; windows: TaskbarWindow[] }) {
    if (payload.sequence <= this.#lastSnapshotSequence) return;
    this.#lastSnapshotSequence = payload.sequence;
    this.openWindows = payload.windows.map(normalizeTaskbarWindow);
  }

  // ---- open / close ------------------------------------------------------------------------

  async openAnchored(options: OpenOptions = {}) {
    this.presentation = 'anchored';
    const rect = this.#deps.refs.search!.getBoundingClientRect();
    const nextAnchor = searchPanelAnchorState(rect);
    const needsNativeShow = shouldShowSearchPanelForAnchor(this.open, this.#anchor, nextAnchor);
    this.open = true;
    this.#anchor = nextAnchor;
    await this.#deps.closeOtherPanels();
    if (options.publishCurrentPayload ?? true) this.queuePublish();
    if (needsNativeShow) await showSearchPanel({ anchorLeft: rect.left, anchorWidth: rect.width });
  }

  async openCentered(options: OpenOptions = {}) {
    const needsNativeShow = !this.open || this.presentation !== 'centered';
    this.presentation = 'centered';
    this.open = true;
    this.#anchor = null;
    await this.#deps.closeOtherPanels();
    if (options.publishCurrentPayload ?? true) this.queuePublish();
    if (needsNativeShow) {
      await showCenteredSearchPanel(readCenteredSearchPanelSize()).catch((error) => {
        console.error('Failed to show centered search panel', error);
      });
    }
  }

  openConfigured(options: OpenOptions = {}) {
    if (this.open && this.presentation === 'centered') {
      void this.openCentered(options);
      return;
    }
    void (this.mode === 'topRight' ? this.openAnchored(options) : this.openCentered(options));
  }

  toggleCenteredFromHotkey = () => {
    if (this.open) {
      void this.close();
      return;
    }
    void this.openCentered({ publishCurrentPayload: true });
  };

  /** The search button on the bar. */
  toggleFromButton = () => {
    void (this.open ? this.close() : this.openCentered({ publishCurrentPayload: true }));
  };

  close = async () => {
    this.#resetActiveState();
    this.#clearOpenState();
    await publishSearchPanel({
      query: '',
      results: [],
      selectedIndex: 0,
      statusMessage: 'Search is ready',
      sequence: ++this.#payloadSequence
    }).catch(() => undefined);
    await hideSearchPanel().catch((error) => {
      console.error('Failed to hide search panel', error);
    });
  };

  /** The panel webview closed itself. */
  handleNativeClosed = () => {
    this.#resetActiveState();
    this.#clearOpenState();
  };

  #clearOpenState() {
    this.open = false;
    this.#anchor = null;
    this.#lastSignature = null;
  }

  #resetActiveState() {
    this.runner.cleanup();
    this.query = '';
    this.#draft = '';
    this.setResults([], '');
    this.selectedIndex = 0;
    this.chosenRow = null;
    this.status = 'Search is ready';
    this.expandedGroups.clear();
  }

  dispose() {
    this.runner.dispose();
    void hideSearchPanel().catch(() => undefined);
  }

  // ---- input from the search panel ---------------------------------------------------------

  #publishImmediateInputState(nextQuery: string): SearchEngineQueryRequestState {
    const previousNormalizedQuery = this.query.trim();
    if (nextQuery !== this.query) {
      this.runner.cancelSuperseded();
      this.expandedGroups.clear();
    }
    const request = this.runner.queries.next(nextQuery);
    const normalizedChanged = request.query !== previousNormalizedQuery;
    this.query = nextQuery;
    this.#draft = nextQuery;
    if (normalizedChanged) {
      this.runner.resetFreshnessRetried();
      this.runner.resetProviderCacheRetry();
    }
    this.status = request.query ? 'Searching...' : 'Search is ready';
    if (!request.query || normalizedChanged) {
      this.setResults([], '');
      this.chosenRow = null;
    }
    this.runner.applyStreamedSelection(true);
    this.openConfigured({ publishCurrentPayload: false });
    this.queuePublish({
      query: request.query,
      results: request.query && !normalizedChanged ? this.results : [],
      selectedIndex: this.selectedIndex,
      statusMessage: this.status,
      presentation: this.presentation,
      phase: request.query ? 'typing' : 'complete',
      sequence: request.sequence
    });
    return request;
  }

  #applyQuery(nextQuery: string) {
    this.runner.startImmediate(this.#publishImmediateInputState(nextQuery));
  }

  receivePanelQuery = (payload: SearchPanelQueryPayload) => {
    if (!isSearchPanelQueryPayload(payload)) return;
    if (payload.inputSequence <= this.#lastPanelInputSequence) return;
    this.#lastPanelInputSequence = payload.inputSequence;
    this.#applyQuery(payload.query);
  };

  handleIndexRefreshed = (payload: SearchIndexRefreshedPayload) => {
    if (!isAppSearchIndexRefreshedPayload(payload)) return;
    if ((payload.generatedAtEpochSecs ?? 0) <= this.#lastIndexRefreshGeneration) return;
    this.#lastIndexRefreshGeneration = payload.generatedAtEpochSecs ?? this.#lastIndexRefreshGeneration;
    const refreshQuery = this.#draft !== this.query ? this.#draft : this.query;
    if (!this.open || !refreshQuery.trim()) return;
    this.runner.resetProviderCacheRetry();
    if (refreshQuery !== this.query) {
      this.#applyQuery(refreshQuery);
      return;
    }
    this.runner.schedule(refreshQuery);
  };

  // ---- selection and activation ------------------------------------------------------------

  expandGroup = (group: SearchExpandableGroupId) => {
    this.expandedGroups.add(group);
    this.queuePublish();
  };

  selectVisibleRow = (identity: SearchVisibleRowIdentity | string) => {
    const index = resolveVisibleSearchRowResultIndex(this.results, identity);
    if (index < 0) return;
    this.chosenRow = this.results[index];
    if (this.selectedIndex !== index) {
      this.#setSelected(index);
      this.queuePublish();
    }
  };

  activateFromPanel = (identity: SearchVisibleRowIdentity | string) => {
    const index = resolveVisibleSearchRowResultIndex(this.results, identity);
    const intent = typeof identity === 'object' ? identity?.intent : undefined;
    void this.activator.activate(index >= 0 ? this.results[index] : undefined, intent);
  };

  #moveSelection(direction: 1 | -1) {
    const nextIndex = nextVisibleRowIndex(this.visibleRows, this.selectedVisibleIndex, direction);
    if (nextIndex >= 0) {
      this.#setSelected(this.visibleRows[nextIndex]?.resultIndex ?? this.selectedIndex);
      this.chosenRow = this.results[this.selectedIndex] ?? null;
    }
    this.queuePublish();
  }

  applyKeyboardAction = (key: string): boolean => {
    const action = searchPanelKeyboardAction(key);
    if (action === 'selectNext') this.#moveSelection(1);
    else if (action === 'selectPrevious') this.#moveSelection(-1);
    else if (action === 'activate') void this.activator.activate(this.selectedVisibleResult);
    else if (action === 'close') void this.close();
    else return false;
    return true;
  };
}
