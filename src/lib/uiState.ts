/**
 * Renderer cache of the Rust-owned UI state (themes, UI preferences, taskbar
 * launcher order, top-bar control order). Rust is the authority
 * (`src-tauri/src/ui_state.rs`); this module only caches, orders and fans out.
 *
 * - **One feed.** Rust pushes the full snapshot over the `ui-state` state feed
 *   (`src/lib/stateFeed.svelte.ts`): the current one on subscribe, then one after
 *   every commit. Every change reaches each listener exactly once, in the window
 *   that saved too: the save result and the feed carry the same document
 *   `revision`, and anything not newer than what we hold is dropped.
 * - **Compare-and-swap writes.** A save names the section revision it was derived
 *   from; a loser gets an `IpcError` with code `stale` and is expected to
 *   reload (`load()`), never to overwrite.
 * - **localStorage is a first-paint cache only.** `main.ts` paints from it
 *   synchronously before any IPC answers (no flash of the wrong theme). It is
 *   written only from a snapshot Rust confirmed (a load, a save result or the
 *   event), never read as authority once a snapshot exists, and never deleted:
 *   the one-time migration copies it into Rust and leaves it in place.
 * - **Offline stays usable.** If Rust cannot be reached, `snapshot` stays `null`
 *   and consumers keep the first-paint values; writes reject with the IPC error.
 */
import type {
  MigrateUiStateRequest,
  MigrateUiStateResponse,
  SaveUiStateRequest,
  UiStateSection,
  UiStateSectionName,
  UiStateSnapshot
} from '../ipc/bindings.js';

export type { UiStateSection, UiStateSectionName, UiStateSnapshot };

export const UI_STATE_SECTIONS = ['preferences', 'themes', 'launcherOrder', 'controlOrder', 'searchUsage', 'searchPanel', 'weather', 'islandPanel', 'panelGeometry', 'news'] as const satisfies readonly UiStateSectionName[];

/** localStorage keys of the first-paint cache (also the migration source). */
export const FIRST_PAINT_KEYS = {
  preferences: 'jasonshell.uiPreferences',
  themes: 'jasonshell.themes.v1',
  themeId: 'jasonshell.theme',
  launcherOrder: 'jasonshell:bottom-bar:launcher-order:v1',
  controlOrder: 'jasonshell:top-bar:control-order:v1',
  /** Mirrored in the legacy shape (`{key: count}`) so an older build still reads it. */
  searchUsage: 'jasonshell.search.usage',
  /** Legacy centered-search size (`{width, height}`): read once by the localStorage migration, never mirrored. */
  searchPanel: 'jasonshell.search.centeredPanelSize',
  /** Mirrored as the saved weather state object (cities, units, last tab). */
  weather: 'jasonshell.island.weather.v1',
  /** Mirrored as the saved News state object (weights, follows, hidden outlets, read ids, reader options). */
  news: 'jasonshell.island.news.v1'
} as const;

export interface StorageLike {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
}

export interface UiStateTransport {
  /**
   * The newest snapshot Rust has: the feed's current one, or, when `newerThan` (the revision the caller
   * already holds) is given, the next one that is newer. Rejects when the feed cannot deliver.
   */
  load(newerThan?: number): Promise<UiStateSnapshot>;
  save(request: SaveUiStateRequest): Promise<UiStateSnapshot>;
  migrate(request: MigrateUiStateRequest): Promise<MigrateUiStateResponse>;
  /** Follow the feed: every snapshot reaches `handler`, the current one first; resolves to the disposer. */
  listen(handler: (snapshot: UiStateSnapshot) => void): Promise<() => void>;
}

export type UiStateListener = (snapshot: UiStateSnapshot, changed: ReadonlySet<UiStateSectionName>) => void;

function browserStorage(): StorageLike | null {
  try {
    return typeof window === 'undefined' ? null : window.localStorage;
  } catch {
    return null;
  }
}

const PRE_RUST_SUFFIX = '.pre-rust';
const MIRRORED_SUFFIX = '.rust-mirrored';

const FOREIGN_SUFFIX = '.foreign-';
const MAX_FOREIGN_BACKUPS = 3;
const MAX_MIRROR_FINGERPRINTS = 8;

/** Short non-cryptographic fingerprint (cyrb53 plus length): tells our own mirrors from foreign edits. */
function fingerprint(raw: string): string {
  let h1 = 0xdeadbeef;
  let h2 = 0x41c6ce57;
  for (let index = 0; index < raw.length; index += 1) {
    const code = raw.charCodeAt(index);
    h1 = Math.imul(h1 ^ code, 2654435761);
    h2 = Math.imul(h2 ^ code, 1597334677);
  }
  h1 = Math.imul(h1 ^ (h1 >>> 16), 2246822507) ^ Math.imul(h2 ^ (h2 >>> 13), 3266489909);
  h2 = Math.imul(h2 ^ (h2 >>> 16), 2246822507) ^ Math.imul(h1 ^ (h1 >>> 13), 3266489909);
  return `${raw.length}:${(4294967296 * (2097151 & h2) + (h1 >>> 0)).toString(36)}`;
}

/** Copy a value Rust never confirmed aside. False when the copy could not be made. */
function backUpForeignValue(storage: StorageLike, key: string, existing: string): boolean {
  const original = storage.getItem(key + PRE_RUST_SUFFIX);
  if (original === existing) return true;
  if (original === null && storage.getItem(key + MIRRORED_SUFFIX) === null) {
    storage.setItem(key + PRE_RUST_SUFFIX, existing);
    return storage.getItem(key + PRE_RUST_SUFFIX) === existing;
  }
  // A later edit by an older build (after a rollback): keep the newest few, newest first.
  if (storage.getItem(`${key}${FOREIGN_SUFFIX}1`) === existing) return true;
  for (let slot = MAX_FOREIGN_BACKUPS; slot > 1; slot -= 1) {
    const newer = storage.getItem(`${key}${FOREIGN_SUFFIX}${slot - 1}`);
    if (newer !== null) storage.setItem(`${key}${FOREIGN_SUFFIX}${slot}`, newer);
  }
  storage.setItem(`${key}${FOREIGN_SUFFIX}1`, existing);
  return storage.getItem(`${key}${FOREIGN_SUFFIX}1`) === existing;
}

/**
 * Write one confirmed value into the first-paint cache. The marker key holds fingerprints of the
 * last few values mirrored here, so any other existing value is a foreign one (the original from
 * before this store, or an edit by an older build): it is copied aside first (`<key>.pre-rust` once,
 * then `<key>.foreign-1..3`), and if the copy cannot be made the mirror is skipped so the value
 * survives. The marker is written before the value, so another window never mistakes a fresh
 * mirror for a foreign edit. Never throws.
 */
function mirrorKey(storage: StorageLike, key: string, raw: string): void {
  try {
    const existing = storage.getItem(key);
    const known = (storage.getItem(key + MIRRORED_SUFFIX) ?? '').split(' ').filter(Boolean);
    if (existing !== null && existing !== raw && !known.includes(fingerprint(existing))
      && !backUpForeignValue(storage, key, existing)) return;
    const mark = fingerprint(raw);
    storage.setItem(key + MIRRORED_SUFFIX, [mark, ...known.filter((item) => item !== mark)].slice(0, MAX_MIRROR_FINGERPRINTS).join(' '));
    storage.setItem(key, raw);
  } catch { /* cache only */ }
}

/** Write what Rust confirmed into the first-paint cache. Never throws. */
export function mirrorToFirstPaintCache(
  snapshot: UiStateSnapshot,
  changed: ReadonlySet<UiStateSectionName>,
  storage: StorageLike | null = browserStorage()
): void {
  if (!storage || snapshot.readOnly) return;
  const put = (key: string, value: unknown) => mirrorKey(storage, key, typeof value === 'string' ? value : JSON.stringify(value));
  if (changed.has('preferences') && snapshot.preferences.value != null) put(FIRST_PAINT_KEYS.preferences, snapshot.preferences.value);
  if (changed.has('themes') && snapshot.themes.value != null) {
    const themes = snapshot.themes.value as { selectedId?: unknown };
    put(FIRST_PAINT_KEYS.themes, { ...(themes as object), revision: String(snapshot.themes.revision) });
    if (typeof themes.selectedId === 'string') put(FIRST_PAINT_KEYS.themeId, themes.selectedId);
  }
  if (changed.has('launcherOrder') && snapshot.launcherOrder.value != null) put(FIRST_PAINT_KEYS.launcherOrder, snapshot.launcherOrder.value);
  if (changed.has('controlOrder') && snapshot.controlOrder.value != null) put(FIRST_PAINT_KEYS.controlOrder, snapshot.controlOrder.value);
  const usage = snapshot.searchUsage.value as { counts?: unknown } | null;
  if (changed.has('searchUsage') && usage?.counts && typeof usage.counts === 'object') put(FIRST_PAINT_KEYS.searchUsage, usage.counts);
  if (changed.has('weather') && snapshot.weather?.value != null) put(FIRST_PAINT_KEYS.weather, snapshot.weather.value);
  if (changed.has('news') && snapshot.news?.value != null) put(FIRST_PAINT_KEYS.news, snapshot.news.value);
}

/**
 * A non-blocking message about the one-time migration (for example skipped themes). Any writer
 * window may run the migration but only Settings shows the message, so it is kept in the shared
 * localStorage until the user dismisses it there.
 */
const UI_STATE_NOTICE_KEY = 'jasonshell.ui-state.notice';
let notice: string | null = null;
const noticeListeners = new Set<(message: string | null) => void>();
export function setUiStateNotice(message: string | null): void {
  notice = message;
  // '' reads as "none": StorageLike has no removeItem.
  try { browserStorage()?.setItem(UI_STATE_NOTICE_KEY, message ?? ''); } catch { /* shown in this window only */ }
  for (const listener of [...noticeListeners]) listener(message);
}
export function getUiStateNotice(): string | null {
  try { return browserStorage()?.getItem(UI_STATE_NOTICE_KEY) || notice; } catch { return notice; }
}
export function subscribeUiStateNotice(listener: (message: string | null) => void): () => void {
  noticeListeners.add(listener);
  const onStorage = (event: StorageEvent) => {
    if (event.key !== UI_STATE_NOTICE_KEY) return;
    notice = event.newValue || null;
    listener(notice);
  };
  if (typeof window !== 'undefined') window.addEventListener('storage', onStorage);
  return () => {
    noticeListeners.delete(listener);
    if (typeof window !== 'undefined') window.removeEventListener('storage', onStorage);
  };
}

/** The local copy to offer to Rust, plus optional per-section notes shown only if the section is accepted. */
export type LocalMigration = MigrateUiStateRequest & { notes?: { themes?: string } };
export type LocalMigrationSource = () => LocalMigration | null;

export class UiStateClient {
  #snapshot: UiStateSnapshot | null = null;
  readonly #listeners = new Set<UiStateListener>();
  #loading: Promise<UiStateSnapshot> | null = null;
  readonly #transport: UiStateTransport;
  readonly #storage: () => StorageLike | null;
  readonly #retryDelaysMs: readonly number[];
  #settled: Promise<void> = Promise.resolve();
  readonly #lanes = new Map<string, Promise<unknown>>();

  constructor(
    transport: UiStateTransport,
    storage: () => StorageLike | null = browserStorage,
    retryDelaysMs: readonly number[] = [500, 1_500, 4_500]
  ) {
    this.#transport = transport;
    this.#storage = storage;
    this.#retryDelaysMs = retryDelaysMs;
  }

  /**
   * Resolves once `start()`'s first load and migration attempt finished (successfully or not).
   * Writers that could otherwise burn a section before its local copy migrated wait on this.
   */
  whenSettled(): Promise<void> {
    return this.#settled;
  }

  /** Run `task` after every earlier task of the same lane: one write at a time per lane. */
  serial<T>(lane: string, task: () => Promise<T>): Promise<T> {
    const run = (this.#lanes.get(lane) ?? Promise.resolve()).then(task, task);
    this.#lanes.set(lane, run.catch(() => undefined));
    return run;
  }

  /** The newest confirmed snapshot, or `null` before the first load (or offline). */
  get snapshot(): UiStateSnapshot | null {
    return this.#snapshot;
  }

  /** This window's first-paint cache (what `main.ts` painted from). */
  firstPaintStorage(): StorageLike | null {
    return this.#storage();
  }

  section(name: UiStateSectionName): UiStateSection | null {
    return this.#snapshot ? this.#snapshot[name] : null;
  }

  /**
   * Take a snapshot Rust produced. Returns true when it was newer and applied;
   * a duplicate or older one (the event racing the save result) is dropped.
   */
  accept(next: UiStateSnapshot): boolean {
    // A malformed delivery (anything but a snapshot) is ignored, never half-applied.
    if (!next || typeof next !== 'object' || typeof next.revision !== 'number' || !next.themes || !next.preferences) return false;
    const previous = this.#snapshot;
    if (previous && next.revision <= previous.revision) return false;
    this.#snapshot = next;
    const changed = new Set<UiStateSectionName>();
    for (const name of UI_STATE_SECTIONS) {
      // `?.`: a snapshot from before a section existed has no entry for it.
      if (!previous || previous[name]?.revision !== next[name]?.revision) changed.add(name);
    }
    mirrorToFirstPaintCache(next, changed, this.#storage());
    for (const listener of [...this.#listeners]) {
      try { listener(next, changed); } catch (error) { console.error('[jasonshell] ui-state listener failed', error); }
    }
    return true;
  }

  /** Fires once per accepted change (never for a replay), in every window. */
  subscribe(listener: UiStateListener): () => void {
    this.#listeners.add(listener);
    return () => { this.#listeners.delete(listener); };
  }

  /** Single-flight load; a failure leaves the cached/first-paint values in use. */
  load(): Promise<UiStateSnapshot> {
    this.#loading ??= this.#transport.load(this.#snapshot?.revision)
      .then((snapshot) => { this.accept(snapshot); return this.#snapshot ?? snapshot; })
      .finally(() => { this.#loading = null; });
    return this.#loading;
  }

  async save(section: UiStateSectionName, value: unknown, expectedRevision: number): Promise<UiStateSnapshot> {
    const snapshot = await this.#transport.save({ section, expectedRevision, value });
    this.accept(snapshot);
    return this.#snapshot ?? snapshot;
  }

  async migrate(request: MigrateUiStateRequest): Promise<MigrateUiStateResponse> {
    const response = await this.#transport.migrate(request);
    this.accept(response.snapshot);
    return response;
  }

  /**
   * Start following Rust: subscribe to the feed (its first frame is the current snapshot, so there is
   * no pull and no gap between a read and a listener), then offer every section that is still absent
   * in Rust and present locally to `migrate_ui_state_if_absent`. The migration is per section and runs
   * on every writer boot, whether or not the store as a whole is empty. Returns a synchronous disposer.
   */
  start(localMigration?: LocalMigrationSource): () => void {
    let disposed = false;
    let unlisten: (() => void) | null = null;
    const pause = (ms: number) => new Promise<void>((resolve) => {
      const timer = setTimeout(resolve, ms) as unknown as { unref?: () => void };
      timer.unref?.();
    });
    void this.#transport.listen((snapshot) => { this.accept(snapshot); })
      .then((dispose) => {
        if (disposed) dispose();
        else unlisten = dispose;
      })
      .catch((error) => console.error('[jasonshell] ui-state listener registration failed', error));
    this.#settled = (async () => {
      // The first snapshot is bounded (an error frame or a slow subscribe rejects the load) and retried with
      // backoff; then the window keeps its first-paint values and the migration below still starts. A window
      // that cannot subscribe (a snip window, or Rust gone) has writers that fail with the IPC error.
      for (let attempt = 0; !disposed; attempt += 1) {
        try { await this.load(); break; } catch (error) {
          const delay = this.#retryDelaysMs[attempt];
          if (delay === undefined) { console.warn('[jasonshell] UI state is unavailable; using the first-paint cache', error); break; }
          await pause(delay);
        }
      }
      if (disposed || !localMigration || this.#snapshot?.readOnly) return;
      const request = localMigration();
      if (!request) return;
      for (let attempt = 0; !disposed; attempt += 1) {
        const offered = this.#absentOnly(request);
        if (!offered) return;
        try {
          const { skipped } = await this.migrate(offered);
          if (offered.themes && request.notes?.themes && !skipped.includes('themes')) setUiStateNotice(request.notes.themes);
          if (skipped.length) setUiStateNotice(`Some saved settings from the old browser storage were not accepted (${skipped.join(', ')}); the originals were kept.`);
          return;
        } catch (error) {
          const delay = this.#retryDelaysMs[attempt];
          if (delay === undefined) { console.warn('[jasonshell] UI state migration did not complete', error); return; }
          await pause(delay);
        }
      }
    })();
    return () => { disposed = true; unlisten?.(); unlisten = null; };
  }

  /** Only the sections Rust does not have yet (all of them when Rust is unreachable). */
  #absentOnly(request: LocalMigration): MigrateUiStateRequest | null {
    const offered: MigrateUiStateRequest = { preferences: null, themes: null, launcherOrder: null, controlOrder: null, searchUsage: null, searchPanel: null, weather: null };
    let any = false;
    for (const name of UI_STATE_SECTIONS) {
      // Rust-written sections (the legacy island panel size, the movable-panel geometry) have no localStorage source to migrate.
      if (name === 'islandPanel' || name === 'panelGeometry') continue;
      const value = request[name];
      if (value == null) continue;
      const known = this.#snapshot?.[name];
      if (known && known.revision !== 0) continue;
      offered[name] = value;
      any = true;
    }
    return any ? offered : null;
  }
}

/** Revision to send for a section the cache has not loaded yet (never written). */
export function sectionRevision(client: UiStateClient, name: UiStateSectionName): number {
  return client.section(name)?.revision ?? 0;
}

let shared: UiStateClient | null = null;

/** The window's client, bound to the real IPC transport on first use. */
/** How long a reload after a lost compare-and-swap waits for the newer snapshot Rust already notified. */
const NEWER_SNAPSHOT_WAIT_MS = 2_000;
/** How long one attempt at the first snapshot waits before it fails and the client retries. */
const FIRST_SNAPSHOT_WAIT_MS = 2_000;

export async function createIpcTransport(): Promise<UiStateTransport> {
  const [{ invoke }, { IPC_COMMANDS }, { stateFeed }] = await Promise.all([
    import('../ipc/invoke.js'),
    import('../ipc/commands.js'),
    import('./stateFeed.svelte.js')
  ]);
  const feed = stateFeed('ui-state');
  /** The feed's current snapshot, or the next newer than `newerThan`; `feed.next()` rejects once the feed is terminal. */
  const newest = async (newerThan: number | undefined): Promise<UiStateSnapshot> => {
    const release = feed.start();
    try {
      const isNewer = (snapshot: UiStateSnapshot | undefined): snapshot is UiStateSnapshot =>
        snapshot !== undefined && (newerThan === undefined || snapshot.revision > newerThan);
      // A stale value (the feed is reconnecting, or an error frame is outstanding) is not "newest".
      if (!feed.stale && isNewer(feed.value)) return feed.value;
      const deadline = Date.now() + NEWER_SNAPSHOT_WAIT_MS;
      for (;;) {
        const waitLeft = newerThan === undefined ? FIRST_SNAPSHOT_WAIT_MS : deadline - Date.now();
        // Every wait is bounded: an unreachable feed rejects the load (the client retries with backoff)
        // instead of hanging every writer behind it.
        const next = await Promise.race([
          feed.next(),
          new Promise<undefined>((resolve) => setTimeout(resolve, Math.min(Math.max(waitLeft, 0), FIRST_SNAPSHOT_WAIT_MS)))
        ]);
        if (isNewer(next)) return next;
        // Nothing newer arrived in time: hand back what the feed holds (the caller's own revision).
        if (next === undefined && feed.value) return feed.value;
        if (next === undefined) throw new Error('UI state feed has no snapshot yet');
      }
    } finally {
      release();
    }
  };
  return {
    load: newest,
    save: (request) => invoke<UiStateSnapshot>(IPC_COMMANDS.saveUiState, { request }),
    migrate: (request) => invoke<MigrateUiStateResponse>(IPC_COMMANDS.migrateUiStateIfAbsent, { request }),
    listen: async (handler) => {
      const stop = feed.onSnapshot(handler);
      const release = feed.start();
      // A feed another listener already filled replays its newest value to this one.
      if (feed.value) handler(feed.value);
      return () => {
        stop();
        release();
      };
    }
  };
}

/** Lazy transport so importing this module in a node test needs no Tauri. */
function lazyTransport(): UiStateTransport {
  let transport: Promise<UiStateTransport> | null = null;
  const get = () => (transport ??= createIpcTransport());
  return {
    load: async () => (await get()).load(),
    save: async (request) => (await get()).save(request),
    migrate: async (request) => (await get()).migrate(request),
    listen: async (handler) => (await get()).listen(handler)
  };
}

export function uiState(): UiStateClient {
  shared ??= new UiStateClient(lazyTransport());
  return shared;
}

/** Test seam: replace the window-wide client. */
export function setUiStateClientForTests(client: UiStateClient | null): void {
  shared = client;
}

/** True for the `stale` code of a lost compare-and-swap (IpcError or a duck-typed error). */
export function isStaleError(error: unknown): boolean {
  return typeof error === 'object' && error !== null && (error as { code?: unknown }).code === 'stale';
}

function sameList(left: readonly string[], right: readonly string[]): boolean {
  return left.length === right.length && left.every((value, index) => value === right[index]);
}

/** The cached string list of an order section: Rust's value, else the first-paint copy. */
export function readStringList(name: 'launcherOrder' | 'controlOrder', client: UiStateClient = uiState()): string[] {
  const confirmed = client.section(name)?.value;
  let value: unknown = confirmed;
  if (confirmed == null) {
    try {
      const raw = client.firstPaintStorage()?.getItem(name === 'launcherOrder' ? FIRST_PAINT_KEYS.launcherOrder : FIRST_PAINT_KEYS.controlOrder);
      value = raw ? JSON.parse(raw) : [];
    } catch {
      value = [];
    }
  }
  return Array.isArray(value) ? value.filter((item): item is string => typeof item === 'string') : [];
}

/**
 * Persist an order list through Rust. Unchanged lists are not written (no
 * revision churn); orders are last-writer-wins, so a lost compare-and-swap
 * reloads and writes again once. Rejects if Rust cannot be reached.
 */
export function saveStringList(
  name: 'launcherOrder' | 'controlOrder',
  list: readonly string[],
  client: UiStateClient = uiState(),
  options: { skipWhenAbsentAndEqualTo?: readonly string[] } = {}
): Promise<void> {
  return reconcileStringList(name, () => [...list], client, options);
}

/**
 * Persist the order list `reconcile` derives from what Rust holds AT WRITE TIME (the stored list, or the first-paint
 * copy while the section is absent). Deriving the list when the write runs, not when it was requested, is what stops
 * writers that react to the order's own change frame from overwriting each other: a request queued behind a newer
 * save recomputes from that save, finds nothing to change and writes nothing, so two windows with conflicting
 * orders converge on the stored one instead of alternating. Same rules as `saveStringList`: no write when equal,
 * nothing written into an absent section before this window's migration settled.
 */
export function reconcileStringList(
  name: 'launcherOrder' | 'controlOrder',
  reconcile: (current: string[]) => string[],
  client: UiStateClient = uiState(),
  options: { skipWhenAbsentAndEqualTo?: readonly string[] } = {}
): Promise<void> {
  // One write at a time per section, and never before this window's migration attempt settled:
  // a default list saved first would claim the section and strand the user's local copy.
  return client.serial(name, async () => {
    await client.whenSettled();
    if (!client.snapshot) await client.load();
    for (let attempt = 0; ; attempt += 1) {
      const stored = client.section(name);
      const list = reconcile(readStringList(name, client));
      if (Array.isArray(stored?.value) && sameList(stored.value as string[], list)) return;
      const absent = !stored || stored.revision === 0 || stored.value == null;
      if (absent && options.skipWhenAbsentAndEqualTo && sameList(options.skipWhenAbsentAndEqualTo, list)) return;
      try {
        await client.save(name, [...list], stored?.revision ?? 0);
        return;
      } catch (error) {
        if (attempt > 0 || !isStaleError(error)) throw error;
        await client.load();
      }
    }
  });
}
