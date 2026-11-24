/** Pure text helpers and bounded buffers for terminal output. */

export const TERMINAL_REPLAY_LIMIT = 262_144;
export const TERMINAL_RECENT_LIMIT = 20_000;

export function stripTerminalAnsiControls(output: string): string {
  return output
    .replace(/\x1b\][^\x07]*(?:\x07|\x1b\\)/g, '')
    .replace(/\x1b(?:[@-Z\\-_]|\[[0-?]*[ -/]*[@-~])/g, '')
    .replace(/[\x00-\x08\x0b\x0c\x0e-\x1f\x7f]/g, '');
}

export function terminalOutputHasVisibleText(output: string): boolean {
  return stripTerminalAnsiControls(output).trim().length > 0;
}

/**
 * Keeps the newest `limit` UTF-16 units of an append-only text stream.
 *
 * Appends are amortised O(1): chunks are queued and the retained window is joined lazily by
 * `toString()`, instead of rebuilding a `(old + new).slice(-limit)` string for every chunk.
 */
export class TailBuffer {
  private chunks: string[] = [];
  private head = 0;
  private size = 0;

  constructor(private readonly limit: number) {}

  get length(): number {
    return Math.min(this.size, this.limit);
  }

  append(text: string): void {
    if (!text) return;
    if (text.length >= this.limit) {
      this.chunks = [text.slice(-this.limit)];
      this.head = 0;
      this.size = this.chunks[0].length;
      return;
    }
    this.chunks.push(text);
    this.size += text.length;
    // Drop whole leading chunks that can no longer contribute to the retained window.
    while (this.head < this.chunks.length - 1 && this.size - this.chunks[this.head].length >= this.limit) {
      this.size -= this.chunks[this.head].length;
      this.chunks[this.head] = '';
      this.head += 1;
    }
    if (this.head > 64 && this.head * 2 > this.chunks.length) {
      this.chunks = this.chunks.slice(this.head);
      this.head = 0;
    }
  }

  toString(): string {
    if (this.chunks.length - this.head === 0) return '';
    if (this.chunks.length - this.head === 1 && this.size <= this.limit) return this.chunks[this.head];
    const joined = (this.head === 0 ? this.chunks : this.chunks.slice(this.head)).join('');
    const retained = joined.length > this.limit ? joined.slice(-this.limit) : joined;
    this.chunks = [retained];
    this.head = 0;
    this.size = retained.length;
    return retained;
  }

  clear(): void {
    this.chunks = [];
    this.head = 0;
    this.size = 0;
  }
}

export type TerminalSessionLog = { replay: TailBuffer; recent: TailBuffer };

/** Per-session output retained outside any xterm, so a view can be rebuilt (tab switch) from it. Not reactive. */
export class TerminalSessionLogs {
  private readonly logs = new Map<string, TerminalSessionLog>();

  get(sessionId: string): TerminalSessionLog {
    let log = this.logs.get(sessionId);
    if (!log) {
      log = { replay: new TailBuffer(TERMINAL_REPLAY_LIMIT), recent: new TailBuffer(TERMINAL_RECENT_LIMIT) };
      this.logs.set(sessionId, log);
    }
    return log;
  }

  delete(sessionId: string): void {
    this.logs.delete(sessionId);
  }

  clear(): void {
    this.logs.clear();
  }
}
