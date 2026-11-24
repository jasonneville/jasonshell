import { describe, expect, it } from 'vitest';
import { latestInvoke, serialInvoke } from '../../src/lib/ipcLane';

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((r) => (resolve = r));
  return { promise, resolve };
}

describe('ipcLane', () => {
  it('starts an idle lane synchronously and runs later calls strictly in order', async () => {
    const order: string[] = [];
    const first = deferred<void>();
    let started = false;
    const a = serialInvoke('t', () => {
      started = true;
      order.push('a:start');
      return first.promise.then(() => void order.push('a:end'));
    });
    expect(started).toBe(true);
    const b = serialInvoke('t', async () => void order.push('b'));
    const c = serialInvoke('t', async () => void order.push('c'));
    await Promise.resolve();
    expect(order).toEqual(['a:start']);
    first.resolve();
    await Promise.all([a, b, c]);
    expect(order).toEqual(['a:start', 'a:end', 'b', 'c']);
  });

  it('keeps the lane moving after a failure and isolates keys', async () => {
    const failing = serialInvoke('f', () => Promise.reject(new Error('boom')));
    await expect(failing).rejects.toThrow('boom');
    await expect(serialInvoke('f', async () => 7)).resolves.toBe(7);
    const gate = deferred<void>();
    void serialInvoke('slow', () => gate.promise);
    await expect(serialInvoke('other', async () => 1)).resolves.toBe(1);
    gate.resolve();
  });

  it('latestInvoke applies only the newest queued value and answers superseded callers', async () => {
    const sent: number[] = [];
    const gate = deferred<void>();
    const send = (value: number) => async () => {
      sent.push(value);
      if (value === 1) await gate.promise;
      return value;
    };
    const first = latestInvoke('slider', send(1));
    const second = latestInvoke('slider', send(2));
    const third = latestInvoke('slider', send(3));
    gate.resolve();
    await expect(first).resolves.toBe(1);
    await expect(second).resolves.toBe(3);
    await expect(third).resolves.toBe(3);
    expect(sent).toEqual([1, 3]);
  });
});
