import type { TerminalWorkbenchPaneModel, TerminalWorkbenchPaneTreeNode } from './terminalWorkbenchState';

export type TerminalSplitDirection = 'right' | 'down';
export type TerminalPaneModel = TerminalWorkbenchPaneModel;
export type TerminalPaneTreeNode = TerminalWorkbenchPaneTreeNode;

export const PRIMARY_PANE_ID = 'terminal-pane-primary';

const randomSuffix = () => `${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 7)}`;

/** The very first pane of an empty workbench keeps the stable primary id. */
export function createPaneId(first: boolean): string {
  return first ? PRIMARY_PANE_ID : `terminal-pane-${randomSuffix()}`;
}

export function createSplitId(): string {
  return `terminal-split-${randomSuffix()}`;
}

/** DOM identity of a pane: a restart keeps the pane id but changes the session, which must remount the host. */
export function paneDomKey(pane: TerminalPaneModel): string {
  return `${pane.paneId}:${pane.sessionId}`;
}

export function flattenPaneTree(node: TerminalPaneTreeNode | null): TerminalPaneModel[] {
  if (!node) return [];
  if (node.kind === 'leaf') return [node.pane];
  return [...flattenPaneTree(node.first), ...flattenPaneTree(node.second)];
}

export function mapPaneTree(
  node: TerminalPaneTreeNode | null,
  mapper: (pane: TerminalPaneModel) => TerminalPaneModel
): TerminalPaneTreeNode | null {
  if (!node) return null;
  if (node.kind === 'leaf') return { ...node, pane: mapper(node.pane) };
  return {
    ...node,
    first: mapPaneTree(node.first, mapper) ?? node.first,
    second: mapPaneTree(node.second, mapper) ?? node.second
  };
}

/** Removes a leaf; the sibling takes the split's place. Returns the same node when nothing matched. */
export function removePaneFromTree(node: TerminalPaneTreeNode | null, paneId: string): TerminalPaneTreeNode | null {
  if (!node) return null;
  if (node.kind === 'leaf') return node.pane.paneId === paneId ? null : node;
  const first = removePaneFromTree(node.first, paneId);
  const second = removePaneFromTree(node.second, paneId);
  if (!first) return second;
  if (!second) return first;
  if (first === node.first && second === node.second) return node;
  return { ...node, first, second };
}

export function splitPaneTreeAtLeaf(
  node: TerminalPaneTreeNode | null,
  targetPaneId: string,
  nextPane: TerminalPaneModel,
  direction: TerminalSplitDirection,
  splitId: string = createSplitId()
): TerminalPaneTreeNode {
  if (!node) return { kind: 'leaf', pane: nextPane };
  if (node.kind === 'leaf') {
    if (node.pane.paneId !== targetPaneId) return node;
    return {
      kind: 'split',
      splitId,
      direction,
      first: { kind: 'leaf', pane: { ...node.pane, focused: false } },
      second: { kind: 'leaf', pane: nextPane }
    };
  }
  return {
    ...node,
    first: splitPaneTreeAtLeaf(node.first, targetPaneId, nextPane, direction, splitId),
    second: splitPaneTreeAtLeaf(node.second, targetPaneId, nextPane, direction, splitId)
  };
}

export function replacePaneSessionInTree(
  node: TerminalPaneTreeNode | null,
  paneId: string,
  sessionId: string,
  title: string
): TerminalPaneTreeNode | null {
  return mapPaneTree(node, (pane) => (pane.paneId === paneId ? { ...pane, sessionId, title } : pane));
}
