import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import { resetStateFeedsForTests } from '../../src/lib/stateFeed.svelte';
import { setUiStateClientForTests, uiState } from '../../src/lib/uiState';
import { NewsController } from '../../src/components/island/newsController.svelte';
import { createFakeStateFeed, type FakeStateFeed } from '../support/mockStateFeed';
import { createMockIpc } from '../support/mockIpc';
import { PNG_1X1, newsArticle, newsFailure, newsFeed, newsState, type NewsFailureKind } from '../support/newsFixtures';
import { tauriMocks } from './setup';

// NewsController custom outlets (P3-B): addOutlet / removeOutlet against a faked Rust that mirrors the contract: the outlet
// commands write the saved `customOutlets` (a new section revision and a ui-state frame), `save_news_state` keeps the saved
// list whatever the panel sends, and every failure kind of `news_add_outlet` arrives as `details.kind`. Timers are fake.

const SECTIONS = ['preferences', 'themes', 'launcherOrder', 'controlOrder', 'searchUsage', 'searchPanel', 'weather', 'islandPanel', 'panelGeometry', 'news'] as const;
type Doc = { revision: number; sections: Record<(typeof SECTIONS)[number], { revision: number; value: any }> };
type Entry = { id: string; name: string; feedUrl: string };
let doc: Doc;
let server: FakeStateFeed;
let ipc: ReturnType<typeof createMockIpc>;
let stop: (() => void) | null = null;
let controller: NewsController;
let addFailure: NewsFailureKind | null;
let removeFailure: NewsFailureKind | null;
let addDelayMs: number;

const publish = () => server.publish('ui-state', structuredClone({ revision: doc.revision, readOnly: false, error: null, initial: doc.revision === 0, ...doc.sections }));
const writeNews = (value: unknown) => {
  doc.sections.news = { revision: doc.sections.news.revision + 1, value: structuredClone(value) };
  doc.revision += 1;
  publish();
};
const savedList = (): Entry[] => doc.sections.news.value?.customOutlets ?? [];
const idOf = (url: string) => `u${[...url].reduce((hash, ch) => (Math.imul(hash ^ ch.codePointAt(0)!, 0x01000193) >>> 0), 0x811c9dc5).toString(16).padStart(8, '0')}`;
const entry = (url: string, name = 'Example Daily'): Entry => ({ id: idOf(url), name, feedUrl: url });

beforeEach(() => {
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'setInterval', 'clearInterval', 'Date'] });
  vi.setSystemTime(1_765_190_000_000);
  resetStateFeedsForTests();
  setUiStateClientForTests(null);
  doc = { revision: 0, sections: Object.fromEntries(SECTIONS.map((name) => [name, { revision: 0, value: null }])) as Doc['sections'] };
  addFailure = null;
  removeFailure = null;
  addDelayMs = 0;
  server = createFakeStateFeed({ 'ui-state': { revision: 0, readOnly: false, error: null, initial: true, ...doc.sections } });
  ipc = createMockIpc({
    news_feed: () => newsFeed({ nowMs: Date.now(), customOutlets: savedList().map(({ id, name }) => ({ id, name })) }) as never,
    news_article: () => newsArticle('ok') as never,
    news_image: () => PNG_1X1 as never,
    news_add_outlet: async (args: Record<string, any>) => {
      if (addDelayMs) await new Promise((resolve) => setTimeout(resolve, addDelayMs));
      if (addFailure) throw newsFailure(addFailure);
      const added = entry(String(args.feedUrl), `Outlet ${savedList().length + 1}`);
      writeNews({ ...(doc.sections.news.value ?? newsState()), customOutlets: [...savedList(), added] });
      return { id: added.id, name: added.name, iconId: null, custom: true } as never;
    },
    news_remove_outlet: (args: Record<string, any>) => {
      if (removeFailure) throw newsFailure(removeFailure);
      const current = doc.sections.news.value ?? newsState();
      const { [args.outletId]: _w, ...outlets } = current.outlets;
      const rest = savedList().filter((item) => item.id !== args.outletId);
      const next = { ...current, outlets, hiddenOutlets: current.hiddenOutlets.filter((id: string) => id !== args.outletId), customOutlets: rest };
      if (rest.length === 0) delete next.customOutlets;
      writeNews(next);
      return undefined;
    },
    save_news_state: (args: Record<string, any>) => {
      const { expectedRevision, value } = args;
      if (typeof expectedRevision === 'number' && expectedRevision !== doc.sections.news.revision) throw Object.assign(new Error('stale'), { code: 'stale' });
      const { customOutlets: _sent, ...rest } = value;
      writeNews(savedList().length > 0 ? { ...rest, customOutlets: savedList() } : rest);
      return doc.sections.news.revision;
    }
  } as never, { strict: false });
  const tauri = tauriMocks();
  tauri.invoke.mockImplementation(server.wrap(ipc.invoke as never, 'island-panel'));
  stop = uiState().start();
  URL.createObjectURL = vi.fn(() => 'blob:fake-1') as never;
  URL.revokeObjectURL = vi.fn() as never;
  vi.spyOn(console, 'error').mockImplementation(() => undefined);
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
  controller = new NewsController();
  await settle(10);
  controller.ensure();
  await settle(10);
  ipc.reset();
  return controller;
};
const URL_A = 'https://blog.example.org/feed.xml';
const URL_B = 'https://news.example.net/rss';

describe('addOutlet', () => {
  it('sends the typed address (trimmed) to Rust, reports the stored outlet, toasts with Undo and refreshes the feed', async () => {
    await make(newsState());
    const result = await controller.addOutlet(`  ${URL_A}  `);
    await settle(10);
    expect(result).toEqual({ ok: true, outlet: { id: idOf(URL_A), name: 'Outlet 1', iconId: null, custom: true } });
    expect(calls('news_add_outlet')).toEqual([{ feedUrl: URL_A }]);
    expect(controller.customOutlets.map((item) => item.feedUrl)).toEqual([URL_A]);
    expect(controller.isCustomOutlet(idOf(URL_A))).toBe(true);
    expect(controller.toast?.message).toBe('Added Outlet 1');
    expect(controller.toast?.undoCall).toBeTypeOf('function');
    expect(calls('news_feed')).toEqual([{ force: true }]);
    expect(controller.outlet(idOf(URL_A))?.custom).toBe(true);
    expect(controller.addingOutlet).toBe(false);
  });

  it('refuses locally what Rust would refuse anyway, without a round trip', async () => {
    await make(newsState({ customOutlets: [entry(URL_A)] } as never));
    for (const bad of ['', '   ', 'blog.example.org/feed', 'http://example.org/feed', 'ftp://example.org/x', 'https://exa mple.org/feed', `https://example.org/${'a'.repeat(600)}`]) {
      expect(await controller.addOutlet(bad)).toEqual({ ok: false, kind: 'invalidUrl' });
    }
    expect(await controller.addOutlet(URL_A)).toEqual({ ok: false, kind: 'duplicate' });
    expect(calls('news_add_outlet')).toHaveLength(0);
  });

  it('refuses a sixth outlet locally and says so', async () => {
    const five = Array.from({ length: 5 }, (_, n) => entry(`https://site${n}.example.org/rss`));
    await make(newsState({ customOutlets: five } as never));
    expect(controller.canAddOutlet).toBe(false);
    expect(await controller.addOutlet(URL_B)).toEqual({ ok: false, kind: 'tooMany' });
    expect(calls('news_add_outlet')).toHaveLength(0);
  });

  it.each([
    ['invalidInput', 'invalidUrl'],
    ['tooManyOutlets', 'tooMany'],
    ['duplicateOutlet', 'duplicate'],
    ['unreachable', 'unreachable'],
    ['notAFeed', 'notAFeed'],
    ['timeout', 'unreachable'],
    ['offline', 'unreachable'],
    ['badResponse', 'failed']
  ] as const)("maps Rust's %s to %s and leaves the saved list alone", async (rust, ui) => {
    await make(newsState());
    addFailure = rust;
    expect(await controller.addOutlet(URL_A)).toEqual({ ok: false, kind: ui });
    expect(controller.customOutlets).toEqual([]);
    expect(controller.toast).toBeNull();
    expect(calls('news_feed')).toHaveLength(0);
    expect(controller.addingOutlet).toBe(false);
  });

  it('runs one add at a time: a second call while one is pending is busy', async () => {
    await make(newsState());
    addDelayMs = 3000;
    const first = controller.addOutlet(URL_A);
    await settle(0);
    expect(controller.addingOutlet).toBe(true);
    expect(await controller.addOutlet(URL_B)).toEqual({ ok: false, kind: 'busy' });
    await settle(3100);
    expect((await first).ok).toBe(true);
    expect(calls('news_add_outlet')).toHaveLength(1);
  });

  it('Undo on the Added toast removes the outlet again (without a second Undo toast)', async () => {
    await make(newsState());
    await controller.addOutlet(URL_A);
    await settle(10);
    controller.undo();
    await settle(10);
    expect(calls('news_remove_outlet')).toEqual([{ outletId: idOf(URL_A) }]);
    expect(controller.customOutlets).toEqual([]);
    expect(controller.toast).toBeNull();
  });
});

describe('removeOutlet', () => {
  const start = (extra: object = {}) => make(newsState({ customOutlets: [entry(URL_A, 'Blog'), entry(URL_B, 'News Net')], ...extra } as never));

  it('removes the outlet by id, refreshes the feed and offers Undo', async () => {
    await start();
    const result = await controller.removeOutlet(idOf(URL_A));
    await settle(10);
    expect(result).toEqual({ ok: true });
    expect(calls('news_remove_outlet')).toEqual([{ outletId: idOf(URL_A) }]);
    expect(controller.customOutlets.map((item) => item.name)).toEqual(['News Net']);
    expect(controller.toast?.message).toBe('Removed Blog (blog.example.org)');
    expect(calls('news_feed')).toEqual([{ force: true }]);
  });

  it('an unknown or already removed id is notFound without a call', async () => {
    await start();
    expect(await controller.removeOutlet('u00000000')).toEqual({ ok: false, kind: 'notFound' });
    expect(await controller.removeOutlet('bbc')).toEqual({ ok: false, kind: 'notFound' });
    expect(calls('news_remove_outlet')).toHaveLength(0);
  });

  it('maps a Rust failure and keeps the outlet', async () => {
    await start();
    removeFailure = 'notFound';
    expect(await controller.removeOutlet(idOf(URL_A))).toEqual({ ok: false, kind: 'notFound' });
    removeFailure = 'badResponse';
    expect(await controller.removeOutlet(idOf(URL_A))).toEqual({ ok: false, kind: 'failed' });
    expect(controller.customOutlets).toHaveLength(2);
    expect(controller.toast).toBeNull();
  });

  it('saves a pending change first, so nothing that names the outlet is sent after the removal', async () => {
    await start();
    const id = idOf(URL_A);
    controller.hideOutlet(id);
    expect(controller.state.hiddenOutlets).toEqual([id]);
    await controller.removeOutlet(id);
    await settle(700);
    const order = ipc.calls.map((call: { command: string }) => call.command).filter((name: string) => name === 'save_news_state' || name === 'news_remove_outlet');
    expect(order).toEqual(['save_news_state', 'news_remove_outlet']);
    expect(controller.state.hiddenOutlets).toEqual([]);
    expect(doc.sections.news.value.hiddenOutlets).toEqual([]);
  });

  it('Undo adds the same address again and puts the weight and the hidden flag back', async () => {
    const id = idOf(URL_A);
    await start({ outlets: { [id]: { w: 0.4, at: 1_765_189_000_000 } }, hiddenOutlets: [id] });
    await controller.removeOutlet(id);
    await settle(10);
    expect(controller.state.outlets[id]).toBeUndefined();
    expect(controller.state.hiddenOutlets).toEqual([]);
    controller.undo();
    await settle(700);
    expect(calls('news_add_outlet')).toEqual([{ feedUrl: URL_A }]);
    expect(controller.customOutlets.map((item) => item.feedUrl)).toEqual([URL_B, URL_A]);
    const restored = controller.customOutlets.find((item) => item.feedUrl === URL_A)!;
    expect(controller.state.outlets[restored.id]).toEqual({ w: 0.4, at: 1_765_189_000_000 });
    expect(controller.state.hiddenOutlets).toEqual([restored.id]);
  });

  it('a failed Undo says so and changes nothing else', async () => {
    await start();
    await controller.removeOutlet(idOf(URL_A));
    await settle(10);
    addFailure = 'unreachable';
    controller.undo();
    await settle(10);
    expect(controller.toast?.message).toBe('Could not restore Blog (blog.example.org)');
    expect(controller.customOutlets.map((item) => item.name)).toEqual(['News Net']);
  });
});

describe('saving never adds an empty custom list', () => {
  it('a section without customOutlets stays without the key through a change and its Undo', async () => {
    const initial = newsState({ followed: ['space'] });
    await make(initial);
    controller.follow('tech');
    await settle(700);
    expect(calls('save_news_state')[0].value).not.toHaveProperty('customOutlets');
    expect(doc.sections.news.value).not.toHaveProperty('customOutlets');
    controller.undo();
    await settle(700);
    expect(calls('save_news_state')).toHaveLength(2);
    expect(calls('save_news_state')[1].value).not.toHaveProperty('customOutlets');
    expect(doc.sections.news.value).toEqual(initial);
  });
});

describe('announcements after a list change', () => {
  it('add and remove refetch quietly; only a user Refresh says "Stories updated"', async () => {
    await make(newsState());
    await controller.addOutlet(URL_A);
    await settle(10);
    expect(controller.announcement).not.toBe('Stories updated');
    await controller.removeOutlet(idOf(URL_A));
    await settle(10);
    expect(controller.announcement).not.toBe('Stories updated');
    expect(calls('news_feed').every((call) => call.force === true)).toBe(true);
    await vi.advanceTimersByTimeAsync(2000);
    controller.refresh();
    await settle(10);
    expect(controller.announcement).toBe('Stories updated');
  });
});

describe('saving never carries the custom list', () => {
  it('a save made while outlets exist leaves them to Rust and keeps them in the shown state', async () => {
    await make(newsState({ customOutlets: [entry(URL_A, 'Blog')] } as never));
    controller.follow('tech');
    await settle(700);
    expect(calls('save_news_state')).toHaveLength(1);
    expect(doc.sections.news.value.customOutlets).toEqual([entry(URL_A, 'Blog')]);
    expect(controller.customOutlets).toEqual([entry(URL_A, 'Blog')]);
    expect(controller.state.followed).toEqual(['tech']);
  });
});
