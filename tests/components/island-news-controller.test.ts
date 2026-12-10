import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import { resetStateFeedsForTests } from '../../src/lib/stateFeed.svelte';
import { setUiStateClientForTests, uiState } from '../../src/lib/uiState';
import { NewsController } from '../../src/components/island/newsController.svelte';
import { createFakeStateFeed, type FakeStateFeed } from '../support/mockStateFeed';
import { createMockIpc } from '../support/mockIpc';
import { PNG_1X1, hex, newsArticle, newsFailure, newsFeed, newsState } from '../support/newsFixtures';
import { tauriMocks } from './setup';

// NewsController: the saved `news` section (optimistic copy, 500 ms coalescing, Stale re-read and retry, Undo), the in-memory feed
// (loading / failed / offline / empty states), blob image loading, the reader's article fetch and dwell signal. Rust is faked: a
// `ui-state` feed with a revisioned `news` section plus recording handlers for the news commands. Timers are fake.

const SECTIONS = ['preferences', 'themes', 'launcherOrder', 'controlOrder', 'searchUsage', 'searchPanel', 'weather', 'islandPanel', 'panelGeometry', 'news'] as const;
type Doc = { revision: number; sections: Record<(typeof SECTIONS)[number], { revision: number; value: unknown }> };
let doc: Doc;
let server: FakeStateFeed;
let ipc: ReturnType<typeof createMockIpc>;
let stop: (() => void) | null = null;
let controller: NewsController;
let feedAnswer: () => unknown;
let saveBehavior: (args: Record<string, any>) => void;
let stalePlan = 0;
const saved: unknown[] = [];

const snapshot = () => structuredClone({ revision: doc.revision, readOnly: false, error: null, initial: doc.revision === 0, ...doc.sections });
/** While true the `ui-state` feed lags: Rust's section moves on but the panel is not told (until `publish()` after release). */
let holdFeed = false;
const publish = () => { if (!holdFeed) server.publish('ui-state', snapshot()); };
const writeNews = (value: unknown) => {
  doc.sections.news = { revision: doc.sections.news.revision + 1, value: structuredClone(value) };
  doc.revision += 1;
  publish();
};

beforeEach(() => {
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'setInterval', 'clearInterval', 'Date'] });
  vi.setSystemTime(1_765_190_000_000);
  resetStateFeedsForTests();
  setUiStateClientForTests(null);
  doc = { revision: 0, sections: Object.fromEntries(SECTIONS.map((name) => [name, { revision: 0, value: null as unknown }])) as Doc['sections'] };
  saved.length = 0;
  holdFeed = false;
  stalePlan = 0;
  saveBehavior = () => undefined;
  feedAnswer = () => newsFeed({ nowMs: Date.now() });
  server = createFakeStateFeed({ 'ui-state': snapshot() });
  ipc = createMockIpc({
    news_feed: () => feedAnswer() as never,
    news_article: () => newsArticle('ok') as never,
    news_image: () => PNG_1X1 as never,
    news_open_original: () => undefined,
    news_copy_link: () => undefined,
    save_news_state: (args: Record<string, any>) => {
      saveBehavior(args);
      if (stalePlan > 0) {
        stalePlan -= 1;
        // Another window wrote first.
        writeNews({ ...(doc.sections.news.value as object ?? newsState()), learning: false });
        throw Object.assign(new Error('stale'), { code: 'stale' });
      }
      const { expectedRevision } = args;
      if (typeof expectedRevision === 'number' && expectedRevision !== doc.sections.news.revision) throw Object.assign(new Error('stale'), { code: 'stale' });
      saved.push(structuredClone(args.value));
      writeNews(args.value);
      return doc.sections.news.revision;
    }
  } as never, { strict: false });
  const tauri = tauriMocks();
  tauri.invoke.mockImplementation(server.wrap(ipc.invoke as never, 'island-panel'));
  stop = uiState().start();
  URL.createObjectURL = vi.fn(() => 'blob:fake-1') as never;
  URL.revokeObjectURL = vi.fn() as never;
});
afterEach(() => {
  controller?.release();
  stop?.();
  vi.useRealTimers();
  vi.restoreAllMocks();
  resetStateFeedsForTests();
  setUiStateClientForTests(null);
});

const calls = (command: string) => ipc.argsOf(command as never) as Record<string, any>[];
const settle = async (ms = 0) => { await vi.advanceTimersByTimeAsync(ms); flushSync(); };
const make = async (initial?: unknown) => {
  if (initial) { doc.sections.news = { revision: 1, value: structuredClone(initial) }; doc.revision = 1; publish(); }
  const instance = $effectRoot(() => new NewsController());
  controller = instance;
  await settle(10);
  return instance;
};
function $effectRoot<T>(fn: () => T): T { return fn(); }
/** `make` plus a loaded feed (the calls ledger then holds one `news_feed`). */
const makeWithFeed = async (initial?: unknown) => {
  const instance = await make(initial);
  instance.ensure();
  await settle(10);
  ipc.reset();
  return instance;
};
const story = (n: number) => controller.story(hex(n))!;

describe('saving', () => {
  it('applies a change at once and writes one coalesced save after 500 ms', async () => {
    await makeWithFeed();
    const tech = story(4);
    controller.moreLike(tech);
    controller.moreLike(tech);
    expect(controller.state.topics.tech.w).toBeCloseTo(0.6, 5);
    expect(calls('save_news_state')).toHaveLength(0);
    await settle(499);
    expect(calls('save_news_state')).toHaveLength(0);
    await settle(10);
    expect(calls('save_news_state')).toHaveLength(1);
    expect((saved[0] as any).topics.tech.w).toBeCloseTo(0.6, 5);
    expect(calls('save_news_state')[0].expectedRevision).toBe(0);
  });

  it('saves with the revision of the section it read and never uses another writer', async () => {
    await make(newsState({ followed: ['space'] }));
    controller.follow('tech');
    await settle(600);
    expect(calls('save_news_state')[0].expectedRevision).toBe(1);
    expect(calls('save_ui_state')).toHaveLength(0);
    expect((saved[0] as any).followed).toEqual(['space', 'tech']);
  });

  it('on Stale it re-reads the newer section, re-applies the pending change and retries', async () => {
    await make(newsState());
    stalePlan = 1;
    controller.follow('space');
    await settle(600);
    await settle(300);
    expect(calls('save_news_state')).toHaveLength(2);
    const last = saved.at(-1) as any;
    expect(last.followed).toEqual(['space']);
    expect(last.learning).toBe(false); // the other window's change survived
    expect(controller.state.followed).toEqual(['space']);
  });

  it('while the ui-state feed lags a confirmed save, the next save builds on the confirmed value (nothing is dropped)', async () => {
    await make(newsState());
    holdFeed = true;
    controller.follow('tech');
    await settle(600);
    expect(calls('save_news_state')).toHaveLength(1);
    // The feed still carries the older section (revision 1); Rust is at revision 2.
    controller.follow('space');
    await settle(600);
    expect(calls('save_news_state')).toHaveLength(2);
    expect(calls('save_news_state')[1].expectedRevision).toBe(2);
    expect((saved[1] as any).followed).toEqual(['tech', 'space']);
    expect((doc.sections.news.value as any).followed).toEqual(['tech', 'space']);
  });

  it('a failed save keeps the optimistic state for the session and logs only the kind', async () => {
    const error = vi.spyOn(console, 'error').mockImplementation(() => {});
    await make();
    saveBehavior = () => { throw Object.assign(new Error('disk'), { code: 'io' }); };
    controller.follow('tech');
    await settle(600);
    expect(controller.state.followed).toEqual(['tech']);
    expect(error).toHaveBeenCalledWith('Island panel: news save failed', 'badResponse');
    saveBehavior = () => undefined;
    controller.follow('space');
    await settle(600);
    expect((saved.at(-1) as any).followed).toEqual(['tech', 'space']);
  });

  it('a change that changes nothing writes nothing', async () => {
    await make();
    controller.setLearning(true);
    controller.showOutlet('northwind');
    await settle(700);
    expect(calls('save_news_state')).toHaveLength(0);
  });

  it('prunes read entries older than 72 hours before saving', async () => {
    const old = Date.now() - 80 * 3_600_000;
    await makeWithFeed(newsState({ read: [{ id: hex(99), at: old }] }));
    controller.markRead(story(1));
    await settle(600);
    expect((saved[0] as any).read.map((entry: any) => entry.id)).toEqual([hex(1)]);
  });
});

describe('toast and Undo', () => {
  it('Fewer shows a toast with Undo, and Undo restores the exact previous state', async () => {
    await makeWithFeed(newsState({ topics: { sports: { w: -0.25, at: Date.now() } } }));
    const before = structuredClone(controller.state);
    controller.fewerLike(story(11));
    expect(controller.toast?.message).toBe('Fewer stories about Sports');
    expect(controller.state.topics.sports.w).toBeCloseTo(-0.55, 5);
    await settle(600);
    controller.undo();
    expect(controller.toast).toBeNull();
    expect(controller.state).toEqual(before);
    await settle(600);
    // The payload never carries the custom list (Rust keeps the saved one).
    const { customOutlets: _list, ...payload } = before;
    expect(saved.at(-1)).toEqual(payload);
  });

  it('Undo within the coalescing window writes nothing', async () => {
    await makeWithFeed();
    controller.hideOutlet('harbor');
    expect(controller.toast?.message).toBe('Hidden: Harbor Post');
    controller.undo();
    await settle(700);
    expect(calls('save_news_state')).toHaveLength(0);
    expect(controller.state.hiddenOutlets).toEqual([]);
  });

  it('a toast lasts 6 seconds, pauses while held and is replaced by the next one', async () => {
    await make();
    controller.follow('tech');
    await settle(5900);
    expect(controller.toast?.message).toBe('Following Tech');
    controller.pauseToast();
    await settle(10_000);
    expect(controller.toast).not.toBeNull();
    controller.resumeToast();
    controller.unfollow('tech');
    expect(controller.toast?.message).toBe('Unfollowed Tech');
    await settle(6100);
    expect(controller.toast).toBeNull();
  });

  it('while learning is paused More/Fewer change nothing and show no toast; follows still work', async () => {
    await makeWithFeed(newsState({ learning: false }));
    controller.moreLike(story(4));
    expect(controller.toast).toBeNull();
    controller.follow('tech');
    expect(controller.toast?.message).toBe('Following Tech');
  });

  it('Forget clears weights and read but keeps follows, with an Undo toast', async () => {
    await make(newsState({ topics: { tech: { w: 0.4, at: Date.now() } }, followed: ['tech'], read: [{ id: hex(1), at: Date.now() }] }));
    controller.forget();
    expect(controller.toast?.message).toBe('Reading history forgotten');
    expect(controller.state.topics).toEqual({});
    expect(controller.state.read).toEqual([]);
    expect(controller.state.followed).toEqual(['tech']);
  });
});

describe('feed', () => {
  it('starts loading, then ready; a fresh feed is not fetched again, a forced refresh is', async () => {
    await make();
    expect(controller.status).toBe('loading');
    const stopTimers = controller.start();
    await settle(10);
    expect(controller.status).toBe('ready');
    expect(controller.stories).toHaveLength(14);
    expect(calls('news_feed')).toEqual([{ force: false }]);
    controller.ensure();
    expect(calls('news_feed')).toHaveLength(1);
    await settle(1100);
    controller.refresh();
    await settle(10);
    expect(calls('news_feed')).toEqual([{ force: false }, { force: true }]);
    expect(controller.announcement).toBe('Stories updated');
    stopTimers();
  });

  it('refreshes every 15 minutes while started and stops when stopped', async () => {
    await make();
    const stopTimers = controller.start();
    await settle(10);
    await settle(15 * 60_000 + 10);
    expect(calls('news_feed').length).toBe(2);
    stopTimers();
    await settle(30 * 60_000);
    expect(calls('news_feed').length).toBe(2);
  });

  it('no feed and a failure is the failed state with the error kind; retry recovers', async () => {
    await make();
    feedAnswer = () => { throw newsFailure('offline'); };
    controller.ensure();
    await settle(10);
    expect(controller.status).toBe('failed');
    expect(controller.error).toBe('offline');
    feedAnswer = () => newsFeed({ nowMs: Date.now() });
    controller.refresh();
    await settle(10);
    expect(controller.status).toBe('ready');
    expect(controller.error).toBeNull();
  });

  it('a failure with a cached feed keeps it usable behind the offline banner', async () => {
    await make();
    controller.ensure();
    await settle(10);
    feedAnswer = () => { throw newsFailure('timeout'); };
    await settle(1100);
    controller.refresh();
    await settle(10);
    expect(controller.status).toBe('offline');
    expect(controller.stories).toHaveLength(14);
    expect(controller.error).toBe('timeout');
  });

  it('a stale feed from Rust is the offline banner; every outlet hidden is empty; partial stays ready', async () => {
    await make();
    const staleAt = Date.now() - 600_000;
    feedAnswer = () => newsFeed({ nowMs: staleAt, stale: true });
    controller.ensure();
    await settle(10);
    expect(controller.status).toBe('offline');
    expect(controller.updatedMs).toBe(staleAt);
    feedAnswer = () => newsFeed({ nowMs: Date.now(), failedOutlets: ['orbit'] });
    controller.refresh();
    await settle(10);
    expect(controller.status).toBe('ready');
    expect(controller.failedOutlets).toEqual(['orbit']);
    for (const id of ['northwind', 'signal', 'harbor', 'orbit', 'meridian']) controller.hideOutlet(id);
    expect(controller.status).toBe('empty');
    controller.showAllSources();
    expect(controller.status).toBe('ready');
  });

  it('a malformed feed is a bad response, never a crash', async () => {
    const error = vi.spyOn(console, 'error').mockImplementation(() => {});
    await make();
    feedAnswer = () => ({ stories: 'nope' });
    controller.ensure();
    await settle(10);
    expect(controller.status).toBe('failed');
    expect(controller.error).toBe('badResponse');
    expect(error).toHaveBeenCalled();
  });

  it('For you pins the rows through the acted one while the rest re-rank, and drops a hidden outlet at once', async () => {
    await makeWithFeed();
    const before = controller.forYou.map((row) => row.cluster.id);
    const acted = controller.forYou[1].story;
    controller.fewerLike(acted);
    const after = controller.forYou.map((row) => row.cluster.id);
    expect(after.slice(0, 2)).toEqual(before.slice(0, 2));
    controller.hideOutlet(acted.outletId);
    expect(controller.forYou.some((row) => row.story.outletId === acted.outletId)).toBe(false);
  });
});

describe('images', () => {
  it('loads an image through news_image into a blob URL, once, and revokes it on release', async () => {
    await make();
    controller.loadImage(hex(8001));
    controller.loadImage(hex(8001));
    await settle(10);
    expect(calls('news_image')).toEqual([{ imageId: hex(8001) }]);
    expect(controller.imageUrl(hex(8001))).toBe('blob:fake-1');
    controller.release();
    expect(URL.revokeObjectURL).toHaveBeenCalledWith('blob:fake-1');
    expect(controller.imageUrl(hex(8001))).toBeNull();
  });

  it('release() then start() bumps the image epoch, empties the cache and loads again; nothing loads while released', async () => {
    await make();
    const stopTimers = controller.start();
    controller.loadImage(hex(8001));
    await settle(10);
    expect(controller.imageUrl(hex(8001))).toBe('blob:fake-1');
    const epoch = controller.imageEpoch;
    controller.release();
    expect(controller.imageEpoch).toBeGreaterThan(epoch);
    controller.loadImage(hex(8001));
    await settle(10);
    expect(calls('news_image')).toHaveLength(1);
    const closed = controller.imageEpoch;
    const again = controller.start();
    expect(controller.imageEpoch).toBeGreaterThan(closed);
    controller.loadImage(hex(8001));
    await settle(10);
    expect(calls('news_image')).toHaveLength(2);
    expect(controller.imageUrl(hex(8001))).toBe('blob:fake-1');
    stopTimers();
    again();
  });

  it('an image still in flight at release never becomes a URL, and a reload never leaks the earlier URL', async () => {
    await make();
    let first!: (bytes: Uint8Array) => void;
    let n = 0;
    ipc.on('news_image' as never, (() => (++n === 1 ? new Promise<Uint8Array>((resolve) => { first = resolve; }) : PNG_1X1)) as never);
    controller.loadImage(hex(8001));
    await settle(0);
    controller.release();
    const stopTimers = controller.start();
    controller.loadImage(hex(8001));
    await settle(10);
    expect(controller.imageUrl(hex(8001))).toBe('blob:fake-1');
    expect(URL.createObjectURL).toHaveBeenCalledTimes(1);
    first(PNG_1X1 as Uint8Array);
    await settle(10);
    // The old answer was dropped: no second URL was made and the shown one is untouched.
    expect(URL.createObjectURL).toHaveBeenCalledTimes(1);
    expect(controller.imageUrl(hex(8001))).toBe('blob:fake-1');
    stopTimers();
  });

  it('bytes that are not an image fail quietly (no blob)', async () => {
    await make();
    ipc.on('news_image' as never, (() => Uint8Array.from([1, 2, 3, 4])) as never);
    controller.loadImage(hex(8002));
    await settle(10);
    expect(controller.imageUrl(hex(8002))).toBeNull();
    expect(controller.imageFailed(hex(8002))).toBe(true);
    expect(URL.createObjectURL).not.toHaveBeenCalled();
  });
});

describe('open original and copy link', () => {
  it('send only the story id; copy shows a toast', async () => {
    await make();
    controller.ensure();
    await settle(10);
    controller.openOriginal(story(4));
    controller.copyLink(story(4));
    await settle(10);
    expect(calls('news_open_original')).toEqual([{ storyId: hex(4) }]);
    expect(calls('news_copy_link')).toEqual([{ storyId: hex(4) }]);
    expect(controller.toast?.message).toBe('Link copied');
  });
});

describe('reader', () => {
  it('opens with the article loading then ok, counts the open signal, and caches the article', async () => {
    await make();
    controller.ensure();
    await settle(10);
    controller.openReader(story(1));
    expect(controller.readerOpen).toBe(true);
    expect(controller.article?.status).toBe('loading');
    await settle(10);
    expect(controller.article?.status).toBe('ok');
    expect(controller.article?.article?.blocks.length).toBeGreaterThan(0);
    expect(controller.state.topics.world.w).toBeCloseTo(0.12, 5);
    controller.closeReader();
    controller.openReader(story(1));
    expect(controller.article?.status).toBe('ok');
    expect(calls('news_article')).toHaveLength(1);
    controller.closeReader();
  });

  it('paywall, unsupported and error are states; retry fetches again', async () => {
    await make();
    controller.ensure();
    await settle(10);
    ipc.on('news_article' as never, (() => newsArticle('paywall')) as never);
    controller.openReader(story(1));
    await settle(10);
    expect(controller.article?.status).toBe('paywall');
    controller.closeReader();
    ipc.on('news_article' as never, (() => { throw newsFailure('offline'); }) as never);
    controller.openReader(story(2));
    await settle(10);
    expect(controller.article).toMatchObject({ status: 'error', error: 'offline' });
    ipc.on('news_article' as never, (() => newsArticle('unsupported')) as never);
    controller.retryArticle();
    await settle(10);
    expect(controller.article?.status).toBe('unsupported');
    controller.closeReader();
  });

  it('close sends the dwell signal once and marks the story read; a bounce is negative', async () => {
    await make();
    controller.ensure();
    await settle(10);
    controller.openReader(story(4));
    await settle(3000);
    controller.closeReader();
    // open +0.12 then bounce -0.06
    expect(controller.state.topics.tech.w).toBeCloseTo(0.06, 5);
    expect(controller.isRead(hex(4))).toBe(true);
    expect(controller.readerOpen).toBe(false);
    expect(controller.announcement).toBe('Back to News');
  });

  it('a long read counts: progress 95 percent adds the end-of-article signal', async () => {
    await make();
    controller.ensure();
    await settle(10);
    controller.openReader(story(4));
    await settle(60_000);
    controller.setReaderProgress(95);
    controller.closeReader();
    expect(controller.state.topics.tech.w).toBeCloseTo(0.2, 5);
  });
});

describe('release', () => {
  it('flushes a pending save and clears the toast', async () => {
    await make();
    controller.follow('tech');
    controller.release();
    await settle(10);
    expect(calls('save_news_state')).toHaveLength(1);
    expect(controller.toast).toBeNull();
  });
});
