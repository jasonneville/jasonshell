import assert from 'node:assert/strict';
import test from 'node:test';
import { encodeTerminalFrame, parseTerminalFrame } from '../dist-tests/features/terminal/terminalFrames.js';
import { createChannelTransport } from '../dist-tests/features/terminal/terminalTransport.js';

const text = new TextEncoder();
const out = (offset, value) => encodeTerminalFrame({ kind: 'output', offset, bytes: typeof value === 'string' ? text.encode(value) : value });
const asArrayBuffer = (bytes) => bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength);

function harness(options = {}) {
  const calls = { attach: [], detach: [], detachOwners: [], ack: [] };
  const channels = [];
  const listeners = new Map();
  const transport = createChannelTransport({
    createChannel: () => {
      const channel = { onmessage: () => {} };
      channels.push(channel);
      return channel;
    },
    attach: async (sessionId, fromOffset, _channel, owner) => { calls.attach.push({ sessionId, fromOffset, owner }); },
    detach: async (sessionId, owner) => { calls.detach.push(sessionId); calls.detachOwners.push(owner); },
    ack: async (sessionId, offset, owner) => { calls.ack.push({ sessionId, offset, owner }); },
    listen: async (event, handler) => {
      listeners.set(event, handler);
      return () => listeners.delete(event);
    },
    ackDelayMs: 5,
    closeFallbackMs: 20,
    ...options
  });
  const events = [];
  const handlers = {
    output: (data, written) => {
      events.push(['output', typeof data === 'string' ? data : new TextDecoder().decode(data)]);
      if (!options.holdWrites) written();
    },
    cwd: (cwd) => events.push(['cwd', cwd]),
    exited: () => events.push(['exited']),
    failed: (error) => events.push(['failed', String(error)])
  };
  return { transport, calls, channels, listeners, events, handlers };
}

const tick = (ms = 15) => new Promise((resolve) => setTimeout(resolve, ms));

test('frames round trip and malformed payloads are rejected', () => {
  for (const frame of [
    { kind: 'output', offset: 0, bytes: text.encode('hi') },
    { kind: 'output', offset: 2 ** 40, bytes: new Uint8Array([0, 255]) },
    { kind: 'gap', offset: 12, lost: 34 },
    { kind: 'cwd', cwd: 'C:\\dev\\é' },
    { kind: 'closed', reason: 'exited' }
  ]) {
    assert.deepEqual(parseTerminalFrame(encodeTerminalFrame(frame)), frame);
  }
  assert.equal(parseTerminalFrame(new Uint8Array([])), null);
  assert.equal(parseTerminalFrame(new Uint8Array([9, 1, 2])), null);
  assert.equal(parseTerminalFrame(new Uint8Array([1, 0, 0])), null, 'truncated offset');
  assert.equal(parseTerminalFrame('not bytes'), null);
});

test('frames are accepted as ArrayBuffer, typed array or number array', () => {
  const frame = out(0, 'ok');
  assert.equal(parseTerminalFrame(asArrayBuffer(frame)).kind, 'output');
  assert.equal(parseTerminalFrame(frame).kind, 'output');
  assert.equal(parseTerminalFrame([...frame]).kind, 'output');
});

test('subscribing attaches from offset 0 and delivers bytes in order, exactly once', async () => {
  const { transport, calls, channels, events, handlers } = harness();
  transport.subscribe('s1', handlers);
  assert.deepEqual(calls.attach.map(({ sessionId, fromOffset }) => ({ sessionId, fromOffset })), [{ sessionId: 's1', fromOffset: 0 }]);
  channels[0].onmessage(asArrayBuffer(out(0, 'hello ')));
  channels[0].onmessage(asArrayBuffer(out(6, 'world')));
  // A duplicate delivery of an earlier range (replay overlap) is dropped; the new tail is kept.
  channels[0].onmessage(asArrayBuffer(out(0, 'hello world!')));
  assert.deepEqual(events, [['output', 'hello '], ['output', 'world'], ['output', '!']]);
});

test('multi-byte characters split across frames are preserved byte-for-byte', async () => {
  const { transport, channels, handlers } = harness();
  const received = [];
  transport.subscribe('s1', { ...handlers, output: (data) => received.push(data) });
  const bytes = text.encode('a\u2713b');
  channels[0].onmessage(out(0, bytes.subarray(0, 2)));
  channels[0].onmessage(out(2, bytes.subarray(2)));
  const joined = new Uint8Array(received.flatMap((chunk) => [...chunk]));
  assert.equal(new TextDecoder().decode(joined), 'a\u2713b');
});

test('re-subscribing attaches from the position already received, so nothing is replayed twice', async () => {
  const { transport, calls, channels, events, handlers } = harness();
  const first = transport.subscribe('s1', handlers);
  channels[0].onmessage(out(0, 'abcdef'));
  first.dispose();
  await tick();
  assert.deepEqual(calls.detach, ['s1']);
  assert.ok(calls.ack.some((ack) => ack.offset === 6), 'final position acknowledged on dispose');
  transport.subscribe('s1', handlers);
  assert.deepEqual({ ...calls.attach[1], owner: undefined }, { sessionId: 's1', fromOffset: 6, owner: undefined });
  events.length = 0;
  // The old channel is dead; only the new one delivers.
  channels[0].onmessage(out(6, 'ignored'));
  channels[1].onmessage(out(6, 'ghi'));
  assert.deepEqual(events, [['output', 'ghi']]);
});

test('a gap frame becomes a visible marker and advances the position', async () => {
  const { transport, channels, events, handlers, calls } = harness();
  transport.subscribe('s1', handlers);
  channels[0].onmessage(out(0, 'a'));
  channels[0].onmessage(encodeTerminalFrame({ kind: 'gap', offset: 1, lost: 100 }));
  channels[0].onmessage(out(101, 'z'));
  assert.equal(events[0][1], 'a');
  assert.match(events[1][1], /skipped: 100 bytes/);
  assert.deepEqual(events[2], ['output', 'z']);
  await tick();
  assert.equal(calls.ack.at(-1).offset, 102);
});

test('output positions that skip ahead without a gap frame are surfaced, never hidden', async () => {
  const { transport, channels, events, handlers } = harness();
  transport.subscribe('s1', handlers);
  channels[0].onmessage(out(0, 'a'));
  channels[0].onmessage(out(10, 'b'));
  assert.match(events[1][1], /skipped: 9 bytes/);
  assert.deepEqual(events[2], ['output', 'b']);
});

test('closed arrives after the final output and ends the pane once', async () => {
  const { transport, channels, events, handlers } = harness();
  transport.subscribe('s1', handlers);
  channels[0].onmessage(out(0, 'bye'));
  channels[0].onmessage(encodeTerminalFrame({ kind: 'closed', reason: 'exited' }));
  channels[0].onmessage(out(3, 'after'));
  channels[0].onmessage(encodeTerminalFrame({ kind: 'closed', reason: 'again' }));
  assert.deepEqual(events, [['output', 'bye'], ['exited']]);
});

test('cwd control frames reach the pane in order with output', async () => {
  const { transport, channels, events, handlers } = harness();
  transport.subscribe('s1', handlers);
  channels[0].onmessage(encodeTerminalFrame({ kind: 'cwd', cwd: 'C:\\a' }));
  channels[0].onmessage(out(0, 'x'));
  channels[0].onmessage(encodeTerminalFrame({ kind: 'cwd', cwd: 'C:\\b' }));
  assert.deepEqual(events, [['cwd', 'C:\\a'], ['output', 'x'], ['cwd', 'C:\\b']]);
});

test('acknowledgements are batched by size and by delay', async () => {
  const { transport, channels, calls, handlers } = harness({ ackBytes: 100 });
  transport.subscribe('s1', handlers);
  channels[0].onmessage(out(0, 'x'.repeat(150)));
  assert.deepEqual(calls.ack.map(({ sessionId, offset }) => ({ sessionId, offset })), [{ sessionId: 's1', offset: 150 }], 'size threshold acks immediately');
  channels[0].onmessage(out(150, 'y'.repeat(10)));
  assert.equal(calls.ack.length, 1, 'small remainder waits for the delay');
  await tick(30);
  assert.equal(calls.ack.at(-1).offset, 160);
});

test('an attach failure ends the subscription with failed()', async () => {
  const { transport, events, handlers } = harness({ attach: async () => { throw new Error('Terminal session not found'); } });
  transport.subscribe('s1', handlers);
  await tick();
  assert.deepEqual(events, [['failed', 'Error: Terminal session not found']]);
});

test('the closed event reports to the observer and only arms a fallback for a claimed pane', async () => {
  const observed = [];
  const { transport, channels, listeners, events, handlers } = harness({
    observer: { sessionClosed: (sessionId, claimed) => observed.push([sessionId, claimed]) }
  });
  await tick(0);
  transport.subscribe('s1', handlers);
  channels[0].onmessage(out(0, 'last'));
  listeners.get('stack-terminal:closed')({ payload: { sessionId: 's1' } });
  listeners.get('stack-terminal:closed')({ payload: { sessionId: 'unclaimed' } });
  assert.deepEqual(observed, [['s1', true], ['unclaimed', false]]);
  assert.deepEqual(events, [['output', 'last']], 'the event alone does not end the pane before CLOSED');
  channels[0].onmessage(out(4, '!'));
  channels[0].onmessage(encodeTerminalFrame({ kind: 'closed', reason: 'exited' }));
  assert.deepEqual(events.map((event) => event[0]), ['output', 'output', 'exited']);
  await tick(40);
  assert.equal(events.filter((event) => event[0] === 'exited').length, 1, 'fallback never double-ends');
});

test('a channel that never delivers CLOSED is ended by the event fallback', async () => {
  const { transport, listeners, events, handlers } = harness();
  await tick(0);
  transport.subscribe('s1', handlers);
  listeners.get('stack-terminal:closed')({ payload: { sessionId: 's1' } });
  await tick(40);
  assert.deepEqual(events, [['exited']]);
});

test('release forgets the stream position and dispose detaches listeners', async () => {
  const { transport, calls, listeners, channels, handlers } = harness();
  await tick(0);
  transport.subscribe('s1', handlers);
  channels[0].onmessage(out(0, 'abc'));
  transport.release('s1');
  transport.subscribe('s1', handlers);
  assert.equal(calls.attach.at(-1).fromOffset, 0);
  transport.dispose();
  assert.equal(listeners.size, 0);
});

test('a pane returning to an exited session attaches (ring replay then CLOSED) and a drained one ends as exited', async () => {
  const replaying = harness();
  await tick(0);
  replaying.listeners.get('stack-terminal:closed')({ payload: { sessionId: 's1' } });
  replaying.transport.subscribe('s1', replaying.handlers);
  assert.equal(replaying.calls.attach.length, 1, 'an exited session is still attachable');
  replaying.channels[0].onmessage(out(0, 'while you were away'));
  replaying.channels[0].onmessage(encodeTerminalFrame({ kind: 'closed', reason: 'exited' }));
  assert.deepEqual(replaying.events, [['output', 'while you were away'], ['exited']]);

  const drained = harness({ attach: async () => { throw new Error('Terminal session not found'); } });
  await tick(0);
  drained.listeners.get('stack-terminal:closed')({ payload: { sessionId: 's1' } });
  drained.transport.subscribe('s1', drained.handlers);
  await tick();
  assert.deepEqual(drained.events, [['exited']], 'a session the backend no longer has is an exit, not a failure');
});

test('an attach rejected after the closed event arrived mid-attach is an exit, not a failure', async () => {
  let rejectAttach;
  const { transport, listeners, events, handlers } = harness({
    attach: () => new Promise((_, reject) => { rejectAttach = reject; })
  });
  await tick(0);
  transport.subscribe('s1', handlers);
  listeners.get('stack-terminal:closed')({ payload: { sessionId: 's1' } });
  rejectAttach(new Error('Terminal session not found'));
  await tick(5);
  assert.deepEqual(events, [['exited']]);
});

test('a throwing output handler is reported and does not stall the channel or the send window', async () => {
  const errors = [];
  const { transport, channels, calls, events } = harness({ onError: (error) => errors.push(String(error)), ackBytes: 1 });
  transport.subscribe('s1', {
    output: (data, written) => { events.push(['output', new TextDecoder().decode(data)]); void written; throw new Error('xterm exploded'); },
    cwd: () => { throw new Error('cwd exploded'); },
    exited: () => { throw new Error('exit exploded'); },
    failed: () => {}
  });
  channels[0].onmessage(out(0, 'one'));
  channels[0].onmessage(encodeTerminalFrame({ kind: 'cwd', cwd: 'C:/x' }));
  channels[0].onmessage(out(3, 'two'));
  assert.deepEqual(events, [['output', 'one'], ['output', 'two']], 'later frames are still dispatched');
  assert.deepEqual(calls.ack.map((ack) => ack.offset), [3, 6], 'the bytes were counted as handled, so the window reopens');
  channels[0].onmessage(encodeTerminalFrame({ kind: 'closed', reason: 'exited' }));
  assert.equal(errors.length, 4);
});

test('output is acknowledged only after the pane reports it written', async () => {
  const held = [];
  const { transport, channels, calls } = harness({ ackBytes: 1 });
  transport.subscribe('s1', {
    output: (_data, written) => held.push(written),
    cwd: () => {}, exited: () => {}, failed: () => {}
  });
  channels[0].onmessage(out(0, 'abcd'));
  channels[0].onmessage(out(4, 'efgh'));
  assert.equal(calls.ack.length, 0, 'a busy terminal holds back the acknowledgement');
  held[0]();
  assert.deepEqual(calls.ack.map((ack) => ack.offset), [4]);
  held[1]();
  held[1]();
  assert.deepEqual(calls.ack.map((ack) => ack.offset), [4, 8]);
});

test('each attach has its own owner token and a stale pane cannot detach the newer one', async () => {
  const { transport, calls } = harness();
  const first = transport.subscribe('s1', harness().handlers);
  const second = transport.subscribe('s1', harness().handlers);
  assert.notEqual(calls.attach[0].owner, calls.attach[1].owner);
  first.dispose();
  await tick();
  assert.deepEqual(calls.detach, [], 'the replaced pane never detaches the newer sink');
  second.dispose();
  await tick();
  assert.deepEqual(calls.detachOwners, [calls.attach[1].owner]);
});

test('remembered closed sessions are bounded to the newest', async () => {
  const { listeners, transport, events, handlers } = harness({ attach: async () => { throw new Error('not found'); } });
  await tick(0);
  for (let index = 0; index < 400; index += 1) listeners.get('stack-terminal:closed')({ payload: { sessionId: `old-${index}` } });
  transport.subscribe('old-0', handlers);
  await tick();
  assert.deepEqual(events, [['failed', 'Error: not found']], 'the oldest entry was forgotten');
  transport.subscribe('old-399', handlers);
  await tick();
  assert.deepEqual(events.at(-1), ['exited']);
});
