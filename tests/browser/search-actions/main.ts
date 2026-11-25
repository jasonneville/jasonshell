import '../../../src/app.css';
import { emit } from '@tauri-apps/api/event';
import { mount } from 'svelte';
import SearchPanelSurface from '../../../src/components/SearchPanelSurface.svelte';
import type { SearchPanelPayload, SearchPanelResult } from '../../../src/lib/searchPanel';
import { installPageMockIpc } from '../support/pageMockIpc';

type Action = { id: string; label: string; shortcutHint: string | null; danger: boolean };
type LedgerEntry = { kind: 'relay' | 'native'; name: string; payload?: unknown };
type ActionRequest = { requestId: string; resultId: string; recordKey: string; sequence: number; actionId: string; confirmationToken?: string };

const act = (id: string, label: string, danger = false, shortcutHint: string | null = null): Action => ({ id, label, shortcutHint, danger });
const FILE_ACTIONS = [act('open', 'Open', false, 'Enter'), act('openFileLocation', 'Open file location'), act('copyPath', 'Copy path'), act('copyName', 'Copy name')];
const WINDOW_ACTIONS = [act('focus', 'Focus window'), act('minimize', 'Minimize'), act('maximize', 'Maximize'), act('snapLeft', 'Snap left'), act('snapRight', 'Snap right'), act('requestClose', 'Close window', true)];

const rows: SearchPanelResult[] = [
  { id: 'everything:report', kind: 'file', providerId: 'everything', title: 'report.docx', path: 'C:\\data\\report.docx', recordKey: 'file:report' },
  { id: 'window:4660', kind: 'window', providerId: 'openWindows', title: 'Notes - Editor', recordKey: 'window:4660' },
  { id: 'everything:budget', kind: 'file', providerId: 'everything', title: 'budget.xlsx', path: 'C:\\data\\budget.xlsx', recordKey: 'file:budget' }
].map((row) => ({ subtitle: 'Fixture result', terms: '', priority: 0, ...row })) as SearchPanelResult[];

let payload: SearchPanelPayload = { query: 'rep', results: rows, selectedIndex: 0, statusMessage: '', presentation: 'centered', phase: 'complete', sequence: 7 };
const ledger: LedgerEntry[] = [];
let pending: { token: string; resultId: string; actionId: string } | null = null;
let tokenCounter = 0;
let listLatencyMs = 0;

const actionsFor = (resultId: string) => (resultId.startsWith('window:') ? WINDOW_ACTIONS : FILE_ACTIONS);

/** Stand-in for Rust `run_search_result_action`: re-resolve id + record key + sequence, then danger two-step. */
function run(request: ActionRequest) {
  const row = payload.results.find((candidate) => candidate.id === request.resultId && candidate.recordKey === request.recordKey);
  if (request.sequence !== payload.sequence) return { outcome: 'refused', code: 'staleSequence', message: 'Results changed. Search again.' };
  if (!row) return { outcome: 'refused', code: 'resultGone', message: 'Result is no longer available' };
  const action = actionsFor(row.id).find((candidate) => candidate.id === request.actionId);
  if (!action) return { outcome: 'refused', code: 'notOffered', message: 'That action is not available for this result.' };
  if (action.danger) {
    if (!request.confirmationToken) {
      pending = { token: `token-${(tokenCounter += 1)}`, resultId: row.id, actionId: action.id };
      return { outcome: 'needsConfirmation', token: pending.token, prompt: `Ask “${row.title}” to close?` };
    }
    const valid = pending && pending.token === request.confirmationToken && pending.resultId === row.id && pending.actionId === action.id;
    pending = null;
    if (!valid) return { outcome: 'refused', code: 'confirmationInvalid', message: 'Confirmation expired. Try again.' };
  }
  ledger.push({ kind: 'native', name: `${action.id}:${row.id}` });
  return { outcome: 'done', message: null, closePanel: action.id !== 'copyPath' && action.id !== 'copyName' };
}

const handlers = {
  get_search_panel_payload: () => payload,
  hide_search_panel: () => { ledger.push({ kind: 'native', name: 'hide_search_panel' }); },
  resize_search_panel: () => undefined,
  list_search_result_actions: async (args: { request: { resultId: string; recordKey: string; sequence: number } }) => {
    if (listLatencyMs) await new Promise((resolve) => setTimeout(resolve, listLatencyMs));
    const { resultId, recordKey, sequence } = args.request;
    const row = payload.results.find((candidate) => candidate.id === resultId && candidate.recordKey === recordKey);
    if (!row || sequence !== payload.sequence) throw new Error('Result is no longer available');
    return actionsFor(resultId);
  },
  relay_shell_event: ({ event }: { event: { event: string; payload?: unknown } }) => {
    ledger.push({ kind: 'relay', name: event.event, payload: event.payload });
    if (event.event === 'search-panel:select') {
      // Rust owns the selection: the top bar applies it and republishes the payload.
      payload = { ...payload, selectedIndex: (event.payload as { resultIndex: number }).resultIndex };
      setTimeout(() => void emit('search-panel:update', payload), 0);
    }
    if (event.event === 'search-panel:action') {
      const request = event.payload as ActionRequest;
      // The top bar answers asynchronously, as the real relay + invoke round trip does.
      setTimeout(() => void emit('search-panel:action-result', { requestId: request.requestId, response: run(request) }), 5);
    }
  }
};

// Commands the generated bindings must know before this fixture can run (Tier 3 item 3).
const REQUIRED = ['list_search_result_actions', 'run_search_result_action'];
const missingCommands: string[] = [];
const ipc = installPageMockIpc({ get_search_panel_payload: handlers.get_search_panel_payload, hide_search_panel: handlers.hide_search_panel, resize_search_panel: handlers.resize_search_panel, relay_shell_event: handlers.relay_shell_event } as never, { label: 'search-panel', strict: false });
for (const command of REQUIRED) {
  try {
    if (command === 'list_search_result_actions') (ipc.on as (name: string, handler: unknown) => void)(command, handlers.list_search_result_actions);
    else (ipc.on as (name: string, handler: unknown) => void)(command, () => { throw new Error('the panel must not call run_search_result_action itself'); });
  } catch {
    missingCommands.push(command);
  }
}

mount(SearchPanelSurface, { target: document.getElementById('surface')! });

Object.assign(window, {
  searchActionsFixture: {
    missingCommands,
    ledger,
    calls: ipc.calls,
    rows: () => payload.results.map((row) => ({ id: row.id, recordKey: row.recordKey })),
    setListLatency: (ms: number) => { listLatencyMs = ms; },
    /** A streaming payload: merge into the current one and push it like `search-panel:update`. */
    publish: async (changes: Partial<SearchPanelPayload>) => { payload = { ...payload, ...changes }; await emit('search-panel:update', payload); },
    resultsWithExtraFirst: () => [{ ...rows[0], id: 'everything:new', recordKey: 'file:new', title: 'new.docx' }, ...rows]
  }
});
