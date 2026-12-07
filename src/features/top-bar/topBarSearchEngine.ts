import {
  searchEngine,
  searchEngineProgressToPanelPayload,
  searchEngineResponseToPanelPayload,
  type SearchEngineResponse,
  type SearchProgressPayload,
  type SearchProviderTiming
} from '../../lib/searchEngine';
import type { SearchScopeHint } from '../../ipc/bindings.js';
import type { SearchPanelPayload, SearchPanelResult } from '../../lib/searchPanel';
import type { TaskbarWindow } from '../../lib/taskbarWindows';
import {
  clearLatestSearchQuery,
  createLatestSearchQueryController,
  nextProgressiveSearchResultSet,
  shouldApplySearchEngineResponse,
  shouldRetrySearchAfterProviderCacheWarm,
  shouldRetrySearchFreshness,
  streamedSearchSelection,
  type SearchEngineQueryRequestState
} from '../search/searchUxState';

const PROVIDER_CACHE_RETRY_DELAY_MS = 220;
const PROVIDER_CACHE_RETRY_LIMIT = 8;
const FRESHNESS_RETRY_DELAY_MS = 180;

type Request = { query: string; sequence: number };

/** The slice of the search controller the engine runner reads and updates. */
export interface SearchEngineHost {
  query: string;
  results: SearchPanelResult[];
  resultsQuery: string;
  resultsSequence: number;
  readonly scope: SearchScopeHint | null;
  status: string;
  selectedIndex: number;
  presentation: 'anchored' | 'centered';
  chosenRow: SearchPanelResult | null;
  openWindows: TaskbarWindow[];
  setResults(results: SearchPanelResult[], resultsQuery: string): void;
  currentPayload(): SearchPanelPayload;
  queuePublish(payload?: SearchPanelPayload): void;
}

/** Runs queries against the Rust search engine: latest-wins sequencing, progressive results and retries. */
export class SearchEngineRunner {
  // Seeded from the clock: a reloaded webview must not restart below the backend's latest sequence
  // (the backend treats lower sequences as superseded). ~1.7e12 is well inside the u64 / JS-safe range.
  readonly queries = createLatestSearchQueryController(Date.now());
  #engineTimer: number | null = null;
  #freshnessTimer: number | null = null;
  #freshnessRetriedQuery = '';
  #cacheRetryTimer: number | null = null;
  #cacheRetryQuery = '';
  #cacheRetryAttempts = 0;
  readonly #host: SearchEngineHost;

  constructor(host: SearchEngineHost) {
    this.#host = host;
  }

  // ---- timers ------------------------------------------------------------------------------

  cancelEngineTimer() {
    if (this.#engineTimer !== null) {
      window.clearTimeout(this.#engineTimer);
      this.#engineTimer = null;
    }
  }

  cancelFreshnessRetry() {
    if (this.#freshnessTimer !== null) {
      window.clearTimeout(this.#freshnessTimer);
      this.#freshnessTimer = null;
    }
  }

  cancelProviderCacheRetry() {
    if (this.#cacheRetryTimer !== null) {
      window.clearTimeout(this.#cacheRetryTimer);
      this.#cacheRetryTimer = null;
    }
  }

  resetProviderCacheRetry() {
    this.cancelProviderCacheRetry();
    this.#cacheRetryQuery = '';
    this.#cacheRetryAttempts = 0;
  }

  resetFreshnessRetried() {
    this.#freshnessRetriedQuery = '';
  }

  invalidateResponses() {
    clearLatestSearchQuery(this.queries);
  }

  /** Cancel timers and retire in-flight responses (search closed or superseded). */
  cleanup() {
    this.cancelEngineTimer();
    this.cancelFreshnessRetry();
    this.resetProviderCacheRetry();
    this.invalidateResponses();
  }

  /** A newer draft replaces whatever the previous query still had pending. */
  cancelSuperseded() {
    this.cancelEngineTimer();
    this.cancelFreshnessRetry();
    this.cancelProviderCacheRetry();
    this.invalidateResponses();
  }

  dispose() {
    this.cancelEngineTimer();
    this.cancelFreshnessRetry();
    this.cancelProviderCacheRetry();
  }

  // ---- execution ---------------------------------------------------------------------------

  schedule(query: string, existingRequest?: Request | null) {
    const host = this.#host;
    this.cancelEngineTimer();
    if (!query.trim() && !host.scope) {
      host.setResults([], '');
      host.status = 'Search is ready';
      host.queuePublish();
      return null;
    }
    const request = existingRequest ?? this.queries.next(query);
    host.status = 'Searching...';
    this.#engineTimer = window.setTimeout(() => {
      this.#engineTimer = null;
      void this.load(request);
    }, 0);
    return request;
  }

  /** Start running a request whose typing state was already published. */
  startImmediate(request: SearchEngineQueryRequestState) {
    const host = this.#host;
    if (!shouldApplySearchEngineResponse(request, host.query, this.queries.currentSequence())) return;
    // An empty query still lists a scope of its own (the whole clipboard history).
    if (!request.query && !host.scope) {
      this.cancelFreshnessRetry();
      this.resetProviderCacheRetry();
      return;
    }
    host.queuePublish({
      query: host.query.trim(),
      results: host.results,
      selectedIndex: host.selectedIndex,
      statusMessage: host.status,
      presentation: host.presentation,
      phase: 'typing',
      sequence: request.sequence
    });
    this.#scheduleFreshnessRetry(request);
    void this.load(request);
  }

  #scheduleFreshnessRetry(request: Request) {
    const host = this.#host;
    this.cancelFreshnessRetry();
    this.#freshnessTimer = window.setTimeout(() => {
      this.#freshnessTimer = null;
      if (
        this.#freshnessRetriedQuery === request.query ||
        !shouldRetrySearchFreshness(host.query, host.resultsQuery, host.status, request.sequence, this.queries.currentSequence())
      ) {
        return;
      }
      this.#freshnessRetriedQuery = request.query;
      this.schedule(host.query);
    }, FRESHNESS_RETRY_DELAY_MS);
  }

  #scheduleProviderCacheRetry(request: Request, providerTimings: SearchProviderTiming[] | undefined) {
    const host = this.#host;
    const shouldRetry = shouldRetrySearchAfterProviderCacheWarm(
      request,
      host.query,
      this.queries.currentSequence(),
      providerTimings ?? []
    );
    if (!shouldRetry) {
      if (request.query.trim() === this.#cacheRetryQuery) this.resetProviderCacheRetry();
      return;
    }
    const normalizedQuery = request.query.trim();
    if (this.#cacheRetryQuery !== normalizedQuery) {
      this.#cacheRetryQuery = normalizedQuery;
      this.#cacheRetryAttempts = 0;
    }
    if (this.#cacheRetryAttempts >= PROVIDER_CACHE_RETRY_LIMIT || this.#cacheRetryTimer !== null) return;
    this.#cacheRetryAttempts += 1;
    this.#cacheRetryTimer = window.setTimeout(() => {
      this.#cacheRetryTimer = null;
      if (!shouldApplySearchEngineResponse(request, host.query, this.queries.currentSequence())) return;
      this.schedule(host.query);
    }, PROVIDER_CACHE_RETRY_DELAY_MS);
  }

  /** A failed search must not leave the previous query's rows on screen, inert. */
  #dropStaleRows(query: string) {
    const host = this.#host;
    if (host.resultsQuery === query.trim()) return;
    host.setResults([], '');
    host.selectedIndex = 0;
    host.chosenRow = null;
  }

  applyStreamedSelection(interim: boolean) {
    const host = this.#host;
    const selection = streamedSearchSelection(host.results, host.chosenRow, interim);
    host.selectedIndex = selection.index;
    if (!selection.chosen) host.chosenRow = null;
  }

  applyProgress(payload: SearchProgressPayload) {
    const host = this.#host;
    if (!this.queries.shouldApply({ query: payload.query, sequence: payload.sequence }, host.query)) return;
    const nextPayload = searchEngineProgressToPanelPayload(payload, host.selectedIndex, host.presentation);
    if (payload.phase === 'error' && nextPayload.results.length === 0) this.#dropStaleRows(payload.query);
    const nextResultSet = nextProgressiveSearchResultSet(
      { query: host.resultsQuery, results: host.results },
      { query: payload.query, phase: payload.phase, results: nextPayload.results }
    );
    host.setResults(nextResultSet.results, nextResultSet.query);
    if (payload.phase !== 'typing') host.resultsSequence = payload.sequence;
    this.applyStreamedSelection(payload.phase !== 'complete');
    host.status = nextPayload.statusMessage;
    host.queuePublish({ ...nextPayload, results: host.results, selectedIndex: host.selectedIndex });
    this.#scheduleProviderCacheRetry({ query: payload.query, sequence: payload.sequence }, payload.providerTimings);
  }

  async load(request: Request) {
    const host = this.#host;
    try {
      const response: SearchEngineResponse = await searchEngine({
        query: request.query,
        sequence: request.sequence,
        limit: 50,
        presentation: host.presentation,
        context: {
          openWindows: host.openWindows.map((window) => ({
            id: String(window.hwnd),
            title: window.title,
            appName: window.processName,
            iconUrl: window.iconUrl
          })),
          ...(host.scope ? { scope: host.scope } : {})
        }
      });
      // A request the worker abandoned has no rows; the newer request's own payloads own the list.
      if (response.superseded) return;
      if (!shouldApplySearchEngineResponse(
        { query: response.query, sequence: response.sequence },
        host.query,
        this.queries.currentSequence()
      )) {
        return;
      }
      const payload = searchEngineResponseToPanelPayload(response, host.selectedIndex, host.presentation);
      host.setResults(payload.results, response.query);
      host.resultsSequence = response.sequence;
      this.applyStreamedSelection(false);
      host.status = payload.statusMessage;
      host.queuePublish({ ...payload, selectedIndex: host.selectedIndex, phase: 'complete', sequence: response.sequence });
      this.#scheduleProviderCacheRetry({ query: response.query, sequence: response.sequence }, response.providerTimings);
    } catch (error) {
      if (!this.queries.shouldApply(request, host.query)) return;
      console.error('Failed to search apps, settings, and files', error);
      this.#dropStaleRows(request.query);
      host.status = 'Search unavailable';
      host.queuePublish({ ...host.currentPayload(), phase: 'error', sequence: request.sequence });
    }
  }
}
