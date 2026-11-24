// Browser-fixture stand-in for the Rust UI-state commands (src-tauri/src/ui_state.rs). Fixture pages of one
// browser context share the document through localStorage and hear each other's commits through a
// BroadcastChannel, the way every real window hears `ui-state:changed`. It models the contract only: per-section
// compare-and-swap, a document revision, first-writer-wins migration and the failure/newer-schema switches the
// specs use. The authority and its caps are tested in Rust.
export const NOT_HANDLED = Symbol('not-a-ui-state-command');

const DOC_KEY = '__mock_rust_ui_state_v1';
const CHANNEL = '__mock_rust_ui_state_events';
const SECTIONS = ['preferences', 'themes', 'launcherOrder', 'controlOrder'] as const;
type Section = (typeof SECTIONS)[number];
type Doc = { revision: number; sections: Record<Section, { revision: number; value: unknown }> };

function emptyDoc(): Doc {
  return { revision: 0, sections: Object.fromEntries(SECTIONS.map((name) => [name, { revision: 0, value: null }])) as Doc['sections'] };
}
function readDoc(): Doc {
  try { return JSON.parse(localStorage.getItem(DOC_KEY) ?? 'null') ?? emptyDoc(); } catch { return emptyDoc(); }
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

/** Deliver commits made by other fixture pages to this page's `ui-state:changed` listeners. */
export function onOtherPageCommit(deliver: (snapshot: unknown) => void): void {
  if (typeof BroadcastChannel === 'undefined') return;
  new BroadcastChannel(CHANNEL).onmessage = (event) => deliver(event.data);
}

export function handleUiStateCommand(command: string, args: any, deliverLocal: (snapshot: unknown) => void): unknown {
  if (command !== 'load_ui_state' && command !== 'save_ui_state' && command !== 'migrate_ui_state_if_absent') return NOT_HANDLED;
  const flags = switches();
  const doc = readDoc();
  const readOnly = flags.readOnly ?? null;
  const commit = () => {
    doc.revision += 1;
    localStorage.setItem(DOC_KEY, JSON.stringify(doc));
    const next = snapshot(doc, readOnly);
    deliverLocal(structuredClone(next));
    if (typeof BroadcastChannel !== 'undefined') { const channel = new BroadcastChannel(CHANNEL); channel.postMessage(next); channel.close(); }
    return next;
  };
  if (command === 'load_ui_state') return snapshot(doc, readOnly);
  if (readOnly) throw ipcError('unavailable', readOnly);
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
