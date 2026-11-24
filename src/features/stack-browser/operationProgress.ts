import type { StackFileOperationProgress } from '../../ipc/events.js';

export type StackOperationKind = StackFileOperationProgress['operation'];
export type StackOperationPhase = StackFileOperationProgress['phase'];

export function isOperationBusy(operation: StackFileOperationProgress | null | undefined): boolean {
  return !!operation && operation.phase !== 'completed' && operation.phase !== 'failed';
}

export function newOperationId(): string {
  return globalThis.crypto?.randomUUID?.() ?? `${Date.now()}-${Math.random().toString(16).slice(2)}`;
}

export function operationLabel(operation: StackOperationKind): string {
  return operation === 'paste' ? 'Paste' : operation === 'delete' ? 'Delete' : 'Extract';
}

const PHASE_LABELS: Record<StackOperationPhase, string> = {
  planning: 'Preparing', copying: 'Copying', moving: 'Moving', deleting: 'Deleting', extracting: 'Extracting',
  refreshing: 'Refreshing', completed: 'Complete', failed: 'Failed'
};

export function operationPhaseLabel(operation: StackFileOperationProgress): string {
  if (operation.phase === 'completed') return `${operationLabel(operation.operation)} complete`;
  if (operation.phase === 'failed') return `${operationLabel(operation.operation)} failed`;
  return PHASE_LABELS[operation.phase];
}

export function operationElapsed(operation: StackFileOperationProgress, clock: number): string {
  const elapsed = Math.max(operation.elapsedMs, clock - operation.startedAt, 0);
  const seconds = Math.floor(elapsed / 1000);
  return `${String(Math.floor(seconds / 60)).padStart(2, '0')}:${String(seconds % 60).padStart(2, '0')}`;
}

export function compactBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  const units = ['KB', 'MB', 'GB', 'TB'];
  let value = bytes / 1024;
  let unit = units[0];
  for (let index = 1; value >= 1024 && index < units.length; index += 1) {
    value /= 1024;
    unit = units[index];
  }
  return `${value >= 10 ? Math.round(value) : value.toFixed(1)} ${unit}`;
}

export function operationPath(path?: string): string {
  return path?.split(/[\\/]/).filter(Boolean).at(-1) || path || '';
}

export function operationStatusText(operation: StackFileOperationProgress, clock: number): string {
  const parts = [operation.message || operationPhaseLabel(operation)];
  if (operation.determinate && operation.totalFiles !== undefined) {
    parts.push(`${operation.completedFiles ?? 0} / ${operation.totalFiles} files`);
  } else if (operation.operation === 'delete' && operation.totalItems !== undefined) {
    parts.push(`${operation.completedItems ?? 0} / ${operation.totalItems} items`);
  }
  if (operation.determinate && operation.totalBytes !== undefined) {
    parts.push(`${compactBytes(operation.completedBytes ?? 0)} / ${compactBytes(operation.totalBytes)}`);
  }
  const path = operationPath(operation.currentPath);
  if (path) parts.push(path);
  parts.push(operationElapsed(operation, clock));
  return parts.join(' · ');
}

export function operationProgressValue(operation: StackFileOperationProgress): number {
  if (operation.totalBytes) return Math.min(1, (operation.completedBytes ?? 0) / operation.totalBytes);
  if (operation.totalFiles) return Math.min(1, (operation.completedFiles ?? 0) / operation.totalFiles);
  return 0;
}
