// News state of one island panel window. Rust owns the saved `news` section (weights, follows, hidden outlets, read ids and
// reader options, read from the `ui-state` feed the panel already follows) and every network call (`news_feed`,
// `news_article`, `news_image`, `news_open_original`, `news_copy_link`). This class keeps what a panel needs between
// paints: the parsed section with the changes not yet confirmed, an in-memory feed, article and image cache (never
// persisted; blob URLs are revoked on release) and the toast. Writes go through `save_news_state` only: serialized one at a
// time, coalesced for 500 ms, revision-checked, with a re-read and retry on Stale. The panel has no generic writer.
import { createSubscriber } from 'svelte/reactivity';
import { IPC_COMMANDS } from '../../ipc/commands';
import { invoke } from '../../ipc/invoke';
import { newsImage } from '../../ipc/rawCommands';
import { uiState } from '../../lib/uiState';
import {
  MAX_CUSTOM_OUTLETS,
  MAX_CUSTOM_URL_CHARS,
  NEWS_TOPIC_LABELS,
  freshNewsState,
  isNewsTopicId,
  pruneRead,
  storyMs,
  parseNewsState,
  type NewsCustomOutlet,
  type NewsFeed,
  type NewsOutlet,
  type NewsState,
  type NewsStory
} from '../../features/island/newsModel';
import {
  applySignal,
  dismissSuggestion,
  followTopic,
  forgetReading,
  hideOutlet,
  markRead,
  rankForYou,
  setLearning,
  showOutlet,
  signalForDwell,
  suggestedTopics,
  unfollowTopic,
  FOR_YOU_LIMIT,
  type NewsSignal,
  type RankedStory
} from '../../features/island/newsRank';
import {
  addOutletErrorKind,
  errorKind,
  feedState,
  isStale,
  pinRanking,
  pinThrough,
  readNewsArticle,
  readNewsFeed,
  readNewsOutlet,
  removeOutletErrorKind,
  shownOutletName,
  sniffImageType,
  type AddOutletErrorKind,
  type NewsArticle,
  type NewsErrorKind,
  type NewsFeedState,
  type RemoveOutletErrorKind
} from './newsView';
import { FRESH_MS, REFRESH_MS } from './weatherController.svelte';

export type NewsFailure = NewsErrorKind;
export type NewsChange = (state: NewsState) => NewsState;

export interface NewsToast {
  id: number;
  message: string;
  /** The exact state to restore with a revision-checked save; null for a toast without Undo. */
  undo: NewsState | null;
  /** An Undo that is not a state restore (re-adding or removing a custom outlet); `undo()` runs it. Null otherwise. */
  undoCall: (() => void) | null;
}

/** The result of `addOutlet`: the outlet Rust stored, or why it was refused. */
export type AddOutletResult = { ok: true; outlet: NewsOutlet } | { ok: false; kind: AddOutletErrorKind };
/** The result of `removeOutlet`. */
export type RemoveOutletResult = { ok: true } | { ok: false; kind: RemoveOutletErrorKind };

export type ArticleStatus = 'loading' | 'ok' | 'paywall' | 'unsupported' | 'error';
export interface ArticleView {
  storyId: string;
  status: ArticleStatus;
  article: NewsArticle | null;
  error: NewsFailure | null;
}

/** Rapid feedback within this window is one write. */
export const SAVE_COALESCE_MS = 500;
export const TOAST_MS = 6000;
const STALE_RETRIES = 3;
const MAX_ARTICLES = 20;
const MAX_IMAGES = 120;
const IMAGE_CONCURRENCY = 4;

type Section = { revision: number; value: unknown } | null;
type ImageEntry = { url: string } | { failed: true };

/**
 * The payload of `save_news_state`: the state without `customOutlets`. Rust keeps the saved list whatever is sent, so
 * omitting the key means a save never adds `customOutlets: []` to a section that lacked it (Undo restores the exact state).
 */
function withoutCustomOutlets(state: NewsState): Omit<NewsState, 'customOutlets'> {
  const { customOutlets: _list, ...rest } = state;
  return rest;
}

/** `state` without an outlet's saved entry, weight and hidden flag. */
function withoutOutlet(state: NewsState, id: string): NewsState {
  const { [id]: _removed, ...outlets } = state.outlets;
  return {
    ...state,
    outlets,
    hiddenOutlets: state.hiddenOutlets.filter((hidden) => hidden !== id),
    customOutlets: state.customOutlets.filter((entry) => entry.id !== id)
  };
}

export class NewsController {
  readonly #subscribe = createSubscriber((update) => uiState().subscribe(() => update()));

  // ---------------------------------------------------------------------------------------------- saved state
  #optimistic = $state.raw<{ value: NewsState; revision: number | null } | null>(null);
  /** Changes applied locally and not yet confirmed by a successful save (oldest first). */
  #changes: NewsChange[] = [];
  /** The state a failed save left on screen: later saves build on it, not on Rust's older value. */
  #failedBase: NewsState | null = null;
  #lastRevision = 0;
  /** The last save Rust confirmed: its value and revision (the base while the ui-state feed lags behind it). */
  #confirmed: { value: NewsState; revision: number } | null = null;
  #queue: Promise<unknown> = Promise.resolve();
  #coalesce: ReturnType<typeof setTimeout> | null = null;
  #flushing = false;

  /** Wall clock of the last paint tick (ages, "Updated 12:40"). */
  now = $state(Date.now());
  /** The clock the ranking uses: set when a feed arrives and on open, so rows never reshuffle on a clock tick. */
  #rankAt = $state(Date.now());

  #section(): Section {
    this.#subscribe();
    const section = uiState().section('news') as Section;
    return section && typeof section.revision === 'number' ? section : null;
  }

  #parse(value: unknown): NewsState {
    // Rust validated the section; the renderer only re-checks its shape. A value that fails stays the default (never repaired).
    return parseNewsState(value, undefined, Date.now() + 2 * 86_400_000) ?? freshNewsState();
  }

  /** The saved state: the unconfirmed local copy until the feed carries it, else what Rust holds. */
  readonly state = $derived.by((): NewsState => {
    const section = this.#section();
    const optimistic = this.#optimistic;
    if (optimistic && (optimistic.revision === null || (section?.revision ?? 0) < optimistic.revision)) return optimistic.value;
    return section && section.value !== null && section.value !== undefined ? this.#parse(section.value) : freshNewsState();
  });

  /** True once Rust's first ui-state snapshot has arrived; before that `state` is only the default and nothing is saved. */
  get loaded(): boolean {
    this.#subscribe();
    return uiState().snapshot !== null;
  }

  #whenLoaded(): Promise<void> {
    if (uiState().snapshot) return Promise.resolve();
    return new Promise((resolve) => {
      const stop = uiState().subscribe(() => {
        if (!uiState().snapshot) return;
        stop();
        resolve();
      });
    });
  }

  /** Resolves after the next ui-state update or `ms`, whichever is first (the Stale re-read waits for the newer section). */
  #nextUpdate(ms: number): Promise<void> {
    return new Promise((resolve) => {
      let timer: ReturnType<typeof setTimeout> | null = null;
      const stop = uiState().subscribe(() => done());
      function done() {
        if (timer !== null) clearTimeout(timer);
        stop();
        resolve();
      }
      timer = setTimeout(done, ms);
    });
  }

  /**
   * Applies a change to the shown state at once and queues one coalesced save. `change` is re-applied to the newest saved
   * state when the save runs, so a change made from another window is not lost (the Stale rule).
   */
  update(change: NewsChange): void {
    const base = this.state;
    const next = change(base);
    if (next === base) return;
    this.#changes.push(change);
    this.#optimistic = { value: next, revision: null };
    if (this.#coalesce === null && !this.#flushing) this.#coalesce = setTimeout(() => void this.flush(), SAVE_COALESCE_MS);
  }

  /** Saves any pending change now. Resolves when the save queue is empty. */
  flush(): Promise<void> {
    if (this.#coalesce !== null) {
      clearTimeout(this.#coalesce);
      this.#coalesce = null;
    }
    if (this.#changes.length === 0) return this.#queue.then(() => undefined);
    const run = this.#queue.then(() => this.#save());
    this.#queue = run.catch(() => undefined);
    return run;
  }

  async #save(): Promise<void> {
    await this.#whenLoaded();
    this.#flushing = true;
    try {
      for (let attempt = 0; this.#changes.length > 0; attempt += 1) {
        const count = this.#changes.length;
        const section = this.#section();
        let saved = section && section.value !== null && section.value !== undefined ? this.#parse(section.value) : freshNewsState();
        // The feed can lag a save this window just confirmed: the expected revision below already passes, so build on the
        // confirmed value, not on the older section (that would silently drop the confirmed change).
        const confirmed = this.#confirmed;
        if (section && confirmed && section.revision < confirmed.revision) saved = confirmed.value;
        const base = this.#failedBase ?? saved;
        const applied = this.#changes.slice(0, count).reduce((state, change) => change(state), base);
        const next: NewsState = { ...applied, read: pruneRead(applied.read, Date.now()) };
        if (JSON.stringify(next) === JSON.stringify(saved)) {
          this.#changes.splice(0, count);
          this.#failedBase = null;
          this.#settle(next, section?.revision ?? null);
          continue;
        }
        const expectedRevision = section ? Math.max(section.revision, this.#lastRevision) : null;
        try {
          const revision = Number(await invoke(IPC_COMMANDS.saveNewsState, { value: withoutCustomOutlets(next), expectedRevision }));
          this.#lastRevision = Number.isFinite(revision) ? revision : this.#lastRevision;
          if (Number.isFinite(revision)) this.#confirmed = { value: next, revision };
          this.#changes.splice(0, count);
          this.#failedBase = null;
          this.#settle(next, Number.isFinite(revision) ? revision : null);
          attempt = -1;
        } catch (error) {
          if (isStale(error) && attempt < STALE_RETRIES) {
            // Another window wrote first: wait for its section, then re-apply the pending changes on top of it.
            await this.#nextUpdate(250);
            continue;
          }
          console.error('Island panel: news save failed', errorKind(error));
          // Keep the optimistic state for the session; later changes build on it.
          this.#failedBase = next;
          this.#changes.splice(0, count);
          this.#optimistic = { value: this.#changes.reduce((state, change) => change(state), this.#failedBase), revision: null };
          attempt = -1;
        }
      }
    } finally {
      this.#flushing = false;
    }
  }

  /** After a confirmed save: keep showing `value` until the feed carries `revision`, unless newer changes are pending. */
  #settle(value: NewsState, revision: number | null): void {
    if (this.#changes.length > 0) {
      this.#optimistic = { value: this.#changes.reduce((state, change) => change(state), value), revision: null };
    } else {
      this.#optimistic = { value, revision };
    }
  }

  // ---------------------------------------------------------------------------------------------- actions with a toast
  toast = $state.raw<NewsToast | null>(null);
  /** The polite live region text ("Stories updated", "Opened ...", "Back to News"). */
  announcement = $state('');
  #toastTimer: ReturnType<typeof setTimeout> | null = null;
  #nextToast = 0;

  /** Shows one toast (a new one replaces the old). `undo` is the exact state to restore. */
  showToast(message: string, undo: NewsState | null = null, undoCall: (() => void) | null = null): void {
    this.#clearToastTimer();
    this.toast = { id: ++this.#nextToast, message, undo, undoCall };
    this.#toastTimer = setTimeout(() => this.dismissToast(), TOAST_MS);
  }

  dismissToast(): void {
    this.#clearToastTimer();
    this.toast = null;
  }

  /** Hover or focus on the toast holds it open; leaving restarts the 6 seconds. */
  pauseToast(): void {
    this.#clearToastTimer();
  }

  resumeToast(): void {
    if (!this.toast) return;
    this.#clearToastTimer();
    this.#toastTimer = setTimeout(() => this.dismissToast(), TOAST_MS);
  }

  #clearToastTimer() {
    if (this.#toastTimer !== null) clearTimeout(this.#toastTimer);
    this.#toastTimer = null;
  }

  /** Undo restores the exact previous state with a revision-checked save, and clears the toast. */
  undo(): void {
    const toast = this.toast;
    if (toast?.undoCall) {
      const call = toast.undoCall;
      this.dismissToast();
      call();
      this.announcement = 'Change undone';
      return;
    }
    if (!toast?.undo) return;
    const previous = toast.undo;
    this.dismissToast();
    this.update(() => previous);
    void this.flush();
    this.announcement = 'Change undone';
  }

  /** Applies `change` and shows a toast with Undo (the state before the change). A change that changes nothing shows no toast. */
  #act(message: string, change: NewsChange): void {
    const before = this.state;
    this.update(change);
    if (this.state === before) return;
    this.showToast(message, before);
    this.announcement = `${message}. Undo available`;
  }

  /** Keeps the rows up to and including the acted story in place while the rest re-rank. */
  #pin(story: NewsStory) {
    this.#pinned = pinThrough(this.forYouRanked, story.clusterId || story.id);
  }

  topicName = (topic: string): string => (isNewsTopicId(topic) ? NEWS_TOPIC_LABELS[topic] : topic);

  moreLike(story: NewsStory): void {
    this.#pin(story);
    this.#act(`More stories about ${this.topicName(story.topic)}`, (state) => applySignal(state, 'more', story.topic, story.outletId, Date.now()));
  }

  fewerLike(story: NewsStory): void {
    this.#pin(story);
    this.#act(`Fewer stories about ${this.topicName(story.topic)}`, (state) => applySignal(state, 'fewer', story.topic, story.outletId, Date.now()));
  }

  hideOutlet(outletId: string): void {
    this.#act(`Hidden: ${this.outletName(outletId)}`, (state) => hideOutlet(state, outletId));
  }

  showOutlet(outletId: string): void {
    this.update((state) => showOutlet(state, outletId));
  }

  // ---------------------------------------------------------------------------------------------- custom outlets (P3-B)
  /** True while a `news_add_outlet` call is running (it can take several seconds; one add at a time). */
  addingOutlet = $state(false);
  #removing = new Set<string>();

  /** The user-added outlets saved in the `news` section, in the order they were added. */
  get customOutlets(): readonly NewsCustomOutlet[] {
    return this.state.customOutlets;
  }

  /** False once five outlets are saved (the Add field is disabled). */
  get canAddOutlet(): boolean {
    return this.state.customOutlets.length < MAX_CUSTOM_OUTLETS;
  }

  /** Whether `id` is a user-added outlet (removable). */
  isCustomOutlet(id: string): boolean {
    return this.state.customOutlets.some((entry) => entry.id === id);
  }

  /**
   * Adds the feed the user typed. Rust does the real validation and fetch (https, port 443, public addresses only, a
   * parseable feed, at most five, no duplicates); the renderer only skips a round trip it can already refuse. Resolves
   * with the stored outlet or an error kind; never throws. On success: a toast with Undo (removes it again) and a forced
   * refresh so its stories appear. One add runs at a time (`busy`).
   */
  async addOutlet(rawUrl: string, options: { quiet?: boolean } = {}): Promise<AddOutletResult> {
    const url = rawUrl.trim();
    if (this.addingOutlet) return { ok: false, kind: 'busy' };
    if (!/^https:\/\//i.test(url) || url.length > MAX_CUSTOM_URL_CHARS || /\s/.test(url)) return { ok: false, kind: 'invalidUrl' };
    const saved = this.state.customOutlets;
    if (saved.length >= MAX_CUSTOM_OUTLETS) return { ok: false, kind: 'tooMany' };
    if (saved.some((entry) => entry.feedUrl === url)) return { ok: false, kind: 'duplicate' };
    this.addingOutlet = true;
    try {
      const value = await invoke(IPC_COMMANDS.newsAddOutlet, { feedUrl: url });
      const outlet = readNewsOutlet(value);
      this.#refetch();
      if (!outlet) {
        console.error('Island panel: the added news outlet was malformed');
        return { ok: false, kind: 'failed' };
      }
      if (!options.quiet) {
        this.showToast(`Added ${outlet.name}`, null, () => void this.removeOutlet(outlet.id, { undoable: false }));
        this.announcement = `Added ${outlet.name}. Undo available`;
      }
      return { ok: true, outlet };
    } catch (error: unknown) {
      const kind = addOutletErrorKind(error);
      console.error('Island panel: news add outlet failed', kind);
      return { ok: false, kind };
    } finally {
      this.addingOutlet = false;
    }
  }

  /**
   * Removes a user-added outlet (its saved entry, learned weight and hidden flag; Rust clears its caches). A toast with
   * Undo follows unless `undoable` is false: Undo adds the same address again (a new fetch, the same id) and puts the
   * outlet's weight and hidden flag back. A failed re-add says so and leaves nothing half done.
   */
  async removeOutlet(id: string, options: { undoable?: boolean } = {}): Promise<RemoveOutletResult> {
    const entry = this.state.customOutlets.find((candidate) => candidate.id === id);
    if (!entry) return { ok: false, kind: 'notFound' };
    if (this.#removing.has(id)) return { ok: false, kind: 'failed' };
    const before = this.state;
    this.#removing.add(id);
    try {
      // Pending changes (a hide or a weight of this outlet) are saved first, so none is left to fail validation afterwards.
      await this.flush();
      await invoke(IPC_COMMANDS.newsRemoveOutlet, { outletId: id });
    } catch (error: unknown) {
      const kind = removeOutletErrorKind(error);
      console.error('Island panel: news remove outlet failed', kind);
      return { ok: false, kind };
    } finally {
      this.#removing.delete(id);
    }
    // A state a failed save left on screen may still name the outlet: Rust would now reject it.
    if (this.#failedBase) this.#failedBase = withoutOutlet(this.#failedBase, id);
    this.#refetch();
    if (options.undoable !== false) {
      const shown = shownOutletName(entry.name, entry.feedUrl);
      this.showToast(`Removed ${shown}`, null, () => void this.#restoreOutlet(entry, before));
      this.announcement = `Removed ${shown}. Undo available`;
    }
    return { ok: true };
  }

  async #restoreOutlet(entry: NewsCustomOutlet, before: NewsState): Promise<void> {
    const result = await this.addOutlet(entry.feedUrl, { quiet: true });
    if (!result.ok && result.kind !== 'duplicate') {
      this.showToast(`Could not restore ${shownOutletName(entry.name, entry.feedUrl)}`);
      return;
    }
    const weight = before.outlets[entry.id];
    const wasHidden = before.hiddenOutlets.includes(entry.id);
    this.update((state) => {
      const outlets = weight && !state.outlets[entry.id] ? { ...state.outlets, [entry.id]: weight } : state.outlets;
      const hiddenOutlets = wasHidden && !state.hiddenOutlets.includes(entry.id) ? [...state.hiddenOutlets, entry.id] : state.hiddenOutlets;
      return outlets === state.outlets && hiddenOutlets === state.hiddenOutlets ? state : { ...state, outlets, hiddenOutlets };
    });
    this.announcement = `Restored ${shownOutletName(entry.name, entry.feedUrl)}`;
  }

  /** Asks Rust for a fresh feed right away (the outlet list changed): not subject to the one-second refresh guard. */
  #refetch(): void {
    this.#lastForce = 0;
    this.ensure(true, false);
  }

  /** Empty state "Show all sources". */
  showAllSources(): void {
    this.update((state) => (state.hiddenOutlets.length === 0 ? state : { ...state, hiddenOutlets: [] }));
  }

  follow(topic: string): void {
    this.#act(`Following ${this.topicName(topic)}`, (state) => followTopic(state, topic));
  }

  unfollow(topic: string): void {
    this.#act(`Unfollowed ${this.topicName(topic)}`, (state) => unfollowTopic(state, topic));
  }

  dismissSuggestion(topic: string): void {
    this.update((state) => dismissSuggestion(state, topic, Date.now()));
  }

  setLearning(on: boolean): void {
    this.update((state) => setLearning(state, on));
  }

  /** Forget my reading: clears weights, read and dismissed; keeps follows, mutes, hidden outlets and reader options. */
  forget(): void {
    this.#act('Reading history forgotten', (state) => forgetReading(state));
  }

  setReader(reader: Partial<NewsState['reader']>): void {
    this.update((state) => ({ ...state, reader: { ...state.reader, ...reader } }));
  }

  /** A row opened (P1 click or P2 reader): the open signal and the read mark. Signals are ignored while learning is paused. */
  recordOpen(story: NewsStory): void {
    this.update((state) => markRead(applySignal(state, 'open', story.topic, story.outletId, Date.now()), story.id, Date.now()));
  }

  /** Marks a story read without a learning signal (a reader closing: its dwell signal is sent by `closeReader`). */
  markRead(story: NewsStory): void {
    this.update((state) => markRead(state, story.id, Date.now()));
  }

  readonly readIds = $derived(new Set(this.state.read.map((entry) => entry.id)));

  isRead(id: string): boolean {
    return this.readIds.has(id);
  }

  readonly suggested = $derived.by(() => suggestedTopics(this.state, this.now));

  // ---------------------------------------------------------------------------------------------- feed
  feed = $state.raw<NewsFeed | null>(null);
  /** Date.now() of the feed in hand (the 10 minute freshness rule). */
  receivedAt = $state(0);
  loading = $state(false);
  error = $state<NewsFailure | null>(null);
  #feedRequest = 0;
  #lastForce = 0;

  readonly status: NewsFeedState = $derived(feedState({ feed: this.feed, loading: this.loading, error: this.error, state: this.state }));
  /** Updated time shown in the header and the offline banner: the feed's own fetch time. */
  readonly updatedMs: number | null = $derived(this.feed?.fetchedAtMs ?? (this.feed ? this.receivedAt : null));
  readonly outlets: readonly NewsOutlet[] = $derived(this.feed?.outlets ?? []);
  readonly failedOutlets: readonly string[] = $derived(this.feed?.failedOutlets ?? []);
  readonly localRegion: string | null = $derived(this.feed?.localRegion ?? null);
  readonly stories: readonly NewsStory[] = $derived(this.feed?.stories ?? []);

  outlet(id: string): NewsOutlet | null {
    return this.outlets.find((outlet) => outlet.id === id) ?? null;
  }

  outletName(id: string): string {
    return this.outlet(id)?.name ?? this.stories.find((story) => story.outletId === id)?.outletName ?? id;
  }

  /** The feed, from the cache when fresh. `force` is Refresh / Retry. */
  ensure(force = false, announce = force): void {
    const now = Date.now();
    if (!force && this.loading) return;
    if (!force && this.feed && !this.error && !this.feed.stale && now - this.receivedAt < FRESH_MS) return;
    // Rust honours a forced refresh at most once a minute and returns its cache otherwise; do not even ask sooner.
    if (force && this.feed && !this.error && now - this.#lastForce < 1000) return;
    if (force) this.#lastForce = now;
    const request = ++this.#feedRequest;
    this.loading = true;
    invoke(IPC_COMMANDS.newsFeed, { force })
      .then((value: unknown) => {
        if (request !== this.#feedRequest) return;
        const feed = readNewsFeed(value);
        this.loading = false;
        if (!feed) {
          console.error('Island panel: the news feed was malformed');
          this.error = 'badResponse';
          return;
        }
        const first = this.feed === null;
        this.feed = feed;
        this.receivedAt = Date.now();
        this.error = null;
        this.#rankAt = this.receivedAt;
        this.#pinned = [];
        if (!first && announce) this.announcement = 'Stories updated';
      })
      .catch((error: unknown) => {
        if (request !== this.#feedRequest) return;
        this.loading = false;
        this.error = errorKind(error);
      });
  }

  /** Manual Refresh (or the banner's Retry, or Try again). */
  refresh(): void {
    this.ensure(true);
  }

  /** Header "Updating..." state: a fetch is running. */
  get refreshing(): boolean {
    return this.loading;
  }

  tick(): void {
    this.now = Date.now();
  }

  /**
   * Starts the tab's timers: fetch now unless the feed is fresh, the clock every 30 s and a refresh every 15 minutes.
   * Call it only while the panel is open on the News tab; call the returned function when either stops (no background
   * refresh, no prefetch).
   */
  start(): () => void {
    this.tick();
    this.#rankAt = Date.now();
    if (this.#released) {
      this.#released = false;
      this.imageEpoch += 1;
    }
    this.ensure(false);
    const clock = setInterval(() => this.tick(), 30_000);
    const refresh = setInterval(() => this.ensure(false), REFRESH_MS);
    return () => {
      clearInterval(clock);
      clearInterval(refresh);
    };
  }

  // ---------------------------------------------------------------------------------------------- For you
  #pinned = $state.raw<string[]>([]);

  /** The ranking over the feed and the saved state, before pinning. */
  readonly forYouRanked: RankedStory[] = $derived(rankForYou(this.stories, this.state, this.#rankAt, { limit: FOR_YOU_LIMIT }));

  /** For you with the rows through the acted one pinned in place (plan 3.7). The Home block uses `buildHome` in newsView. */
  readonly forYou: RankedStory[] = $derived(pinRanking(this.forYouRanked, this.#pinned));

  /** Forget the pinned order (a section switch, a refresh). */
  clearPin(): void {
    if (this.#pinned.length) this.#pinned = [];
  }

  /** The ranking clock, for `buildHome` and the other pure helpers. */
  get rankAt(): number {
    return this.#rankAt;
  }

  // ---------------------------------------------------------------------------------------------- images
  #images = $state.raw<Record<string, ImageEntry>>({});
  #imageQueue: string[] = [];
  #imagesActive = 0;
  #imagesStarted = new Set<string>();
  #released = false;

  /** The `blob:` URL of a loaded image, or null while loading, missing or failed. Pure read: start loads with `loadImage`. */
  imageUrl(id: string | null | undefined): string | null {
    if (!id) return null;
    const entry = this.#images[id];
    return entry && 'url' in entry ? entry.url : null;
  }

  imageFailed(id: string | null | undefined): boolean {
    return !!id && !!this.#images[id] && 'failed' in this.#images[id];
  }

  /** Starts loading an image (idempotent, at most 4 at a time). Call it from an effect or attachment, never from a template read. */
  loadImage(id: string | null | undefined): void {
    // Nothing loads while released (panel closed); `start()` resumes and bumps `imageEpoch` so mounted consumers ask again.
    if (!id || this.#released || this.#imagesStarted.has(id)) return;
    this.#imagesStarted.add(id);
    this.#imageQueue.push(id);
    this.#pumpImages();
  }

  /**
   * Reactive generation of the image cache: bumped when it is emptied (release), reopened (start) or an entry is evicted.
   * An image consumer reads it inside its load effect, so a consumer that stayed mounted asks for its image again.
   */
  imageEpoch = $state(0);
  /** Bumped by `release()`: an answer of an older generation is dropped (its bytes never become a URL). */
  #imageGeneration = 0;

  #pumpImages() {
    while (this.#imagesActive < IMAGE_CONCURRENCY && this.#imageQueue.length > 0) {
      const id = this.#imageQueue.shift() as string;
      const generation = this.#imageGeneration;
      this.#imagesActive += 1;
      newsImage(id)
        .then((bytes) => {
          if (generation !== this.#imageGeneration) return;
          const type = sniffImageType(bytes);
          if (!type) return this.#putImage(id, { failed: true });
          this.#putImage(id, { url: URL.createObjectURL(new Blob([bytes as BlobPart], { type })) });
        })
        .catch(() => {
          if (generation === this.#imageGeneration) this.#putImage(id, { failed: true });
        })
        .finally(() => {
          this.#imagesActive -= 1;
          this.#pumpImages();
        });
    }
  }

  #putImage(id: string, entry: ImageEntry) {
    const next = { ...this.#images, [id]: entry };
    const previous = this.#images[id];
    if (previous && 'url' in previous && previous !== entry) URL.revokeObjectURL(previous.url);
    const urls = Object.keys(next).filter((key) => 'url' in next[key]);
    // Bound memory: past the cap the oldest loaded images are revoked and may load again on demand.
    let evicted = false;
    for (const key of urls.slice(0, Math.max(0, urls.length - MAX_IMAGES))) {
      URL.revokeObjectURL((next[key] as { url: string }).url);
      delete next[key];
      this.#imagesStarted.delete(key);
      evicted = true;
    }
    this.#images = next;
    // A still-visible evicted image reloads through its effect.
    if (evicted) this.imageEpoch += 1;
  }

  #revokeImages() {
    for (const entry of Object.values(this.#images)) if ('url' in entry) URL.revokeObjectURL(entry.url);
    this.#images = {};
    this.#imagesStarted.clear();
    this.#imageQueue = [];
    this.#imageGeneration += 1;
  }

  // ---------------------------------------------------------------------------------------------- open original / copy link
  /** Opens the story in the default browser (Rust opens its cached link; the renderer never holds a URL). */
  openOriginal(story: NewsStory): void {
    invoke(IPC_COMMANDS.newsOpenOriginal, { storyId: story.id }).catch((error: unknown) => {
      console.error('Island panel: news open failed', errorKind(error));
      this.showToast('Could not open the page');
    });
  }

  copyLink(story: NewsStory): void {
    invoke(IPC_COMMANDS.newsCopyLink, { storyId: story.id })
      .then(() => this.showToast('Link copied'))
      .catch((error: unknown) => {
        console.error('Island panel: news copy failed', errorKind(error));
        this.showToast('Could not copy the link');
      });
  }

  // ---------------------------------------------------------------------------------------------- reader (P2)
  article = $state.raw<ArticleView | null>(null);
  /** The reader is open (the carousel ignores digit keys meanwhile). */
  get readerOpen(): boolean {
    return this.article !== null;
  }

  #articles = new Map<string, NewsArticle>();
  #articleRequest = 0;
  #readerStory: NewsStory | null = null;
  #dwellMs = 0;
  #dwellSince: number | null = null;
  #progress = 0;
  #dwellBound = false;

  #visible = () => typeof document === 'undefined' || (document.visibilityState === 'visible' && document.hasFocus());
  #dwellResume = () => {
    if (this.#readerStory && this.#dwellSince === null && this.#visible()) this.#dwellSince = Date.now();
  };
  #dwellPause = () => {
    if (this.#dwellSince !== null) this.#dwellMs += Date.now() - this.#dwellSince;
    this.#dwellSince = null;
  };
  #dwellSync = () => (this.#visible() ? this.#dwellResume() : this.#dwellPause());

  /** Opens the reader on a story: the open signal, the cached article or a fetch. */
  openReader(story: NewsStory): void {
    this.#readerStory = story;
    this.#dwellMs = 0;
    this.#dwellSince = null;
    this.#progress = 0;
    this.#dwellResume();
    if (!this.#dwellBound && typeof window !== 'undefined') {
      this.#dwellBound = true;
      window.addEventListener('focus', this.#dwellResume);
      window.addEventListener('blur', this.#dwellPause);
      document.addEventListener('visibilitychange', this.#dwellSync);
    }
    this.recordOpen(story);
    this.announcement = `Opened ${story.title}`;
    this.#loadArticle(story.id);
  }

  retryArticle(): void {
    const current = this.article;
    if (current) this.#loadArticle(current.storyId, true);
  }

  #loadArticle(storyId: string, force = false) {
    const cached = force ? undefined : this.#articles.get(storyId);
    if (cached) {
      this.article = { storyId, status: cached.status, article: cached, error: null };
      return;
    }
    const request = ++this.#articleRequest;
    this.article = { storyId, status: 'loading', article: null, error: null };
    invoke(IPC_COMMANDS.newsArticle, { storyId })
      .then((value: unknown) => {
        if (request !== this.#articleRequest) return;
        const article = readNewsArticle(value);
        if (!article) {
          console.error('Island panel: the news article was malformed');
          this.article = { storyId, status: 'error', article: null, error: 'badResponse' };
          return;
        }
        this.#articles.delete(storyId);
        this.#articles.set(storyId, article);
        for (const key of [...this.#articles.keys()].slice(0, Math.max(0, this.#articles.size - MAX_ARTICLES))) this.#articles.delete(key);
        this.article = { storyId, status: article.status, article, error: null };
      })
      .catch((error: unknown) => {
        if (request !== this.#articleRequest) return;
        this.article = { storyId, status: 'error', article: null, error: errorKind(error) };
      });
  }

  /** Scroll progress of the reader, 0..100 (the highest seen counts). */
  setReaderProgress(percent: number): void {
    if (Number.isFinite(percent)) this.#progress = Math.max(this.#progress, Math.min(100, Math.max(0, percent)));
  }

  /**
   * Closes the reader: sends the dwell signal once (measured while the reader was visible and the panel focused),
   * marks the story read and announces it. Returns the story that was open.
   */
  closeReader(): NewsStory | null {
    const story = this.#readerStory;
    this.#dwellPause();
    this.#articleRequest += 1;
    this.#readerStory = null;
    this.article = null;
    this.#unbindDwell();
    if (story) {
      const signal: NewsSignal | null = signalForDwell(this.#dwellMs / 1000, this.#progress);
      this.update((state) => {
        const learned = signal ? applySignal(state, signal, story.topic, story.outletId, Date.now()) : state;
        return markRead(learned, story.id, Date.now());
      });
      this.announcement = 'Back to News';
    }
    this.#dwellMs = 0;
    this.#progress = 0;
    return story;
  }

  #unbindDwell() {
    if (!this.#dwellBound || typeof window === 'undefined') return;
    this.#dwellBound = false;
    window.removeEventListener('focus', this.#dwellResume);
    window.removeEventListener('blur', this.#dwellPause);
    document.removeEventListener('visibilitychange', this.#dwellSync);
  }

  /** "More like this" / "Less like this" from the reader's end block. */
  readerMore(story: NewsStory): void {
    this.moreLike(story);
  }

  readerLess(story: NewsStory): void {
    this.fewerLike(story);
  }

  /** The next unread For you story (Up next), or null. */
  upNext(excludeId: string | null): NewsStory | null {
    for (const row of this.forYouRanked) {
      const story = row.story;
      if (story.id !== excludeId && !this.isRead(story.id)) return story;
    }
    return null;
  }

  // ---------------------------------------------------------------------------------------------- lifetime
  /**
   * Panel closed (or unmounted): flush a pending save, stop the toast, drop the reader and revoke every blob URL. The feed
   * and article caches stay (in memory only) so a quick reopen is instant; Rust drops its own cache after 30 minutes.
   */
  release(): void {
    void this.flush();
    this.dismissToast();
    this.#unbindDwell();
    this.#dwellSince = null;
    this.#readerStory = null;
    this.#articleRequest += 1;
    this.article = null;
    this.#pinned = [];
    this.#released = true;
    this.#revokeImages();
    this.imageEpoch += 1;
  }

  /** Helper for tests and the tab: the story with this id in the current feed. */
  story(id: string): NewsStory | null {
    return this.stories.find((story) => story.id === id) ?? null;
  }

  /** The publish time of a story for age text (a story without one is ancient). */
  storyTime = (story: NewsStory): number => storyMs(story);
}
