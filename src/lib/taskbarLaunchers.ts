import type { PinnedTaskbarLauncher as RustPinnedTaskbarLauncher } from '../ipc/bindings.js';

/** One Explorer-pinned launcher, as the `taskbar-launchers` feed delivers it. */
export type PinnedTaskbarLauncher = RustPinnedTaskbarLauncher;
