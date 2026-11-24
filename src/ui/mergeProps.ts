type Props = Record<PropertyKey, unknown>;

/** Later objects win, but event handlers are chained. */
export function mergeProps(...sources: (object | undefined)[]): Props {
  const merged: Props = {};
  for (const source of sources) {
    if (!source) continue;
    for (const key of Reflect.ownKeys(source)) {
      const next = (source as Props)[key];
      const previous = merged[key];
      if (typeof key === 'string' && /^on[a-z]/.test(key) && typeof previous === 'function' && typeof next === 'function') {
        merged[key] = function (this: unknown, ...args: unknown[]) {
          previous.apply(this, args);
          next.apply(this, args);
        };
      } else if (next !== undefined) {
        merged[key] = next;
      }
    }
  }
  return merged;
}
