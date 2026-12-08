// Browser-fixture stand-in for the Rust UI-state commands (src-tauri/src/ui_state.rs) and the `ui-state` state feed.
// Fixture pages of one browser context share the document through localStorage and hear each other's commits through
// a BroadcastChannel, the way every real window follows the feed. It models the contract only: per-section
// compare-and-swap, a document revision, first-writer-wins migration, the feed subscription (one immediate frame, one
// frame per commit) and the failure/newer-schema switches the specs use. The authority and its caps are tested in Rust.
export const NOT_HANDLED = Symbol('not-a-ui-state-command');

const DOC_KEY = '__mock_rust_ui_state_v1';
const CHANNEL = '__mock_rust_ui_state_events';
const SECTIONS = ['preferences', 'themes', 'launcherOrder', 'controlOrder', 'searchUsage', 'searchPanel', 'weather', 'islandPanel'] as const;
type Section = (typeof SECTIONS)[number];
type Doc = { revision: number; sections: Record<Section, { revision: number; value: unknown }> };
type FeedChannel = { onmessage: (message: unknown) => void };

function emptyDoc(): Doc {
  return { revision: 0, sections: Object.fromEntries(SECTIONS.map((name) => [name, { revision: 0, value: null }])) as Doc['sections'] };
}
function readDoc(): Doc {
  try {
    const stored = JSON.parse(localStorage.getItem(DOC_KEY) ?? 'null') as Partial<Doc> | null;
    if (!stored) return emptyDoc();
    // A document stored before a section existed (a seeded onboarding doc, an older fixture) gets it as absent.
    const doc = emptyDoc();
    doc.revision = typeof stored.revision === 'number' ? stored.revision : 0;
    for (const name of SECTIONS) doc.sections[name] = stored.sections?.[name] ?? doc.sections[name];
    return doc;
  } catch { return emptyDoc(); }
}
function snapshot(doc: Doc, readOnly: string | null) {
  return { revision: doc.revision, readOnly: readOnly !== null, error: readOnly, initial: doc.revision === 0 && readOnly === null, ...doc.sections };
}
function ipcError(code: string, message: string) {
  return Object.assign(new Error(message), { code });
}

/** Fixture switches: `window.__mockRust = { failNextSave: 'message', readOnly: 'reason' }`. */
function switches(): { failNextSave?: string; readOnly?: string } {
  return ((window as unknown as { __mockRust?: object }).__mockRust ??= {});
}

/** This page's `ui-state` subscriber (the store of a window subscribes once). */
let subscription: { owner: number; channel: FeedChannel; version: number } | null = null;

/** Send `payload` to this page's `ui-state` subscriber as the next feed frame. */
export function pushUiStateSnapshot(payload: unknown): void {
  if (!subscription) return;
  subscription.version += 1;
  subscription.channel.onmessage({ kind: 'snapshot', topic: 'ui-state', owner: subscription.owner, epoch: 1, version: subscription.version, payload });
}

/** Deliver commits made by other fixture pages to this page's `ui-state` feed. */
export function onOtherPageCommit(deliver: (snapshot: unknown) => void = pushUiStateSnapshot): void {
  if (typeof BroadcastChannel === 'undefined') return;
  new BroadcastChannel(CHANNEL).onmessage = (event) => deliver(event.data);
}

/** The three feed commands for the `ui-state` topic, then the save and migrate commands. */
export function handleUiStateCommand(command: string, args: any): unknown {
  const flags = switches();
  const doc = readDoc();
  const readOnly = flags.readOnly ?? null;
  if (command === 'subscribe_state' && args.topic === 'ui-state') {
    subscription = { owner: Number(args.owner), channel: args.channel as FeedChannel, version: 0 };
    const first = snapshot(doc, readOnly);
    queueMicrotask(() => pushUiStateSnapshot(first));
    return { epoch: 1, version: 0 };
  }
  if ((command === 'ack_state' || command === 'unsubscribe_state') && args.topic === 'ui-state') {
    if (command === 'unsubscribe_state' && subscription?.owner === Number(args.owner)) subscription = null;
    return undefined;
  }
  if (command !== 'save_ui_state' && command !== 'migrate_ui_state_if_absent' && command !== 'save_weather_state') return NOT_HANDLED;
  const commit = () => {
    doc.revision += 1;
    localStorage.setItem(DOC_KEY, JSON.stringify(doc));
    const next = snapshot(doc, readOnly);
    pushUiStateSnapshot(structuredClone(next));
    if (typeof BroadcastChannel !== 'undefined') { const channel = new BroadcastChannel(CHANNEL); channel.postMessage(next); channel.close(); }
    return next;
  };
  if (readOnly) throw ipcError('unavailable', readOnly);
  if (command === 'save_weather_state') {
    // The island panel's own writer (it has no `save_ui_state` grant): only the `weather` section, optional CAS, returns the new revision.
    const { value, expectedRevision } = args as { value: unknown; expectedRevision?: number | null };
    if (flags.failNextSave) { const message = flags.failNextSave; delete flags.failNextSave; throw ipcError('io', message); }
    const current = doc.sections.weather.revision;
    if (typeof expectedRevision === 'number' && expectedRevision !== current) throw ipcError('stale', 'Saved weather changed in another window; reload and retry');
    doc.sections.weather = { revision: current + 1, value };
    commit();
    return current + 1;
  }
  if (command === 'save_ui_state') {
    const { section, expectedRevision, value } = args.request as { section: Section; expectedRevision: number; value: unknown };
    if (flags.failNextSave) { const message = flags.failNextSave; delete flags.failNextSave; throw ipcError('io', message); }
    if (doc.sections[section].revision !== expectedRevision) throw ipcError('stale', `Saved ${section} changed in another window; reload and retry`);
    doc.sections[section] = { revision: expectedRevision + 1, value };
    return commit();
  }
  let changed = false;
  for (const name of SECTIONS) {
    const value = (args.request as Record<string, unknown>)[name];
    if (value == null || doc.sections[name].revision !== 0) continue;
    doc.sections[name] = { revision: 1, value };
    changed = true;
  }
  return { snapshot: changed ? commit() : snapshot(doc, readOnly), skipped: [] };
}

/** Put a value into a section of the shared document before the page starts (once: an existing section is left alone, so a reload keeps what the page saved). */
export function seedSectionOnce(name: Section, value: unknown): void {
  try {
    const doc = readDoc();
    if (doc.sections[name].revision !== 0) return;
    doc.sections[name] = { revision: 1, value };
    doc.revision += 1;
    localStorage.setItem(DOC_KEY, JSON.stringify(doc));
  } catch { /* storage unavailable: the fixture starts without the seed */ }
}

/**
 * A fresh document is a first run and opens Settings on "Get started" (PRD-55), which hides the page a fixture's journey
 * drives. Fixtures about other pages call this before mounting so they start from a completed tour; it leaves an existing
 * document (a reload, a second page of the same context) untouched. tests/browser/specs/onboarding.spec.mjs covers the first run.
 */
export function seedCompletedOnboarding(): void {
  try {
    if (localStorage.getItem(DOC_KEY)) return;
    const empty = { revision: 0, value: null };
    localStorage.setItem(DOC_KEY, JSON.stringify({ revision: 1, sections: { preferences: { revision: 1, value: { onboarding: { completedVersion: 1 } } }, themes: empty, launcherOrder: empty, controlOrder: empty, searchUsage: empty, searchPanel: empty } }));
  } catch { /* storage unavailable: the fixture then starts as a first run */ }
}
