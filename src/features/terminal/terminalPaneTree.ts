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

export type TerminalFocusDirection = 'left' | 'right' | 'up' | 'down';

interface PaneRect { paneId: string; x0: number; y0: number; x1: number; y1: number }

const GEOMETRY_EPSILON = 1e-9;

function layoutPaneRects(node: TerminalPaneTreeNode, rect: Omit<PaneRect, 'paneId'>, out: PaneRect[]): void {
  if (node.kind === 'leaf') {
    out.push({ paneId: node.pane.paneId, ...rect });
    return;
  }
  if (node.direction === 'right') {
    const mid = (rect.x0 + rect.x1) / 2;
    layoutPaneRects(node.first, { ...rect, x1: mid }, out);
    layoutPaneRects(node.second, { ...rect, x0: mid }, out);
  } else {
    const mid = (rect.y0 + rect.y1) / 2;
    layoutPaneRects(node.first, { ...rect, y1: mid }, out);
    layoutPaneRects(node.second, { ...rect, y0: mid }, out);
  }
}

/** Nearest pane on the `direction` side of `fromPaneId` using the equal-halves layout; null when none (no wrap). */
export function findPaneInDirection(
  tree: TerminalPaneTreeNode | null,
  fromPaneId: string,
  direction: TerminalFocusDirection
): string | null {
  if (!tree) return null;
  const rects: PaneRect[] = [];
  layoutPaneRects(tree, { x0: 0, y0: 0, x1: 1, y1: 1 }, rects);
  const from = rects.find((rect) => rect.paneId === fromPaneId);
  if (!from) return null;
  const horizontal = direction === 'left' || direction === 'right';
  let best: { paneId: string; gap: number; overlap: number; centerDistance: number } | null = null;
  for (const rect of rects) {
    if (rect.paneId === fromPaneId) continue;
    const gap = direction === 'left' ? from.x0 - rect.x1
      : direction === 'right' ? rect.x0 - from.x1
      : direction === 'up' ? from.y0 - rect.y1
      : rect.y0 - from.y1;
    if (gap < -GEOMETRY_EPSILON) continue;
    const [a0, a1, b0, b1] = horizontal ? [from.y0, from.y1, rect.y0, rect.y1] : [from.x0, from.x1, rect.x0, rect.x1];
    const overlap = Math.min(a1, b1) - Math.max(a0, b0);
    if (overlap <= GEOMETRY_EPSILON) continue;
    const centerDistance = Math.abs((a0 + a1) / 2 - (b0 + b1) / 2);
    const better = !best
      || gap < best.gap - GEOMETRY_EPSILON
      || (Math.abs(gap - best.gap) <= GEOMETRY_EPSILON && (
        overlap > best.overlap + GEOMETRY_EPSILON
        || (Math.abs(overlap - best.overlap) <= GEOMETRY_EPSILON && centerDistance < best.centerDistance - GEOMETRY_EPSILON)
      ));
    if (better) best = { paneId: rect.paneId, gap: Math.max(gap, 0), overlap, centerDistance };
  }
  return best?.paneId ?? null;
}

export function replacePaneSessionInTree(
  node: TerminalPaneTreeNode | null,
  paneId: string,
  sessionId: string,
  title: string
): TerminalPaneTreeNode | null {
  return mapPaneTree(node, (pane) => (pane.paneId === paneId ? { ...pane, sessionId, title } : pane));
}
