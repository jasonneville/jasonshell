// In-memory stand-in for the Rust UI-state commands (src-tauri/src/ui_state.rs) for component tests:
// `load_ui_state`, `save_ui_state` (per-section compare-and-swap) and `migrate_ui_state_if_absent`,
// with `ui-state:changed` pushed on the mock event bus exactly as Rust does after a commit.
import { setUiStateClientForTests, uiState } from '../../src/lib/uiState';
import type { MockEvents } from './mockIpc';

const SECTIONS = ['preferences', 'themes', 'launcherOrder', 'controlOrder'] as const;
type Section = (typeof SECTIONS)[number];

export interface UiStateIpc {
  handlers: Record<string, (args: any) => unknown>;
  /** Current stored value of a section (what Rust holds). */
  value<T = unknown>(section: Section): T | null;
  revision(section: Section): number;
  /** Put a value into the store as if an earlier run had saved it. */
  seed(section: Section, value: unknown): void;
  /** Make the next `save_ui_state` fail with this error. */
  failNextSave(error: Error): void;
  saves(): number;
}

let stopFollowing: (() => void) | null = null;

export function createUiStateIpc(events: MockEvents): UiStateIpc {
  // Each test gets a fresh client (the real one is a per-window singleton) that follows Rust the way
  // `App.svelte` makes every window follow it.
  stopFollowing?.();
  setUiStateClientForTests(null);
  stopFollowing = uiState().start();
  const doc = { revision: 0, sections: Object.fromEntries(SECTIONS.map((name) => [name, { revision: 0, value: null as unknown }])) as Record<Section, { revision: number; value: unknown }> };
  let failure: Error | null = null;
  let saves = 0;
  const snapshot = () => structuredClone({ revision: doc.revision, readOnly: false, error: null, initial: doc.revision === 0, ...doc.sections });
  const publish = () => { const next = snapshot(); void events.emit('ui-state:changed', next); return next; };
  const stale = (name: string) => Object.assign(new Error(`Saved ${name} changed in another window; reload and retry`), { code: 'stale' });
  return {
    handlers: {
      load_ui_state: () => snapshot(),
      save_ui_state: ({ request }) => {
        if (failure) { const error = failure; failure = null; throw error; }
        const { section, expectedRevision, value } = request as { section: Section; expectedRevision: number; value: unknown };
        if (doc.sections[section].revision !== expectedRevision) throw stale(section);
        doc.sections[section] = { revision: expectedRevision + 1, value: structuredClone(value) };
        doc.revision += 1;
        saves += 1;
        return publish();
      },
      migrate_ui_state_if_absent: ({ request }) => {
        let changed = false;
        for (const name of SECTIONS) {
          const value = (request as Record<string, unknown>)[name];
          if (value == null || doc.sections[name].revision !== 0) continue;
          doc.sections[name] = { revision: 1, value: structuredClone(value) };
          changed = true;
        }
        if (changed) { doc.revision += 1; return { snapshot: publish(), skipped: [] }; }
        return { snapshot: snapshot(), skipped: [] };
      }
    },
    value: <T>(section: Section) => (doc.sections[section].value as T | null),
    revision: (section) => doc.sections[section].revision,
    // As if another window saved: the change is pushed to every listening window.
    seed(section, value) { doc.sections[section] = { revision: doc.sections[section].revision + 1, value: structuredClone(value) }; doc.revision += 1; publish(); },
    failNextSave(error) { failure = error; },
    saves: () => saves
  };
}
