import { SvelteSet } from 'svelte/reactivity';
import type { SearchActionRequest, SearchHideReason, SearchScopeHint } from '../../ipc/bindings.js';
import {
  hideSearchPanel,
  isSearchPanelQueryPayload,
  publishSearchPanel,
  publishSearchPanelSelection,
  readCenteredSearchPanelSize,
  showCenteredSearchPanel,
  showSearchPanel,
  type SearchPanelPayload,
  type SearchPanelQueryPayload,
  type SearchPanelResult,
  type SearchPanelSelection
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

const PUBLISH_RETRY_DELAY_MS = 150;
/** Panel queries this soon after a close are relays that were already in flight, and are dropped. */
const CLOSE_STALE_QUERY_WINDOW_MS = 300;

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
  /** The last full payload handed to `queuePublish` (as the panel shows it) and its publish sequence. */
  #lastPayload: SearchPanelPayload | null = null;
  #lastSequence: number | null = null;
  /** Publishes still on their way to Rust: selection events queue behind them to keep their order. */
  #fullInflight: Promise<void> | null = null;
  #selectionInflight: Promise<void> | null = null;
  #publishToken = 0;
  #payloadSequence = 0;
  #published: Pick<SearchPanelPayload, 'query' | 'phase'> | null = null;
  #lastPanelInputSequence = 0;
  /** When the search last closed; panel queries arriving right after are late relays, not new typing. */
  #closedAt = Number.NEGATIVE_INFINITY;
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
    this.#lastPayload = payload;
    this.#lastSequence = sequenced.sequence ?? null;
    this.#send(sequenced, signature, ++this.#publishToken, true);
  }

  /**
   * Only the highlighted row changed (arrow keys, a pointer pick): the panel already shows these rows, so
   * a few bytes tell it which one is selected instead of republishing every row. Any other change (rows,
   * status, presentation, a publish that failed or none yet) takes the full path.
   */
  #publishSelection() {
    const last = this.#lastPayload;
    const row = this.results[this.selectedIndex];
    if (
      !this.open ||
      !last ||
      this.#lastSignature === null ||
      this.#lastSequence === null ||
      !row ||
      last.results !== this.results ||
      last.statusMessage !== this.status ||
      last.presentation !== this.presentation
    ) {
      this.queuePublish();
      return;
    }
    if (last.selectedIndex === this.selectedIndex) return;
    this.#lastPayload = { ...last, selectedIndex: this.selectedIndex };
    this.#lastSignature = searchPanelPayloadSignature(this.#lastPayload);
    const selection: SearchPanelSelection = {
      sequence: this.#lastSequence,
      index: this.selectedIndex,
      ...(row.recordKey ? { recordKey: row.recordKey } : {})
    };
    // Behind any publish still in flight, so the event cannot reach the panel before the rows it names.
    const sent = this.#after([this.#fullInflight, this.#selectionInflight], () => publishSearchPanelSelection(selection));
    this.#selectionInflight = this.#settle(sent, (settled) => {
      if (this.#selectionInflight === settled) this.#selectionInflight = null;
    });
    void sent.catch((error) => {
      console.error('Failed to publish search panel selection', error);
      // The panel may now disagree with the top bar: the next change republishes everything.
      this.#lastSignature = null;
    });
  }

  /** Runs `run` once every promise in `blockers` has settled; at once when none is pending. */
  #after(blockers: Array<Promise<void> | null>, run: () => Promise<void>): Promise<void> {
    const pending = blockers.filter((promise): promise is Promise<void> => promise !== null);
    return pending.length ? Promise.all(pending).then(run) : run();
  }

  /** A never-rejecting copy of `sent`; `release` runs when it settles so the caller can drop it. */
  #settle(sent: Promise<void>, release: (settled: Promise<void>) => void): Promise<void> {
    const settled: Promise<void> = sent.then(() => undefined, () => undefined);
    void settled.then(() => release(settled));
    return settled;
  }

  /** A failed publish of the latest payload is retried once; a superseded one is dropped. */
  #send(payload: SearchPanelPayload, signature: string, token: number, retry: boolean) {
    // Full publishes and selection events reach Rust in order (Rust emits after releasing its lock).
    const sent = this.#after([this.#fullInflight, this.#selectionInflight], () => publishSearchPanel(payload));
    this.#fullInflight = this.#settle(sent, (settled) => {
      if (this.#fullInflight === settled) this.#fullInflight = null;
    });
    void sent.then(() => {
      if (!retry && token === this.#publishToken) this.#lastSignature = signature;
    }, (error) => {
      console.error('Failed to update search panel', error);
      if (token !== this.#publishToken) return;
      this.#lastSignature = null;
      if (!retry) return;
      window.setTimeout(() => {
        if (token === this.#publishToken) this.#send(payload, signature, token, false);
      }, PUBLISH_RETRY_DELAY_MS);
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
    // Only a close the bar itself started: a relay the panel already sent may still be on its way here.
    this.#closedAt = Date.now();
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
    this.#publishToken += 1; // a pending publish retry must not outlive the open
    this.open = false;
    this.#published = null;
    this.#anchor = null;
    this.#lastSignature = null;
    this.#lastPayload = null;
    this.#lastSequence = null;
  }

  #resetActiveState() {
    this.#publishToken += 1;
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
    this.#publishToken += 1;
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
    // A relay queued or in flight when the bar closed the search must not reopen it with that query.
    if (!this.open && Date.now() - this.#closedAt < CLOSE_STALE_QUERY_WINDOW_MS) return;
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
      this.#publishSelection();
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
    this.#publishSelection();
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
