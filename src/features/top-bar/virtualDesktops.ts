// Renderer helpers for the `virtual-desktops` feed (PRD-24): strict frame parsing and the top-bar indicator text.
import type { VirtualDesktop, VirtualDesktopSnapshot } from '../../ipc/bindings.js';

export type { VirtualDesktop, VirtualDesktopSnapshot };

const isCount = (value: unknown): value is number => typeof value === 'number' && Number.isInteger(value) && value >= 0;

function parseDesktop(value: unknown, expectedIndex: number): VirtualDesktop | null {
  if (typeof value !== 'object' || value === null) return null;
  const { id, index, name } = value as Record<string, unknown>;
  if (typeof id !== 'string' || typeof name !== 'string' || index !== expectedIndex) return null;
  return { id, index: expectedIndex, name };
}

/** Strict: any malformed frame is `null` (the indicator hides). The result never aliases the input. */
export function parseVirtualDesktopSnapshot(value: unknown): VirtualDesktopSnapshot | null {
  if (typeof value !== 'object' || value === null || Array.isArray(value)) return null;
  const { count, currentIndex, currentName, desktops } = value as Record<string, unknown>;
  if (!isCount(count) || !Array.isArray(desktops) || desktops.length !== count) return null;
  if (currentName !== null && typeof currentName !== 'string') return null;
  if (currentIndex !== null && (!isCount(currentIndex) || currentIndex < 1 || currentIndex > count)) return null;
  const parsed: VirtualDesktop[] = [];
  for (const [position, entry] of desktops.entries()) {
    const desktop = parseDesktop(entry, position + 1);
    if (!desktop) return null;
    parsed.push(desktop);
  }
  return { count, currentIndex, currentName, desktops: parsed };
}

interface Current { index: number; name: string; count: number }

/** The current desktop when the indicator should show: more than one desktop and a known current one. */
function current(snapshot: VirtualDesktopSnapshot | null): Current | null {
  if (!snapshot || snapshot.count <= 1 || snapshot.currentIndex === null) return null;
  return { index: snapshot.currentIndex, name: snapshot.currentName ?? `Desktop ${snapshot.currentIndex}`, count: snapshot.count };
}

/** Accessible name, e.g. "Virtual desktop 2 of 3: Work"; `null` hides the indicator. */
export function indicatorLabel(snapshot: VirtualDesktopSnapshot | null): string | null {
  const now = current(snapshot);
  return now ? `Virtual desktop ${now.index} of ${now.count}: ${now.name}` : null;
}

/** Visible text: the number alone for a default "Desktop N" name, otherwise the number and the name. */
export function indicatorText(snapshot: VirtualDesktopSnapshot | null): string | null {
  const now = current(snapshot);
  if (!now) return null;
  return now.name === `Desktop ${now.index}` ? String(now.index) : `${now.index} ${now.name}`;
}
