/**
 * Launcher press guard (DISMISS-01). The top bar is activatable, so pressing the launcher of an open flyout blurs
 * that flyout and native hides it before the `click` (mouseup) arrives; the click would then see "closed" and
 * reopen it. A primary press on a launcher whose panel is open, or that closed less than 300 ms ago, closes it
 * (when still open) and swallows the pointer click that follows. Keyboard and assistive clicks (`detail === 0`)
 * are never swallowed. The arming is one-shot, cleared by the next press and expires after about a second.
 */
export const LAUNCHER_REOPEN_WINDOW_MS = 300;
export const LAUNCHER_CLICK_WINDOW_MS = 1000;

export type LauncherPressGuardOptions = {
  isOpen: () => boolean;
  close: () => void;
  now: () => number;
  /** Pointer button that counts as a press: 0 (primary, default) or 2 (context menu). */
  button?: 0 | 2;
};

export type LauncherPressGuard = {
  pointerdown(event: PointerEvent): void;
  /** The renderer saw the panel close (native closed event). */
  markClosed(): void;
  /** The press was released: the click-swallow window runs from here, so a long hold still swallows its click. */
  pointerup(event: PointerEvent): void;
  /** True once for an armed, pointer-generated click (or contextmenu) that follows the press. */
  consumeClick(event: MouseEvent): boolean;
};

export function createLauncherPressGuard(options: LauncherPressGuardOptions): LauncherPressGuard {
  const button = options.button ?? 0;
  let closedAt: number | undefined;
  let armedAt: number | undefined;
  let releasedAt: number | undefined;
  return {
    pointerup(event) {
      if (armedAt === undefined || event.button !== button) return;
      releasedAt = options.now();
    },
    pointerdown(event) {
      armedAt = undefined;
      releasedAt = undefined;
      if (event.button !== button || !event.isPrimary) return;
      const now = options.now();
      const open = options.isOpen();
      if (open) options.close();
      if (open || (closedAt !== undefined && now - closedAt < LAUNCHER_REOPEN_WINDOW_MS)) armedAt = now;
    },
    markClosed() {
      closedAt = options.now();
    },
    consumeClick(event) {
      const at = armedAt;
      if (at === undefined) return false;
      if (event.detail === 0 && event.type === 'click') return false;
      const since = releasedAt ?? at;
      armedAt = undefined;
      releasedAt = undefined;
      return options.now() - since <= LAUNCHER_CLICK_WINDOW_MS;
    }
  };
}
