import { invoke } from '../ipc/invoke.js';
import { serialInvoke } from './ipcLane.js';
import { IPC_COMMANDS } from '../ipc/commands.js';
import {
  coerceQuickCommandInputs,
  isSecretLikeText,
  validateQuickCommandInputs,
  type QuickCommandInput
} from './quickCommandInputs.js';

export type { QuickCommandInput } from './quickCommandInputs.js';

export const QUICK_COMMAND_MODES = ['direct', 'commandBlock'] as const;
export type QuickCommandMode = (typeof QUICK_COMMAND_MODES)[number];

export const QUICK_COMMAND_ORDER_LEGACY = 0 as const;
export const QUICK_COMMAND_ORDER_VERSION = 1 as const;
export type QuickCommandOrderVersion = typeof QUICK_COMMAND_ORDER_LEGACY | typeof QUICK_COMMAND_ORDER_VERSION;

export const QUICK_COMMAND_COMPLETION_SOUNDS = [
  'droplet',
  'confirmation-trill',
  'quiet-tick',
  'kalimba-pluck',
  'marimba-fifth',
  'warm-fm-bell',
  'settle'
] as const;
export type QuickCommandCompletionSound = (typeof QUICK_COMMAND_COMPLETION_SOUNDS)[number];
export const DEFAULT_QUICK_COMMAND_COMPLETION_SOUND: QuickCommandCompletionSound = 'droplet';
export const QUICK_COMMAND_COMPLETION_SOUND_OPTIONS: readonly { value: QuickCommandCompletionSound; label: string }[] = [
  { value: 'droplet', label: 'Droplet' },
  { value: 'confirmation-trill', label: 'Confirmation Trill' },
  { value: 'quiet-tick', label: 'Quiet Tick' },
  { value: 'kalimba-pluck', label: 'Kalimba Pluck' },
  { value: 'marimba-fifth', label: 'Marimba Fifth' },
  { value: 'warm-fm-bell', label: 'Warm FM Bell' },
  { value: 'settle', label: 'Settle' }
];

export type QuickCommandRunId = string;

export interface QuickCommandEntry {
  id: string;
  label: string;
  mode: QuickCommandMode;
  targetPath: string;
  args: string[];
  commands: string[];
  cwd: string | null;
  artifactLocation: string | null;
  /** Declared console inputs. Omitted (never an empty array) when the entry declares none. */
  inputs?: QuickCommandInput[];
}

export interface QuickCommandTranscriptEntry {
  kind: string;
  body: string;
  requestId: string | null;
  prompt: string | null;
  secret: boolean;
  redacted: boolean;
  maxLength?: number;
  sequence: number;
  atEpochMs: number;
  pending: boolean;
}

export interface QuickCommandRunHistoryEntry {
  runId: QuickCommandRunId;
  commandId: string;
  startedAtEpochMs: number;
  finishedAtEpochMs: number;
  processId: number;
  exitCode: number | null;
  stdout: string;
  stderr: string;
  stdoutTruncated: boolean;
  stderrTruncated: boolean;
  running: boolean;
  transcript: QuickCommandTranscriptEntry[];
}

export interface QuickCommandsSettings {
  orderVersion: QuickCommandOrderVersion;
  entries: QuickCommandEntry[];
  history: QuickCommandRunHistoryEntry[];
  listWidth: number;
  completionSound: QuickCommandCompletionSound;
}

/** One value for a declared input. Secrets travel here only for the run that asked for them; never stored. */
export interface QuickCommandInputValue {
  name: string;
  value: string;
}

export interface RunQuickCommandRequest {
  id: string;
  /** Omitted (the old `{ id }` shape) when the command declares no inputs or none were supplied. */
  inputs?: QuickCommandInputValue[];
}

/** A remembered text value (Rust-owned store; secrets are never remembered). */
export interface RememberedQuickCommandValue {
  name: string;
  value: string;
}

export interface QuickCommandSpawnResult {
  runId: QuickCommandRunId;
  processId: number;
}

export interface StopQuickCommandRequest {
  id: string;
  runId: QuickCommandRunId;
  processId: number;
}

export interface SendQuickCommandInputRequest {
  id: string;
  runId: QuickCommandRunId;
  processId: number;
  requestId: string;
  value: string;
  secret: boolean;
  maxLength: number;
}

export interface QuickCommandRunUpdatedEvent extends QuickCommandTranscriptEntry {
  runId: QuickCommandRunId;
  commandId: string;
  processId: number;
}

export interface QuickCommandPendingInputRequest {
  runId: QuickCommandRunId;
  commandId: string;
  processId: number;
  requestId: string;
  kind: string;
  prompt: string;
  secret: boolean;
  redacted: boolean;
  maxLength: number;
  sequence?: number;
  atEpochMs?: number;
  pending?: boolean;
}

export type ListQuickCommandHistoryRequest = { id?: string };

type ShellSettingsRecord = Record<string, unknown> & {
  quickCommands?: unknown;
};

const DEFAULT_QUICK_COMMANDS_SETTINGS: QuickCommandsSettings = {
  orderVersion: QUICK_COMMAND_ORDER_VERSION,
  entries: [],
  history: [],
  listWidth: 180,
  completionSound: DEFAULT_QUICK_COMMAND_COMPLETION_SOUND
};
const MIN_QUICK_COMMANDS_LIST_WIDTH = 128;
const MAX_QUICK_COMMANDS_LIST_WIDTH = 420;

const DEFAULT_MAX_QUICK_COMMAND_INPUT_LENGTH = 4096;
const MIN_QUICK_COMMAND_INPUT_LENGTH = 1;
const MAX_QUICK_COMMAND_INPUT_LENGTH = 16384;
const QUICK_COMMAND_HISTORY_LIMIT = 20;
const QUICK_COMMAND_TRANSCRIPT_LIMIT = 256;

type RunChronology = Pick<QuickCommandRunHistoryEntry, 'startedAtEpochMs' | 'finishedAtEpochMs' | 'processId' | 'runId'>;
type HistoryWatermark = { retiredThrough: RunChronology | null; eventEpochMs: number };
// Weak ownership follows the current renderer snapshot, not the lifetime of the module.
const historyWatermarks = new WeakMap<readonly QuickCommandRunHistoryEntry[], HistoryWatermark>();
const inputControls = new WeakMap<object, { sequence: number; pending: QuickCommandPendingInputRequest | null }>();

export function defaultQuickCommandsSettings(): QuickCommandsSettings {
  return { ...DEFAULT_QUICK_COMMANDS_SETTINGS };
}

export function coerceQuickCommandsSettings(value: unknown): QuickCommandsSettings {
  const record = asRecord(value);
  const rawEntries = Array.isArray(record?.entries) ? record.entries : [];
  const rawHistory = Array.isArray(record?.history) ? record.history : [];
  const entries = rawEntries
    .map((entry, index) => coerceQuickCommandEntry(entry, index))
    .filter((entry): entry is QuickCommandEntry => entry !== null);
  const history = rawHistory
    .map((entry, index) => coerceLegacyQuickCommandRunHistoryEntry(entry, index))
    .filter((entry): entry is QuickCommandRunHistoryEntry => entry !== null)
    .sort(sortQuickCommandHistoryEntries);

  const seen = new Set<string>();
  for (const entry of entries) {
    if (seen.has(entry.id)) {
      throw new Error(`Quick command id must be unique: ${entry.id}`);
    }
    seen.add(entry.id);
  }
  return {
    orderVersion: normalizeQuickCommandOrderVersion(record?.orderVersion),
    entries,
    history,
    listWidth: normalizeQuickCommandsListWidth(record?.listWidth),
    completionSound: normalizeQuickCommandCompletionSound(record?.completionSound)
  };
}

export function normalizeQuickCommandCompletionSound(value: unknown): QuickCommandCompletionSound {
  return QUICK_COMMAND_COMPLETION_SOUNDS.find((id) => id === value) ?? DEFAULT_QUICK_COMMAND_COMPLETION_SOUND;
}

export function normalizeQuickCommandOrderVersion(value: unknown): QuickCommandOrderVersion {
  if (value === undefined || value === null || value === QUICK_COMMAND_ORDER_LEGACY) {
    return QUICK_COMMAND_ORDER_LEGACY;
  }
  if (value === QUICK_COMMAND_ORDER_VERSION) {
    return QUICK_COMMAND_ORDER_VERSION;
  }
  throw new Error(`unsupported quick command order version: ${String(value)}`);
}

export function normalizeQuickCommandsListWidth(value: unknown): number {
  if (typeof value !== 'number' || !Number.isFinite(value)) return DEFAULT_QUICK_COMMANDS_SETTINGS.listWidth;
  return Math.round(Math.min(Math.max(value, MIN_QUICK_COMMANDS_LIST_WIDTH), MAX_QUICK_COMMANDS_LIST_WIDTH));
}

export function parseQuickCommandArgsTextarea(value: string): string[] {
  return value.split(/\r?\n/u).map((line) => line.trim()).filter(Boolean);
}

export function formatQuickCommandArgsTextarea(args: readonly string[]): string {
  return args.map((value) => value.trim()).filter(Boolean).join('\n');
}

export function parseQuickCommandCommandsTextarea(value: string): string[] {
  return value.split(/\r?\n/u).map((line) => line.trim()).filter(Boolean);
}

export function formatQuickCommandCommandsTextarea(commands: readonly string[]): string {
  return commands.map((value) => value.trim()).filter(Boolean).join('\n');
}

export function nextDuplicateQuickCommandLabel(label: string, existingLabels: readonly string[]): string {
  const base = label.trim();
  const normalized = new Set(existingLabels.map((value) => value.trim().toLowerCase()));
  let suffix = 1;
  let candidate = `${base} (${suffix})`;
  while (normalized.has(candidate.trim().toLowerCase())) {
    suffix += 1;
    candidate = `${base} (${suffix})`;
  }
  return candidate;
}

export function nextUniqueQuickCommandId(label: string, existingIds: readonly string[]): string {
  const base = asSlug(label);
  if (!base) return '';
  const ids = new Set(existingIds.map((value) => value.trim().toLowerCase()));
  let suffix = 0;
  let candidate = base;
  while (ids.has(candidate.toLowerCase())) {
    suffix += 1;
    candidate = `${base}-${suffix}`;
  }
  return candidate;
}

/** Return stable IDs in authoritative display order. */
export function captureQuickCommandOrder(entries: readonly QuickCommandEntry[]): string[] {
  return entries.map((entry) => entry.id);
}

export function sameQuickCommandOrder(entries: readonly QuickCommandEntry[], baseline: readonly string[]): boolean {
  return entries.length === baseline.length && entries.every((entry, index) => entry.id === baseline[index]);
}

/** Move one entry by stable ID. Numeric destinations are final indexes; string destinations insert before that ID. */
export function moveQuickCommandById(
  entries: readonly QuickCommandEntry[],
  id: string,
  destination: number | string | null
): QuickCommandEntry[] {
  const sourceIndex = entries.findIndex((entry) => entry.id === id);
  if (sourceIndex < 0) return [...entries];

  const withoutEntry = entries.filter((entry) => entry.id !== id);
  if (destination === id) return [...entries];
  const requestedIndex = typeof destination === 'number'
    ? destination
    : destination === null
      ? withoutEntry.length
      : withoutEntry.findIndex((entry) => entry.id === destination);
  if (requestedIndex < 0) return [...entries];

  const targetIndex = Math.min(Math.max(Math.trunc(requestedIndex), 0), withoutEntry.length);
  withoutEntry.splice(targetIndex, 0, entries[sourceIndex]);
  return withoutEntry;
}

/** Stable, one-time migration order. Equal labels retain their prior array order. */
export function sortQuickCommandsForLegacyMigration(entries: readonly QuickCommandEntry[]): QuickCommandEntry[] {
  return entries
    .map((entry, index) => ({ entry, index }))
    .sort((left, right) => left.entry.label.localeCompare(right.entry.label) || left.index - right.index)
    .map(({ entry }) => entry);
}
export async function loadQuickCommandsSettings(): Promise<QuickCommandsSettings> {
  const settings = await invoke<ShellSettingsRecord>(IPC_COMMANDS.loadShellSettings);
  return coerceQuickCommandsSettings(settings.quickCommands ?? DEFAULT_QUICK_COMMANDS_SETTINGS);
}

// Rust persists only entries and listWidth from this call; the completion sound is owned by Settings.
export async function saveQuickCommandsSettings(
  quickCommands: Omit<QuickCommandsSettings, 'completionSound'> & Partial<Pick<QuickCommandsSettings, 'completionSound'>>
): Promise<QuickCommandsSettings> {
  const normalized = {
    ...coerceQuickCommandsSettings(quickCommands),
    orderVersion: QUICK_COMMAND_ORDER_VERSION
  } satisfies QuickCommandsSettings;
  const saved = await serialInvoke('settings', () =>
    invoke<QuickCommandsSettings>(IPC_COMMANDS.saveQuickCommandsSettings, {
      quickCommands: normalized
    })
  );
  return coerceQuickCommandsSettings(saved);
}

export function quickCommandRunRequest(id: string, inputs?: QuickCommandInputValue[]): RunQuickCommandRequest {
  const normalizedId = normalizeNonEmpty(id, 'Quick command id');
  return inputs && inputs.length > 0 ? { id: normalizedId, inputs } : { id: normalizedId };
}

export function runQuickCommand(request: RunQuickCommandRequest): Promise<QuickCommandSpawnResult> {
  const normalized = quickCommandRunRequest(request.id, request.inputs);
  return invoke<QuickCommandSpawnResult>(IPC_COMMANDS.runQuickCommand, { request: normalized });
}

/** Remembered text values for one command, from Rust. A missing or malformed reply is "nothing remembered". */
export async function getQuickCommandInputMemory(id: string): Promise<RememberedQuickCommandValue[]> {
  const reply = await invoke<unknown>(IPC_COMMANDS.getQuickCommandInputMemory, {
    request: { id: normalizeNonEmpty(id, 'Quick command id') }
  });
  if (!Array.isArray(reply)) return [];
  return reply.flatMap((item): RememberedQuickCommandValue[] => {
    if (typeof item !== 'object' || item === null) return [];
    const { name, value } = item as Record<string, unknown>;
    return typeof name === 'string' && typeof value === 'string' ? [{ name, value }] : [];
  });
}

/**
 * Rust's run list read fresh: the `quick-command-history` feed subscribes afresh and its first frame is the
 * current list (live runs plus the saved history, newest first, bounded). The panel keeps that feed started for
 * its lifetime; `id` filters to one command's runs on this side.
 */
export async function readQuickCommandHistory(request: ListQuickCommandHistoryRequest = {}): Promise<QuickCommandRunHistoryEntry[]> {
  // Loaded on demand: the store is a Svelte rune module, which plain node tests of this file cannot import.
  const { stateFeed } = await import('./stateFeed.svelte');
  const runs = await stateFeed('quick-command-history').refresh();
  const id = request.id?.trim();
  return id ? runs.filter((run) => run.commandId === id) : runs;
}

export function sendQuickCommandInput(request: SendQuickCommandInputRequest): Promise<void> {
  const normalized = normalizeQuickCommandInputRequest(request);
  // One ordered stream per run: a stalled run never delays another run's input.
  return serialInvoke(`quick-command-input:${normalized.runId}`, () =>
    invoke<void>(IPC_COMMANDS.sendQuickCommandInput, { request: normalized })
  );
}

export function openQuickCommandUrl(url: string): Promise<void> {
  return invoke<void>(IPC_COMMANDS.openQuickCommandUrl, { url });
}

export function openQuickCommandArtifactLocation(id: string): Promise<void> {
  return invoke<void>(IPC_COMMANDS.openQuickCommandArtifactLocation, {
    id: normalizeNonEmpty(id, 'Quick command id')
  });
}

export function stopQuickCommand(request: StopQuickCommandRequest): Promise<void> {
  const normalized = normalizeQuickCommandStopRequest(request);
  return invoke<void>(IPC_COMMANDS.stopQuickCommand, { request: normalized });
}

export function deriveQuickCommandPendingInputRequest(
  run: Pick<QuickCommandRunHistoryEntry, 'runId' | 'commandId' | 'processId' | 'transcript'> & { running?: boolean }
): QuickCommandPendingInputRequest | null {
  if (run.running === false) return null;
  const control = inputControls.get(run);
  if (control) return control.pending;
  for (let index = run.transcript.length - 1; index >= 0; index -= 1) {
    const entry = run.transcript[index];
    // The `inputs` line (declared input values at spawn) is inert history, never a prompt.
    if (entry.kind === 'inputs') {
      continue;
    }
    if (entry.pending === false || !entry.requestId || (entry.kind !== 'text' && entry.kind !== 'password' && entry.kind !== 'confirm' && entry.kind !== 'input-request')) {
      continue;
    }
    const stillPending = !run.transcript.slice(index + 1).some((next) => next.requestId === entry.requestId && (next.kind === 'input-submitted' || next.kind === 'input-cancelled'));
    if (!stillPending) {
      continue;
    }
    return {
      runId: run.runId,
      commandId: run.commandId,
      processId: run.processId,
      requestId: entry.requestId,
      kind: entry.kind === 'input-request' ? (entry.secret ? 'password' : 'text') : entry.kind,
      prompt: entry.prompt ?? '',
      secret: entry.secret,
      redacted: entry.redacted,
      maxLength: normalizeQuickCommandInputMaxLength(entry.maxLength),
      sequence: entry.sequence,
      atEpochMs: entry.atEpochMs,
      pending: true
    };
  }
  return null;
}

export function mergeQuickCommandRunHistoryEntry(
  existing: QuickCommandRunHistoryEntry | null | undefined,
  incoming: QuickCommandRunHistoryEntry
): QuickCommandRunHistoryEntry {
  const normalizedIncoming = coerceQuickCommandRunHistoryEntry(incoming, 0) ?? incoming;
  const merged = !existing ? normalizedIncoming : !existing.running && normalizedIncoming.running ? {
    ...existing,
    transcript: mergeQuickCommandTranscripts(existing.transcript, normalizedIncoming.transcript)
  } : {
    ...existing,
    ...normalizedIncoming,
    transcript: mergeQuickCommandTranscripts(existing.transcript, normalizedIncoming.transcript),
    running: normalizedIncoming.running,
    stdout: normalizedIncoming.stdout,
    stderr: normalizedIncoming.stderr,
    stdoutTruncated: normalizedIncoming.stdoutTruncated,
    stderrTruncated: normalizedIncoming.stderrTruncated
  };
  // One current input control per live run survives eviction of its transcript row.
  let control = existing ? inputControls.get(existing) : undefined;
  if (!control && existing) control = {
    sequence: Math.max(-1, ...existing.transcript.filter(row => row.requestId).map(row => row.sequence)),
    pending: deriveQuickCommandPendingInputRequest(existing)
  };
  control = { sequence: control?.sequence ?? -1, pending: control?.pending ?? null };
  for (const row of [...incoming.transcript].sort((left, right) => left.sequence - right.sequence)) {
    if (row.sequence < control.sequence) continue;
    if (row.kind === 'input-submitted' || row.kind === 'input-cancelled') {
      control = { sequence: row.sequence, pending: null };
    } else if (row.requestId && ['text', 'password', 'confirm', 'input-request'].includes(row.kind)) {
      if (row.sequence === control.sequence && !control.pending) continue;
      control = { sequence: row.sequence, pending: row.pending === false ? null : deriveQuickCommandPendingInputRequest({ ...incoming, transcript: [row] }) };
    }
  }
  if (!merged.running) control = { sequence: control.sequence, pending: null };
  inputControls.set(merged, control);
  return merged;
}

export function mergeQuickCommandRunHistoryEntries(
  existing: readonly QuickCommandRunHistoryEntry[],
  incoming: readonly QuickCommandRunHistoryEntry[]
): QuickCommandRunHistoryEntry[] {
  const byRunId = new Map<string, QuickCommandRunHistoryEntry>();
  const watermark = historyWatermarks.get(existing) ?? { retiredThrough: null, eventEpochMs: 0 };
  for (const entry of existing) {
    byRunId.set(entry.runId, entry);
  }
  for (const entry of incoming) {
    if (!byRunId.has(entry.runId) && watermark.retiredThrough && sortQuickCommandHistoryEntries(entry, watermark.retiredThrough) >= 0) continue;
    byRunId.set(entry.runId, mergeQuickCommandRunHistoryEntry(byRunId.get(entry.runId), entry));
  }
  let completed = 0;
  let retiredThrough = watermark.retiredThrough;
  let eventEpochMs = watermark.eventEpochMs;
  const retained = [...byRunId.values()].sort(sortQuickCommandHistoryEntries).filter((entry) => {
    if (entry.running || ++completed <= QUICK_COMMAND_HISTORY_LIMIT) return true;
    if (!retiredThrough || sortQuickCommandHistoryEntries(entry, retiredThrough) < 0) {
      const { startedAtEpochMs, finishedAtEpochMs, processId, runId } = entry;
      retiredThrough = { startedAtEpochMs, finishedAtEpochMs, processId, runId };
    }
    eventEpochMs = Math.max(eventEpochMs, entry.finishedAtEpochMs, ...entry.transcript.map(row => row.atEpochMs));
    return false;
  });
  historyWatermarks.set(retained, { retiredThrough, eventEpochMs });
  return retained;
}

export function isQuickCommandRunEventRetired(history: readonly QuickCommandRunHistoryEntry[], event: QuickCommandRunUpdatedEvent): boolean {
  return !history.some(run => run.runId === event.runId)
    && event.atEpochMs <= (historyWatermarks.get(history)?.eventEpochMs ?? 0);
}

export function mergeQuickCommandTranscripts(
  existing: readonly QuickCommandTranscriptEntry[],
  incoming: readonly QuickCommandTranscriptEntry[]
): QuickCommandTranscriptEntry[] {
  const bySequence = new Map<number, QuickCommandTranscriptEntry>();
  const fallback = new Map<string, QuickCommandTranscriptEntry>();

  const ingest = (entry: QuickCommandTranscriptEntry) => {
    if (entry.sequence !== undefined && Number.isFinite(entry.sequence)) {
      bySequence.set(entry.sequence, entry);
      return;
    }
    fallback.set(transcriptFallbackKey(entry), entry);
  };

  for (const entry of existing) ingest(entry);
  for (const entry of incoming) ingest(entry);

  return [
    ...[...bySequence.entries()].sort(([leftSequence], [rightSequence]) => leftSequence - rightSequence).map(([, entry]) => entry),
    ...fallback.values()
  ].slice(-QUICK_COMMAND_TRANSCRIPT_LIMIT);
}

function coerceQuickCommandEntry(value: unknown, index: number): QuickCommandEntry | null {
  const record = asRecord(value);
  if (!record) {
    return null;
  }
  const id = asString(record.id);
  const label = asString(record.label);
  const mode = asMode(record.mode);
  const targetPath = asString(record.targetPath);
  const args = Array.isArray(record.args) ? record.args.map(asString).filter(Boolean) : [];
  const commands = normalizeCommandLines(record, mode, targetPath, args);
  const cwd = asOptionalString(record.cwd);
  const artifactLocation = normalizeOptionalAbsoluteWindowsPath(record.artifactLocation, `Quick command '${id}' artifact location`);
  const inputs = coerceQuickCommandInputs(record.inputs, id.toLowerCase());
  const normalized = {
    id: id.toLowerCase(),
    label,
    mode,
    targetPath: mode === 'direct' ? targetPath : '',
    args: mode === 'direct' ? args : [],
    commands,
    cwd,
    artifactLocation,
    ...(inputs.length > 0 ? { inputs } : {})
  } satisfies QuickCommandEntry;
  validateQuickCommandEntry(normalized, index);
  return normalized;
}

function validateQuickCommandEntry(entry: QuickCommandEntry, index: number): void {
  if (!/^[a-z0-9]+(?:[-_][a-z0-9]+)*$/u.test(entry.id)) {
    throw new Error(`Quick command at index ${index} has invalid slug-safe id: ${entry.id}`);
  }
  if (!entry.label.trim()) {
    throw new Error(`Quick command '${entry.id}' label must not be empty.`);
  }
  if (entry.mode === 'direct') {
    if (!entry.targetPath.trim()) {
      throw new Error(`Quick command '${entry.id}' targetPath must not be empty.`);
    }
    if (!isAbsoluteWindowsPath(entry.targetPath) && !isSafeCommandToken(entry.targetPath)) {
      throw new Error(`Quick command '${entry.id}' direct mode target must be an absolute path or safe command token.`);
    }
  } else if (entry.commands.length === 0) {
    throw new Error(`Quick command '${entry.id}' command block must include at least one command.`);
  }
  if (entry.cwd && !isAbsoluteWindowsPath(entry.cwd)) {
    throw new Error(`Quick command '${entry.id}' cwd must be absolute when provided.`);
  }
  for (const arg of entry.args) {
    if (isSecretLikeText(arg)) {
      throw new Error(`Quick command '${entry.id}' arguments must not include secret-like values.`);
    }
  }
  for (const command of entry.commands) {
    if (isSecretLikeText(command)) {
      throw new Error(`Quick command '${entry.id}' command block must not include secret-like values.`);
    }
  }
  const inputsError = validateQuickCommandInputs(entry);
  if (inputsError) {
    throw new Error(inputsError);
  }
}

function coerceQuickCommandRunHistoryEntry(value: unknown, index: number): QuickCommandRunHistoryEntry | null {
  const record = asRecord(value);
  if (!record) {
    return null;
  }
  const transcript = Array.isArray(record.transcript)
    ? record.transcript.map((entry, transcriptIndex) => coerceQuickCommandTranscriptEntry(entry, transcriptIndex)).filter((entry): entry is QuickCommandTranscriptEntry => entry !== null)
    : [];
  const entry = {
    runId: asString(record.runId),
    commandId: asString(record.commandId),
    startedAtEpochMs: numberOrZero(record.startedAtEpochMs),
    finishedAtEpochMs: numberOrZero(record.finishedAtEpochMs),
    processId: numberOrZero(record.processId),
    exitCode: asOptionalInteger(record.exitCode),
    stdout: asString(record.stdout),
    stderr: asString(record.stderr),
    stdoutTruncated: Boolean(record.stdoutTruncated),
    stderrTruncated: Boolean(record.stderrTruncated),
    running: Boolean(record.running),
    transcript: mergeQuickCommandTranscripts([], transcript)
  } satisfies QuickCommandRunHistoryEntry;
  validateQuickCommandRunHistoryEntry(entry, index);
  return entry;
}

function coerceLegacyQuickCommandRunHistoryEntry(value: unknown, index: number): QuickCommandRunHistoryEntry | null {
  const record = asRecord(value);
  if (!record || !asString(record.runId).trim() || !asString(record.commandId).trim()) {
    return null;
  }
  return coerceQuickCommandRunHistoryEntry(record, index);
}

function validateQuickCommandRunHistoryEntry(entry: QuickCommandRunHistoryEntry, index: number): void {
  if (!entry.runId.trim()) {
    throw new Error(`Quick command history entry at index ${index} must include runId.`);
  }
  if (!entry.commandId.trim()) {
    throw new Error(`Quick command history entry at index ${index} must include commandId.`);
  }
}

function coerceQuickCommandTranscriptEntry(value: unknown, index: number): QuickCommandTranscriptEntry | null {
  const record = asRecord(value);
  if (!record) {
    return null;
  }
  const entry = {
    kind: asString(record.kind),
    body: asString(record.body),
    requestId: asOptionalString(record.requestId),
    prompt: asOptionalString(record.prompt),
    secret: Boolean(record.secret),
    redacted: Boolean(record.redacted),
    maxLength: asOptionalInteger(record.maxLength) ?? undefined,
    sequence: asOptionalInteger(record.sequence) ?? 0,
    atEpochMs: asOptionalInteger(record.atEpochMs) ?? 0,
    pending: Boolean(record.pending)
  } satisfies QuickCommandTranscriptEntry;
  validateQuickCommandTranscriptEntry(entry, index);
  return entry;
}

function validateQuickCommandTranscriptEntry(entry: QuickCommandTranscriptEntry, index: number): void {
  if (!entry.kind.trim()) {
    throw new Error(`Quick command transcript entry at index ${index} must include kind.`);
  }
}

function normalizeQuickCommandInputRequest(request: SendQuickCommandInputRequest): SendQuickCommandInputRequest {
  return {
    id: normalizeNonEmpty(request.id, 'Quick command id'),
    runId: normalizeQuickCommandRunId(request.runId),
    processId: normalizePositiveInteger(request.processId, 'Quick command process id'),
    requestId: normalizeNonEmpty(request.requestId, 'Quick command request id'),
    value: normalizeQuickCommandInputValue(request.value, request.maxLength),
    secret: Boolean(request.secret),
    maxLength: normalizeQuickCommandInputMaxLength(request.maxLength)
  };
}

function normalizeQuickCommandStopRequest(request: StopQuickCommandRequest): StopQuickCommandRequest {
  return {
    id: normalizeNonEmpty(request.id, 'Quick command id'),
    runId: normalizeQuickCommandRunId(request.runId),
    processId: normalizePositiveInteger(request.processId, 'Quick command process id')
  };
}

function normalizeQuickCommandRunId(value: string): QuickCommandRunId {
  return normalizeNonEmpty(value, 'Quick command run id');
}

export function normalizeQuickCommandInputMaxLength(value: unknown): number {
  if (typeof value !== 'number' || !Number.isFinite(value)) {
    return DEFAULT_MAX_QUICK_COMMAND_INPUT_LENGTH;
  }
  const normalized = Math.trunc(value);
  return Math.min(MAX_QUICK_COMMAND_INPUT_LENGTH, Math.max(MIN_QUICK_COMMAND_INPUT_LENGTH, normalized));
}

export function normalizeQuickCommandInputValue(value: string, maxLength: number): string {
  if (typeof value !== 'string') {
    throw new Error('Quick command input value must be a string.');
  }
  return Array.from(value).slice(0, normalizeQuickCommandInputMaxLength(maxLength)).join('');
}

function normalizeNonEmpty(value: string, label: string): string {
  const normalized = typeof value === 'string' ? value.trim() : '';
  if (!normalized) {
    throw new Error(`${label} must not be empty.`);
  }
  return normalized;
}

function normalizePositiveInteger(value: number, label: string): number {
  if (!Number.isInteger(value) || value <= 0) {
    throw new Error(`${label} must be positive.`);
  }
  return value;
}

function asRecord(value: unknown): Record<string, unknown> | null {
  return value && typeof value === 'object' && !Array.isArray(value) ? (value as Record<string, unknown>) : null;
}

function asString(value: unknown): string {
  return typeof value === 'string' ? value.trim() : '';
}

function asOptionalString(value: unknown): string | null {
  if (typeof value !== 'string') return null;
  const trimmed = value.trim();
  return trimmed ? trimmed : null;
}

function asOptionalInteger(value: unknown): number | null {
  if (typeof value !== 'number' || !Number.isFinite(value)) return null;
  return Math.trunc(value);
}

function numberOrZero(value: unknown): number {
  return asOptionalInteger(value) ?? 0;
}

function asSlug(value: string): string {
  return value.toLowerCase().trim().replace(/[^a-z0-9]+/g, '-').replace(/^-+|-+$/g, '');
}

function asMode(value: unknown): QuickCommandMode {
  if (value === 'commandBlock' || value === 'powershellFile' || value === 'cmdFile') return 'commandBlock';
  return 'direct';
}

function normalizeCommandLines(
  record: Record<string, unknown>,
  mode: QuickCommandMode,
  targetPath: string,
  args: readonly string[]
): string[] {
  const explicitCommands = Array.isArray(record.commands) ? record.commands.map(asString).filter(Boolean) : [];
  if (explicitCommands.length > 0) return explicitCommands;
  if (mode !== 'commandBlock') return [];
  const originalMode = asString(record.mode);
  if (originalMode === 'powershellFile') {
    return [`pwsh.exe -NoLogo -NoProfile -File ${quoteCommandPart(targetPath)}${formatInlineArgs(args)}`];
  }
  if (originalMode === 'cmdFile') {
    return [`cmd.exe /C ${quoteCommandPart(targetPath)}${formatInlineArgs(args)}`];
  }
  return [];
}

function formatInlineArgs(args: readonly string[]): string {
  return args.length ? ` ${args.map(quoteCommandPart).join(' ')}` : '';
}

function quoteCommandPart(value: string): string {
  return /^[A-Za-z0-9._:/\\-]+$/u.test(value) ? value : `"${value.replace(/"/gu, '\\"')}"`;
}

function isAbsoluteWindowsPath(value: string): boolean {
  return /^[a-zA-Z]:[\\/]/u.test(value) || /^\\\\[^\\]/u.test(value) || value.startsWith('/');
}

function normalizeOptionalAbsoluteWindowsPath(value: unknown, label: string): string | null {
  if (value === undefined || value === null) return null;
  if (typeof value !== 'string') throw new Error(`${label} must be an absolute Windows path.`);
  const normalized = value.trim();
  if (!normalized) return null;
  if (!isLexicalAbsoluteWindowsPath(normalized)) {
    throw new Error(`${label} must be an absolute Windows path.`);
  }
  return normalized;
}

function isLexicalAbsoluteWindowsPath(value: string): boolean {
  if (/\p{Cc}/u.test(value)) return false;
  if (/^[A-Za-z]:[\\/]/u.test(value)) return validWindowsPathTail(value.slice(3));
  if (!value.startsWith('\\\\')) return false;
  const remainder = value.slice(2);
  const separator = remainder.search(/[\\/]/u);
  if (separator <= 0) return false;
  const server = remainder.slice(0, separator);
  const shareAndRest = remainder.slice(separator + 1);
  const nextSeparator = shareAndRest.search(/[\\/]/u);
  const share = nextSeparator < 0 ? shareAndRest : shareAndRest.slice(0, nextSeparator);
  const validSegment = (segment: string) => Boolean(segment) && !/[<>:"|?*]/u.test(segment);
  const tail = nextSeparator < 0 ? '' : shareAndRest.slice(nextSeparator + 1);
  return validSegment(server) && validSegment(share) && validWindowsPathTail(tail);
}

function validWindowsPathTail(value: string): boolean {
  if (/[<>:"|?*]/u.test(value)) return false;
  const parts = value.split(/[\\/]/u);
  return parts.every((part, index) => {
    if (!part) return value === '' || index === parts.length - 1;
    return part !== '.' && part !== '..' && !/[. ]$/u.test(part);
  });
}

function isSafeCommandToken(value: string): boolean {
  return /^[A-Za-z0-9._-]+$/u.test(value) && !/[\\/]/u.test(value) && !value.includes(':');
}

function transcriptFallbackKey(entry: QuickCommandTranscriptEntry): string {
  return [entry.kind, entry.body, entry.requestId ?? '', entry.prompt ?? '', String(entry.secret), String(entry.redacted), String(entry.maxLength ?? ''), String(entry.sequence ?? ''), String(entry.atEpochMs ?? '')].join('::');
}

function sortQuickCommandHistoryEntries(left: RunChronology, right: RunChronology): number {
  return right.startedAtEpochMs - left.startedAtEpochMs
    || right.finishedAtEpochMs - left.finishedAtEpochMs
    || right.processId - left.processId
    || left.runId.localeCompare(right.runId);
}
