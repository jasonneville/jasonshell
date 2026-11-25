// Backdrop sync (item6-contract.md revision 4): after its listener is live, an eligible window reads
// its effect once; an event that arrived meanwhile wins, and no answer leaves the creation value.
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { BUILTIN_THEME_PALETTES } from '../../src/lib/builtinThemePalettes.generated';
import { SHELL_SURFACES } from '../../src/ipc/surfaces';
import { tauriMocks } from './setup';

type Handler = (event: { payload: unknown }) => void;
let handlers: Map<string, Handler>;
const settle = () => new Promise((resolve) => setTimeout(resolve, 0));
const reads = () => tauriMocks().invoke.mock.calls.filter(([command]) => command === 'get_backdrop_status').length;

async function load() {
  vi.resetModules();
  const paint = await import('../../src/lib/backdropPaint');
  const sync = await import('../../src/lib/backdrop');
  const element: { dataset: Record<string, string | undefined> } = { dataset: {} };
  paint.paintBackdropTint(element, BUILTIN_THEME_PALETTES['base-dark']);
  return { ...paint, ...sync, active: () => element.dataset.shellBackdropActive };
}

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason: unknown) => void;
  const promise = new Promise<T>((yes, no) => { resolve = yes; reject = no; });
  return { promise, resolve, reject };
}

beforeEach(() => {
  handlers = new Map();
  tauriMocks().listen.mockImplementation(async (name: string, handler: Handler) => { handlers.set(name, handler); return vi.fn(); });
});

describe('installBackdropSync', () => {
  it('reads the effect once, and only after the listener is registered', async () => {
    const registration = deferred<() => void>();
    tauriMocks().listen.mockImplementation(() => registration.promise);
    tauriMocks().invoke.mockResolvedValue({ active: 'acrylic', reason: null });
    const { installBackdropSync, active } = await load();
    installBackdropSync();
    await settle();
    expect(reads()).toBe(0);
    registration.resolve(vi.fn());
    await vi.waitFor(() => expect(active()).toBe('acrylic'));
    expect(reads()).toBe(1);
  });

  it('an event during the read wins over its older answer', async () => {
    const answer = deferred<unknown>();
    tauriMocks().invoke.mockReturnValue(answer.promise);
    const { installBackdropSync, active } = await load();
    installBackdropSync();
    await vi.waitFor(() => expect(reads()).toBe(1));
    handlers.get('backdrop:changed')!({ payload: { active: 'mica' } });
    answer.resolve({ active: 'opaque', reason: 'batterySaver' });
    await settle();
    expect(active()).toBe('mica');
  });

  it.each([['a rejected command', () => Promise.reject(new Error('missing'))], ['an invalid answer', () => Promise.resolve({ active: 'glass' })], ['no answer', () => Promise.resolve(null)]])(
    '%s leaves the value native set at creation',
    async (_name, reply) => {
      tauriMocks().invoke.mockImplementation(reply);
      const { installBackdropSync, setBackdropEffect, active } = await load();
      setBackdropEffect('acrylic');
      installBackdropSync();
      await vi.waitFor(() => expect(reads()).toBe(1));
      await settle();
      expect(active()).toBe('acrylic');
    }
  );

  it('an opaque answer clears a tint from creation', async () => {
    tauriMocks().invoke.mockResolvedValue({ active: 'opaque', reason: 'effectFailed' });
    const { installBackdropSync, setBackdropEffect, active } = await load();
    setBackdropEffect('acrylic');
    installBackdropSync();
    await vi.waitFor(() => expect(active()).toBeUndefined());
  });

  it('disposing releases the listener and ignores a late answer', async () => {
    const answer = deferred<unknown>();
    const unlisten = vi.fn();
    tauriMocks().listen.mockResolvedValue(unlisten);
    tauriMocks().invoke.mockReturnValue(answer.promise);
    const { installBackdropSync, active } = await load();
    const dispose = installBackdropSync();
    await vi.waitFor(() => expect(reads()).toBe(1));
    dispose();
    answer.resolve({ active: 'acrylic', reason: null });
    await settle();
    expect(unlisten).toHaveBeenCalledTimes(1);
    expect(active()).toBeUndefined();
  });

  it('covers exactly the nine eligible windows', async () => {
    const { isBackdropSurface } = await load();
    expect(Object.values(SHELL_SURFACES).filter(isBackdropSurface).sort()).toEqual([
      'audio-panel', 'calendar-panel', 'command-panel', 'process-manager', 'quick-launch-panel',
      'search-panel', 'settings-panel', 'speech-history-panel', 'tray-panel'
    ]);
  });
});
