// PRD-24: a task tile for a window on another virtual desktop says so. Rust adds `onCurrentDesktop` and
// `desktopIndex` to each `taskbar-windows` entry; an older payload without them reads as "current desktop".

type DesktopFields = { onCurrentDesktop?: unknown; desktopIndex?: unknown };

/** "On Desktop N" (or "On another desktop" when the index is unknown) for a window elsewhere; null otherwise. */
export function otherDesktopDescription(taskWindow: object): string | null {
  const { onCurrentDesktop, desktopIndex } = taskWindow as DesktopFields;
  if (onCurrentDesktop !== false) return null;
  return typeof desktopIndex === 'number' && Number.isInteger(desktopIndex) && desktopIndex >= 1
    ? `On Desktop ${desktopIndex}`
    : 'On another desktop';
}
