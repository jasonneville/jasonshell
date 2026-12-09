import { beforeEach, describe, expect, it, vi } from 'vitest';

// The `jsmap://` protocol handler registered by the real radarMap.ts (MapLibre itself and the IPC layer are faked here; the
// global setup stubs radarMap, so the real module is loaded with vi.importActual).
//   * MapLibre builds glyph urls with a raw `url.replace('{fontstack}', 'Noto Sans Regular')` (literal spaces); Rust accepts only
//     the %20 form, so the handler must send `toResourceUrl(url)` (spaces -> %20, nothing else touched) over IPC.
//   * A request MapLibre already aborted must never reach IPC.
const state = vi.hoisted(() => ({
  handler: null as null | ((params: { url: string; type: string }, abort: { signal: AbortSignal }) => Promise<{ data: unknown }>),
  requested: [] as string[],
  answer: new Uint8Array([1, 2, 3])
}));

vi.mock('maplibre-gl', () => ({
  setWorkerUrl: () => {},
  setWorkerCount: () => {},
  addProtocol: (_scheme: string, handler: NonNullable<typeof state.handler>) => { state.handler = handler; },
  Map: class {},
  Marker: class {}
}));
vi.mock('maplibre-gl/dist/maplibre-gl-worker.mjs?worker&url', () => ({ default: '/worker.js' }));
vi.mock('../../src/ipc/rawCommands', () => ({
  weatherMapResource: async (url: string) => { state.requested.push(url); return state.answer; }
}));

async function handler() {
  const real = await vi.importActual<typeof import('../../src/components/island/radarMap')>('../../src/components/island/radarMap');
  await real.loadMapLibre();
  expect(state.handler, 'addProtocol("jsmap") was called').not.toBeNull();
  return state.handler!;
}
const live = () => ({ signal: new AbortController().signal });

beforeEach(() => { state.requested.length = 0; });

describe('jsmap protocol handler', () => {
  it('normalises the url before IPC: a glyph url with literal spaces goes out with %20', async () => {
    const run = await handler();
    await run({ url: 'jsmap://ofm/fonts/Noto Sans Regular/0-255.pbf', type: 'arrayBuffer' }, live());
    expect(state.requested).toEqual(['jsmap://ofm/fonts/Noto%20Sans%20Regular/0-255.pbf']);
  });

  it('leaves tile and radar urls exactly as MapLibre built them', async () => {
    const run = await handler();
    const urls = ['jsmap://ofm/planet', 'jsmap://ofm/planet/20261201_000000_pt/7/20/43.pbf', 'jsmap://rv/a1b2c3/7/20/43'];
    for (const url of urls) await run({ url, type: 'arrayBuffer' }, live());
    expect(state.requested).toEqual(urls);
  });

  it('never calls IPC for a request that is already aborted', async () => {
    const run = await handler();
    const controller = new AbortController();
    controller.abort();
    await expect(run({ url: 'jsmap://ofm/planet', type: 'json' }, { signal: controller.signal })).rejects.toMatchObject({ name: 'AbortError' });
    expect(state.requested).toEqual([]);
  });

  it('rejects with AbortError when the request is aborted while the answer is on its way', async () => {
    const run = await handler();
    const controller = new AbortController();
    const pending = run({ url: 'jsmap://rv/a1b2c3/7/20/43', type: 'arrayBuffer' }, { signal: controller.signal });
    controller.abort();
    await expect(pending).rejects.toMatchObject({ name: 'AbortError' });
  });
});
