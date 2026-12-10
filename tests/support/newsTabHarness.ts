// Harness for the island News tab component tests: a fake `ui-state` feed with a revisioned `news` section (written only by
// `save_news_state`), recording handlers for the news commands, a NewsController and the mounted IslandNewsTab at a given
// panel size. Timers stay real (testing-library's waitFor); `flush()` forces the controller's coalesced save.
import { render, waitFor } from '@testing-library/svelte';
import { flushSync, tick } from 'svelte';
import { vi } from 'vitest';
import IslandNewsTab from '../../src/components/island/IslandNewsTab.svelte';
import { NewsController } from '../../src/components/island/newsController.svelte';
import { panelLayout } from '../../src/features/island/panelLayout';
import { resetStateFeedsForTests } from '../../src/lib/stateFeed.svelte';
import { setUiStateClientForTests, uiState } from '../../src/lib/uiState';
import { tauriMocks } from '../components/setup';
import { createFakeStateFeed } from './mockStateFeed';
import { createMockIpc } from './mockIpc';
import { freshNewsState } from '../../src/features/island/newsModel';
import { PNG_1X1, newsArticle, newsFeed } from './newsFixtures';

const SECTIONS = ['preferences', 'themes', 'launcherOrder', 'controlOrder', 'searchUsage', 'searchPanel', 'weather', 'islandPanel', 'panelGeometry', 'news'] as const;
type Handler = (args: Record<string, any>) => unknown;

export interface NewsTabHarness {
  controller: NewsController;
  calls(command: string): Record<string, any>[];
  saved: unknown[];
  /** Rust's current `news` section value. */
  stored(): any;
  onFeed(handler: Handler): void;
  onArticle(handler: Handler): void;
  /**
   * Replaces the `news_add_outlet` answer (default: Rust's success path, which stores `{id, name, feedUrl}` in the section and
   * answers the outlet). A handler that throws `newsFailure(kind)` simulates a refusal; a handler may also write via `addSaved`.
   */
  onAddOutlet(handler: Handler): void;
  onRemoveOutlet(handler: Handler): void;
  /** The custom outlets Rust holds in the saved section. */
  customSaved(): Array<{ id: string; name: string; feedUrl: string }>;
  flush(): Promise<void>;
  unmount(): void;
  /** Unmounts only the tab (a tab switch): the controller keeps its state. */
  unmountView(): void;
}

let active: { stop: () => void } | null = null;

export async function mountNewsTab(options: { news?: unknown; width?: number; height?: number; feed?: Handler; article?: Handler } = {}): Promise<NewsTabHarness> {
  active?.stop();
  resetStateFeedsForTests();
  setUiStateClientForTests(null);
  const doc = {
    revision: options.news ? 1 : 0,
    sections: Object.fromEntries(SECTIONS.map((name) => [name, { revision: 0, value: null as unknown }])) as Record<(typeof SECTIONS)[number], { revision: number; value: unknown }>
  };
  if (options.news) doc.sections.news = { revision: 1, value: structuredClone(options.news) };
  const snapshot = () => structuredClone({ revision: doc.revision, readOnly: false, error: null, initial: doc.revision === 0, ...doc.sections });
  const server = createFakeStateFeed({ 'ui-state': snapshot() });
  const saved: unknown[] = [];
  let feed: Handler = options.feed ?? (() => newsFeed({ nowMs: Date.now() }));
  let article: Handler = options.article ?? (() => newsArticle('ok'));
  const customSaved = () => ((doc.sections.news.value as { customOutlets?: Array<{ id: string; name: string; feedUrl: string }> } | null)?.customOutlets ?? []);
  const writeNews = (value: unknown) => {
    doc.sections.news = { revision: doc.sections.news.revision + 1, value: structuredClone(value) };
    doc.revision += 1;
    server.publish('ui-state', snapshot());
  };
  const stableId = (url: string) => `u${[...url].reduce((hash, ch) => Math.imul(hash ^ ch.codePointAt(0)!, 0x01000193) >>> 0, 0x811c9dc5).toString(16).padStart(8, '0')}`;
  // Rust's success paths: the outlet commands are the only writers of the saved list (a new revision and a ui-state frame).
  let addOutlet: Handler = (args) => {
    const feedUrl = String(args.feedUrl);
    const entry = { id: stableId(feedUrl), name: new URL(feedUrl).hostname.replace(/^www\./, '').slice(0, 40), feedUrl };
    writeNews({ ...((doc.sections.news.value as object | null) ?? freshNewsState()), customOutlets: [...customSaved(), entry] });
    return { id: entry.id, name: entry.name, iconId: null, custom: true };
  };
  let removeOutlet: Handler = (args) => {
    const current = ((doc.sections.news.value as Record<string, any> | null) ?? freshNewsState()) as Record<string, any>;
    const { [String(args.outletId)]: _weight, ...outlets } = current.outlets ?? {};
    const rest = customSaved().filter((entry) => entry.id !== args.outletId);
    const next = { ...current, outlets, hiddenOutlets: (current.hiddenOutlets ?? []).filter((id: string) => id !== args.outletId), customOutlets: rest };
    if (rest.length === 0) delete next.customOutlets;
    writeNews(next);
    return undefined;
  };
  const ipc = createMockIpc({
    news_feed: ((args: Record<string, any>) => feed(args)) as never,
    news_article: ((args: Record<string, any>) => article(args)) as never,
    news_image: (() => PNG_1X1) as never,
    news_open_original: () => undefined,
    news_copy_link: () => undefined,
    news_add_outlet: ((args: Record<string, any>) => addOutlet(args)) as never,
    news_remove_outlet: ((args: Record<string, any>) => removeOutlet(args)) as never,
    save_news_state: ((args: Record<string, any>) => {
      const { value, expectedRevision } = args;
      if (typeof expectedRevision === 'number' && expectedRevision !== doc.sections.news.revision) throw Object.assign(new Error('stale'), { code: 'stale' });
      // Like Rust: the saved `customOutlets` win over whatever the panel sent, and an empty list is not written.
      const { customOutlets: _sent, ...rest } = structuredClone(value) as Record<string, unknown>;
      const kept = customSaved();
      const next = kept.length > 0 ? { ...rest, customOutlets: kept } : rest;
      saved.push(structuredClone(next));
      writeNews(next);
      return doc.sections.news.revision;
    }) as never,
    save_ui_state: () => { throw Object.assign(new Error('Unauthorized caller for command save_ui_state'), { code: 'unauthorized' }); }
  } as never, { strict: false });
  const tauri = tauriMocks();
  tauri.invoke.mockImplementation(server.wrap(ipc.invoke as never, 'island-panel'));
  URL.createObjectURL = vi.fn(() => 'blob:news-test') as never;
  URL.revokeObjectURL = vi.fn() as never;
  const stopUi = uiState().start();
  // The panel follows Rust's `ui-state` feed: wait for its first snapshot, as a real panel open does.
  await waitFor(() => { if (!uiState().snapshot) throw new Error('no ui-state snapshot yet'); });
  const controller = new NewsController();
  const layout = panelLayout((options.width ?? 380) - 2, (options.height ?? 600) - 2);
  const view = render(IslandNewsTab, { props: { controller, layout, open: true } });
  const stopTimers = controller.start();
  let viewMounted = true;
  const unmountView = () => {
    if (!viewMounted) return;
    viewMounted = false;
    view.unmount();
  };
  const stop = () => {
    stopTimers();
    controller.release();
    unmountView();
    stopUi();
    resetStateFeedsForTests();
    setUiStateClientForTests(null);
  };
  active = { stop };
  await tick();
  flushSync();
  return {
    controller,
    calls: (command) => ipc.argsOf(command as never) as Record<string, any>[],
    saved,
    stored: () => doc.sections.news.value,
    onFeed: (handler) => { feed = handler; },
    onArticle: (handler) => { article = handler; },
    onAddOutlet: (handler) => { addOutlet = handler; },
    onRemoveOutlet: (handler) => { removeOutlet = handler; },
    customSaved,
    flush: () => controller.flush(),
    unmount: () => { stop(); active = null; },
    unmountView
  };
}

export function stopNewsTab() {
  active?.stop();
  active = null;
}
