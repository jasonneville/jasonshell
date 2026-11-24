// A behavioural stand-in for src-tauri/src/ui_state.rs (the real store has its own Rust tests):
// per-section revisions with compare-and-swap, a document revision that orders pushed
// snapshots, first-writer-wins migration, the same shape/size caps, and a change feed that
// reaches every attached "window" (UiStateClient) the way `ui-state:changed` does.
import { UiStateClient } from '../../dist-tests/lib/uiState.js';

const SECTIONS = ['preferences', 'themes', 'launcherOrder', 'controlOrder'];

export function memoryStorage(entries = []) {
  const values = new Map(entries);
  const writes = [];
  return {
    values, writes,
    getItem: (key) => values.get(key) ?? null,
    setItem: (key, value) => { writes.push([key, value]); values.set(key, value); }
  };
}

function ipcError(code, message) {
  return Object.assign(new Error(message), { code });
}

function validate(section, value) {
  const bad = (message) => { throw ipcError('invalid', message); };
  if (section === 'preferences') {
    if (!value || typeof value !== 'object' || Array.isArray(value)) bad('UI preferences must be an object');
    if (JSON.stringify(value).length > 64 * 1024) bad('UI preferences exceed 64KiB');
  } else if (section === 'themes') {
    if (!value || value.version !== 1) bad('Unsupported theme schema');
    if (JSON.stringify(value).length > 512 * 1024) bad('Saved themes exceed 512KiB');
    if (typeof value.selectedId !== 'string' || !value.selectedId) bad('Saved themes need a selected theme id');
    if (!Array.isArray(value.customThemes) || value.customThemes.length > 100) bad('At most 100 custom themes are supported');
    if (new Set(value.customThemes.map((theme) => theme.id)).size !== value.customThemes.length) bad('Duplicate custom theme IDs');
  } else if (!Array.isArray(value) || value.some((item) => typeof item !== 'string' || !item)) {
    bad('Order lists hold non-empty strings');
  }
}

export function createFakeRust({ readOnly = null } = {}) {
  const doc = { revision: 0, sections: Object.fromEntries(SECTIONS.map((name) => [name, { revision: 0, value: null }])) };
  const windows = new Set();
  const state = { saves: 0, loads: 0, migrations: 0, failNextSave: null, failLoads: false, failMigrations: 0, failFirstLoads: 0, order: [] };
  const snapshot = () => structuredClone({
    revision: doc.revision, readOnly: readOnly !== null, error: readOnly, initial: doc.revision === 0 && readOnly === null,
    ...doc.sections
  });
  const publish = () => { const next = snapshot(); for (const handler of [...windows]) handler(structuredClone(next)); return next; };
  const transportFor = () => {
    let handler = null;
    return {
      async load() { state.loads += 1; if (state.failFirstLoads > 0) { state.failFirstLoads -= 1; throw ipcError('unavailable', 'offline'); } if (state.failLoads) throw ipcError('unavailable', 'offline'); return snapshot(); },
      async save({ section, expectedRevision, value }) {
        state.order.push(`save:${section}`);
        if (state.failNextSave) { const error = state.failNextSave; state.failNextSave = null; throw error; }
        if (readOnly) throw ipcError('unavailable', readOnly);
        validate(section, value);
        if (doc.sections[section].revision !== expectedRevision) throw ipcError('stale', `Saved ${section} changed in another window; reload and retry`);
        doc.sections[section] = { revision: expectedRevision + 1, value: structuredClone(value) };
        doc.revision += 1; state.saves += 1;
        return publish();
      },
      async migrate(request) {
        state.migrations += 1;
        state.order.push('migrate');
        if (readOnly) throw ipcError('unavailable', readOnly);
        let changed = false;
        const skipped = [];
        if (state.failMigrations > 0) { state.failMigrations -= 1; throw ipcError('unavailable', 'migration refused'); }
        for (const section of SECTIONS) {
          const value = request[section];
          if (value == null || doc.sections[section].revision !== 0) continue;
          try { validate(section, value); } catch { skipped.push(section); continue; }
          doc.sections[section] = { revision: 1, value: structuredClone(value) };
          changed = true;
        }
        if (changed) { doc.revision += 1; return { snapshot: publish(), skipped }; }
        return { snapshot: snapshot(), skipped };
      },
      async listen(next) { handler = next; windows.add(handler); return () => { windows.delete(handler); }; }
    };
  };
  /** One renderer window: its own client and first-paint cache, sharing this "Rust" store. */
  const window = (storage = memoryStorage(), retryDelays = []) => ({ client: new UiStateClient(transportFor(), () => storage, retryDelays), storage });
  return { doc, state, snapshot, window, publish };
}

/** Start a window's sync and wait until the initial load settled. */
export async function started(win, migration) {
  const stop = win.client.start(migration);
  await win.client.whenSettled();
  for (let turn = 0; turn < 20; turn += 1) await Promise.resolve();
  await new Promise((resolve) => setTimeout(resolve, 0));
  return stop;
}
