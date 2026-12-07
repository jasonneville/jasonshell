import { SvelteSet } from 'svelte/reactivity';
import type { SearchActionRequest, SearchHideReason, SearchScopeHint } from '../../ipc/bindings.js';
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
import type { ShellSettings } from '../../lib/settings';
import {
  searchPanelAnchorState,
  searchPanelPayloadSignature,
  shouldPublishSearchPanelPayload,
  shouldShowSearchPanelForAnchor,
  type SearchPanelAnchorState
} from '../../lib/systemSearchState';
import { stateFeed } from '../../lib/stateFeed.svelte';
import { normalizeTaskbarWindow, type TaskbarWindow } from '../../lib/taskbarWindows';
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
import { replyToSearchAction, runSearchAction } from './topBarSearchActions';
import { SearchActivator, searchActionErrorMessage } from './topBarSearchActivation';
import { SearchEngineRunner, type SearchEngineHost } from './topBarSearchEngine';

type OpenOptions = { publishCurrentPayload?: boolean };

export type SearchDeps = {
  refs: TopBarRefs;
  /** Close whichever of Sound, Tray, Quick Commands and Terminal is open (search takes the bar). */
  closeOtherPanels(): Promise<void>;
  revealQuickCommand(commandId: string, options?: { focusInputs?: boolean }): Promise<void>;
  /** Open the Stack browser on a folder; it closes search itself. */
  openStackPath(path: string): Promise<void>;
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
  /** Search that supplied `results`; Rust resolves a result action only against this one. */
  resultsSequence = 0;
  scope: SearchScopeHint | null = null;
  status = 'Type to search apps, settings, and Everything';
  presentation = $state<'anchored' | 'centered'>('centered');
  /** The anchored panel docks flush under the bar, so the bar drops its bottom rule while it is open. */
  docked = $derived(this.open && this.presentation === 'anchored');
  chosenRow: SearchPanelResult | null = null;
  /** Open windows from the `taskbar-windows` feed (window results resolve against them). */
  openWindows: TaskbarWindow[] = [];
  mode: SearchMode = 'centeredHotkey';
  readonly runner = new SearchEngineRunner(this);
  readonly activator: SearchActivator;
  #draft = '';
  /** `resultsQuery` the current `chosenRow` was chosen against. */
  #chosenQuery = '';
  #anchor: SearchPanelAnchorState | null = null;
  #lastSignature: string | null = null;
  #payloadSequence = 0;
  #published: Pick<SearchPanelPayload, 'query' | 'phase'> | null = null;
  #lastPanelInputSequence = 0;
  #lastIndexRefreshGeneration = 0;
  readonly #deps: SearchDeps;

  constructor(deps: SearchDeps) {
    this.#deps = deps;
    this.activator = new SearchActivator({
      openWindows: () => this.openWindows,
      reportFailure: (message) => this.reportActionFailure(message),
      revealQuickCommand: (commandId, options) => deps.revealQuickCommand(commandId, options),
      openStackPath: (path) => deps.openStackPath(path),
      closePanel: () => this.close('activation'),
      openSettings: () => deps.openSettings(),
      rerunQuery: () => void this.runner.schedule(this.query),
      resultsSequence: () => this.resultsSequence
    });
  }

  // ---- state helpers -----------------------------------------------------------------------

  /** Replace the result list; the selection can never point past the end. */
  setResults(results: SearchPanelResult[], resultsQuery: string) {
    // A choice made against other rows (e.g. while stale) is not an explicit choice among these.
    if (resultsQuery !== this.resultsQuery && this.#chosenQuery !== resultsQuery) this.chosenRow = null;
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
    const sequenced = this.#sequenced(payload);
    this.#payloadSequence = Math.max(this.#payloadSequence, sequenced.sequence ?? 0);
    this.#published = { query: payload.query.trim(), phase: sequenced.phase };
    void publishSearchPanel(sequenced).catch((error) => {
      console.error('Failed to update search panel', error);
      this.#lastSignature = null;
    });
  }

  /**
   * A selection or status change republishes the same search: it keeps that search's sequence, which
   * result actions are bound to, and its phase, so later results of the search still apply.
   */
  #sequenced(payload: SearchPanelPayload): SearchPanelPayload {
    if (payload.sequence !== undefined) return payload;
    const query = payload.query.trim();
    return (query || this.scope) && this.#published?.query === query
      ? { ...payload, phase: payload.phase ?? this.#published.phase, sequence: this.#payloadSequence }
      : { ...payload, sequence: ++this.#payloadSequence };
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

  /** Follow the open-window list for as long as the bar lives; returns the release. */
  followWindows(): () => void {
    const feed = stateFeed('taskbar-windows');
    const stop = feed.onSnapshot((snapshot) => {
      this.openWindows = snapshot.windows.map(normalizeTaskbarWindow);
    });
    const release = feed.start();
    return () => {
      stop();
      release();
    };
  }

  applySettings(settings: ShellSettings) {
    this.mode = searchModeFromSettings(settings.ui.searchMode);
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

  /** `search query <text>` (CLI) or "search for ..." (voice): opens centered Search with the text typed in. UI navigation only. */
  prefillFromRequest = async (query: string) => {
    await this.openCentered({ publishCurrentPayload: false });
    this.#applyQuery(query);
  };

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

  /** Escape, the toggle and the close button play the exit; `activation` (a result or action ran) hides at once. */
  close = async (reason?: SearchHideReason) => {
    this.#resetActiveState();
    this.#clearOpenState();
    await publishSearchPanel({
      query: '',
      results: [],
      selectedIndex: 0,
      statusMessage: 'Search is ready',
      sequence: ++this.#payloadSequence
    }).catch(() => undefined);
    await hideSearchPanel(reason).catch((error) => {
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
    this.#published = null;
    this.#anchor = null;
    this.#lastSignature = null;
  }

  #resetActiveState() {
    this.runner.cleanup();
    this.query = '';
    this.#draft = '';
    this.setResults([], '');
    this.resultsSequence = 0;
    this.scope = null;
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
    const searches = Boolean(request.query || this.scope);
    this.status = searches ? 'Searching...' : 'Search is ready';
    if (!request.query) {
      this.setResults([], '');
      this.chosenRow = null;
    } else if (normalizedChanged) {
      // Stale-while-revalidate: keep the previous rows until the first non-typing payload of this search.
      this.chosenRow = null;
    }
    this.runner.applyStreamedSelection(true);
    this.selectedIndex = Math.min(this.selectedIndex, Math.max(this.results.length - 1, 0));
    this.openConfigured({ publishCurrentPayload: false });
    this.queuePublish({
      query: request.query,
      results: request.query ? this.results : [],
      selectedIndex: this.selectedIndex,
      statusMessage: this.status,
      presentation: this.presentation,
      phase: searches ? 'typing' : 'complete',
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
    this.scope = payload.scope ?? null;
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
    this.#chosenQuery = this.resultsQuery;
    if (this.selectedIndex !== index) {
      this.#setSelected(index);
      this.queuePublish();
    }
  };

  /** Rows still belong to an earlier query (stale-while-revalidate): nothing may act on them. */
  get resultsStale(): boolean {
    return this.resultsQuery !== this.query.trim();
  }

  activateFromPanel = (identity: SearchVisibleRowIdentity | string) => {
    if (this.resultsStale) return;
    const index = resolveVisibleSearchRowResultIndex(this.results, identity);
    const intent = typeof identity === 'object' ? identity?.intent : undefined;
    void this.activator.activate(index >= 0 ? this.results[index] : undefined, intent);
  };

  /** Ctrl+K in the panel chose an action: Rust runs it, the panel gets the answer. */
  runPanelAction = async (request: SearchActionRequest) => {
    if (this.resultsStale) {
      await replyToSearchAction(request.requestId, {
        outcome: 'refused',
        code: 'failed',
        message: 'Results are still updating'
      });
      return;
    }
    const response = await runSearchAction(request);
    await replyToSearchAction(request.requestId, response);
    if (response.outcome !== 'done') return;
    if (response.followUp) await this.activator.followUp(response.followUp);
    if (!response.closePanel) return;
    await this.close('activation');
  };

  #moveSelection(direction: 1 | -1) {
    const nextIndex = nextVisibleRowIndex(this.visibleRows, this.selectedVisibleIndex, direction);
    if (nextIndex >= 0) {
      this.#setSelected(this.visibleRows[nextIndex]?.resultIndex ?? this.selectedIndex);
      this.chosenRow = this.results[this.selectedIndex] ?? null;
      this.#chosenQuery = this.resultsQuery;
    }
    this.queuePublish();
  }

  applyKeyboardAction = (key: string): boolean => {
    const action = searchPanelKeyboardAction(key);
    if (action === 'selectNext') this.#moveSelection(1);
    else if (action === 'selectPrevious') this.#moveSelection(-1);
    else if (action === 'activate') {
      if (!this.resultsStale) void this.activator.activate(this.selectedVisibleResult);
    }
    else if (action === 'close') void this.close();
    else return false;
    return true;
  };
}
