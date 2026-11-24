/**
 * Runs async operations strictly one after another, whatever happened to the previous one.
 *
 * `shouldRun` is evaluated when an operation reaches the head of the queue, so work queued for a
 * pane that has since been disposed resolves with `undefined` instead of touching the backend.
 */
export class SerialQueue {
  private tail: Promise<void> = Promise.resolve();

  run<T>(operation: () => Promise<T>, shouldRun: () => boolean = () => true): Promise<T | undefined> {
    const step = () => (shouldRun() ? operation() : Promise.resolve(undefined));
    const queued = this.tail.then(step, step);
    this.tail = queued.then(
      () => undefined,
      () => undefined
    );
    return queued;
  }
}
