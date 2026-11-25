// Show and close edges of the panel motion attachments (item6-contract.md revision 4): native's
// `surface:shown` is the authority for a show, visibility is only its stand-in, and one show plays one enter.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { panelEnter, panelExit } from '../../src/ui';
import { tauriMocks } from './setup';

type Handler = (event: { payload: unknown }) => void;
interface FakeAnimation { finished: Promise<unknown>; cancel: ReturnType<typeof vi.fn>; finish(): void; keyframes: Keyframe[] }
let handlers: Map<string, Handler[]>;
let unlisten: ReturnType<typeof vi.fn>;
let played: FakeAnimation[];
let element: HTMLElement;
let detach: (() => void)[];

const flush = async () => { for (let i = 0; i < 10; i += 1) await Promise.resolve(); };
const send = (name: string, payload: unknown = {}) => { for (const handler of handlers.get(name) ?? []) handler({ payload }); };
const acks = () => tauriMocks().invoke.mock.calls.filter(([command]) => command === 'surface_closed_ack').map(([, args]) => args.nonce);
const closing = (nonce: number) => send('surface:closing', { nonce, reason: 'escape', maxMs: 140 });

function setHidden(hidden: boolean, notify = true) {
  Object.defineProperty(document, 'hidden', { configurable: true, get: () => hidden });
  if (notify) document.dispatchEvent(new Event('visibilitychange'));
}

async function attach(...attachments: ((element: HTMLElement) => () => void)[]) {
  detach.push(...attachments.map((attachment) => attachment(element)));
  await flush();
}

beforeEach(() => {
  handlers = new Map();
  played = [];
  detach = [];
  unlisten = vi.fn();
  tauriMocks().listen.mockImplementation(async (name: string, handler: Handler) => {
    handlers.set(name, [...(handlers.get(name) ?? []), handler]);
    return unlisten;
  });
  tauriMocks().invoke.mockResolvedValue(undefined);
  element = document.createElement('div');
  element.innerHTML = '<button type="button">Inside</button>';
  element.animate = ((keyframes: Keyframe[]) => {
    let finish!: () => void;
    const finished = new Promise<unknown>((resolve) => { finish = () => resolve(undefined); });
    const animation = { finished, cancel: vi.fn(), finish, keyframes };
    played.push(animation);
    return animation;
  }) as unknown as HTMLElement['animate'];
  document.body.append(element);
});
afterEach(() => {
  for (const stop of detach) stop();
  element.remove();
  Reflect.deleteProperty(document, 'hidden');
});

describe('surface:shown drives the enter', () => {
  it('plays one enter per show, and visibility alone no longer plays once native reports shows', async () => {
    await attach(panelEnter());
    played.length = 0;
    send('surface:shown');
    expect(played).toHaveLength(1);
    setHidden(false);
    setHidden(true);
    setHidden(false);
    expect(played, 'being uncovered is not a show').toHaveLength(1);
    send('surface:shown');
    expect(played).toHaveLength(2);
    expect(played[0].cancel).toHaveBeenCalled();
  });

  it('does not repeat an enter that visibility already played for the first reported show', async () => {
    await attach(panelEnter());
    played.length = 0;
    setHidden(true);
    setHidden(false);
    expect(played).toHaveLength(1);
    send('surface:shown');
    expect(played).toHaveLength(1);
    send('surface:shown');
    expect(played, 'a quick reopen is its own show').toHaveLength(2);
  });

  it('waits for the document when native shows the window first', async () => {
    await attach(panelEnter());
    played.length = 0;
    setHidden(true);
    send('surface:shown');
    expect(played).toHaveLength(0);
    setHidden(false);
    expect(played).toHaveLength(1);
    setHidden(false);
    expect(played).toHaveLength(1);
  });

  it('visibility still plays the enter when native never reports a show', async () => {
    await attach(panelEnter());
    played.length = 0;
    setHidden(true);
    setHidden(false);
    setHidden(true);
    setHidden(false);
    expect(played).toHaveLength(2);
  });
});

describe('surface:shown restores an exit', () => {
  it.each(['closing', 'closed'])('from %s, without any visibility change', async (phase) => {
    await attach(panelExit());
    closing(1);
    if (phase === 'closed') { played[0].finish(); await flush(); }
    send('surface:shown');
    expect(element.hasAttribute('inert')).toBe(false);
    expect(element.hasAttribute('aria-hidden')).toBe(false);
    expect(played[0].cancel).toHaveBeenCalled();
    await flush();
    expect(acks()).toEqual(phase === 'closed' ? [1] : []);
  });

  it('a show plays the enter and restores the exit together', async () => {
    await attach(panelEnter(), panelExit());
    closing(1);
    const exit = played.at(-1)!;
    exit.finish();
    await flush();
    send('surface:shown');
    expect(exit.cancel).toHaveBeenCalled();
    expect(played.at(-1)!.cancel).not.toHaveBeenCalled();
    expect(element.hasAttribute('inert')).toBe(false);
  });

  it('the attachments share one native subscription, released with the last of them', async () => {
    await attach(panelEnter(), panelExit());
    expect(handlers.get('surface:shown')).toHaveLength(1);
    detach.shift()!();
    expect(unlisten).not.toHaveBeenCalled();
    detach.shift()!();
    expect(unlisten).toHaveBeenCalledTimes(3);
  });
});

describe('closing edges', () => {
  it('closing while the document is hidden acknowledges at once, animates nothing and stays focusable', async () => {
    await attach(panelExit());
    setHidden(true, false);
    closing(5);
    expect(played).toHaveLength(0);
    expect(acks()).toEqual([5]);
    expect(element.hasAttribute('inert')).toBe(false);
    element.querySelector('button')!.focus();
    expect(document.activeElement).toBe(element.querySelector('button'));
  });

  it('a cancel returns focus to what had it, and never steals it from elsewhere', async () => {
    await attach(panelExit());
    const button = element.querySelector('button')!;
    button.focus();
    closing(1);
    button.blur();
    send('surface:closing-cancelled', { nonce: 1 });
    expect(document.activeElement).toBe(button);

    const outside = document.body.appendChild(document.createElement('button'));
    closing(2);
    outside.focus();
    send('surface:closing-cancelled', { nonce: 2 });
    expect(document.activeElement).toBe(outside);
    outside.remove();
  });

  it('a duplicate announcement neither restarts the exit nor acknowledges twice', async () => {
    await attach(panelExit());
    closing(3);
    closing(3);
    expect(played).toHaveLength(1);
    played[0].finish();
    await flush();
    closing(3);
    await flush();
    expect(acks()).toEqual([3]);
    expect(played).toHaveLength(1);
  });

  it('closing during an enter starts from the painted state and ends the enter', async () => {
    await attach(panelEnter(), panelExit());
    const enter = played.at(-1)!;
    element.getAnimations = () => [enter] as unknown as Animation[];
    element.style.opacity = '0.4';
    element.style.transform = 'translateY(-3px)';
    closing(4);
    expect(enter.cancel).toHaveBeenCalled();
    const frames = played.at(-1)!.keyframes;
    expect(frames.filter((frame) => frame.offset === 0).map(({ opacity, transform }) => opacity ?? transform)).toEqual(['0.4', 'translateY(-3px)']);
    expect(frames.at(-1)).toMatchObject({ offset: 1, opacity: 0 });
  });

  it('the plate marker outlives one of two panels', async () => {
    await attach(panelEnter(), panelEnter());
    detach.shift()!();
    expect(document.documentElement.hasAttribute('data-shell-panel')).toBe(true);
    detach.shift()!();
    expect(document.documentElement.hasAttribute('data-shell-panel')).toBe(false);
  });
});
