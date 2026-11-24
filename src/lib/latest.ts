/**
 * Latest-only guard: a single primitive for stale-response rejection.
 *
 * `begin()` starts a new generation and retires the previous one. A token is current until the
 * next `begin()` or `retire()`.
 */
export type LatestToken = { readonly generation: number };

export type Latest = {
  begin(): LatestToken;
  isCurrent(token: LatestToken): boolean;
  retire(): void;
  /** Resolve with the value, or `undefined` when the token was retired while waiting. Rejections of stale work are swallowed. */
  guard<T>(token: LatestToken, work: Promise<T>): Promise<T | undefined>;
};

export function createLatest(): Latest {
  let current = 0;
  const isCurrent = (token: LatestToken) => token.generation === current;
  return {
    begin() {
      current += 1;
      return { generation: current };
    },
    isCurrent,
    retire() {
      current += 1;
    },
    async guard<T>(token: LatestToken, work: Promise<T>): Promise<T | undefined> {
      try {
        const value = await work;
        return isCurrent(token) ? value : undefined;
      } catch (error) {
        if (isCurrent(token)) throw error;
        return undefined;
      }
    }
  };
}
