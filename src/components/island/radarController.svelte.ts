// Radar frames of one island panel window. The map itself is client-side (MapLibre, radarMap.ts); Rust only lists the
// RainViewer frames of the last hour (`weather_radar_frames`, no arguments) and proxies every tile. This keeps the newest
// list in memory (never persisted): `ensure()` asks unless the frames are younger than ten minutes (a failure is retried
// after a minute) and never sends a second request while one runs. The panel calls `release()` when it closes: an answer
// still in flight is dropped (generation) and the frames in hand stay on screen but go stale, so the next open asks again.
import { IPC_COMMANDS } from '../../ipc/commands';
import { invoke } from '../../ipc/invoke';

/** Frames younger than this are reused (RainViewer publishes a frame every 10 minutes). */
export const RADAR_FRESH_MS = 10 * 60_000;
/** A failed request is tried again after this long while the radar stays visible. */
export const RADAR_RETRY_MS = 60_000;

/** One radar frame: its Unix time (s) and the RainViewer path id its tiles are fetched by. */
export interface RadarFrame {
  time: number;
  id: string;
}

const HEX_ID = /^[0-9a-f]{1,32}$/i;

/** The frame list of a `weather_radar_frames` answer, or null when it is malformed. */
function readFrames(value: unknown): RadarFrame[] | null {
  if (!Array.isArray(value)) return null;
  const frames: RadarFrame[] = [];
  for (const item of value) {
    if (!item || typeof item !== 'object') return null;
    const { time, id } = item as { time?: unknown; id?: unknown };
    if (typeof time !== 'number' || !Number.isFinite(time) || typeof id !== 'string' || !HEX_ID.test(id)) return null;
    frames.push({ time, id });
  }
  return frames;
}

export class RadarController {
  /** The newest frames, oldest first (kept while a refresh loads or after a refresh failed). */
  frames = $state.raw<RadarFrame[]>([]);
  loading = $state(false);
  failed = $state(false);
  /** A list (possibly empty) has been received: the map can be shown. */
  received = $state(false);
  #receivedAt = 0;
  #failedAt = 0;
  /** Bumped by `release()`: answers of an older generation are dropped. */
  #generation = 0;

  /** Fetch the frame list unless it is fresh, a failure is recent, or a request is already running. */
  ensure(): void {
    if (this.loading) return;
    const now = Date.now();
    if (this.failed && now - this.#failedAt < RADAR_RETRY_MS) return;
    if (!this.failed && this.#receivedAt > 0 && now - this.#receivedAt < RADAR_FRESH_MS) return;
    const generation = this.#generation;
    this.loading = true;
    invoke(IPC_COMMANDS.weatherRadarFrames, {})
      .then((value: unknown) => {
        if (generation !== this.#generation) return;
        const frames = readFrames(value);
        if (frames === null) {
          console.error('Island panel: the radar frame list was malformed');
          this.#fail();
          return;
        }
        this.frames = frames;
        this.received = true;
        this.failed = false;
        this.#receivedAt = Date.now();
      })
      .catch(() => {
        if (generation === this.#generation) this.#fail();
      })
      .finally(() => {
        if (generation === this.#generation) this.loading = false;
      });
  }

  /** The panel closed: drop an answer still in flight; frames in hand stay (shown on the next open) but are stale. */
  release(): void {
    this.#generation += 1;
    this.loading = false;
    this.failed = false;
    this.#receivedAt = 0;
    this.#failedAt = 0;
  }

  #fail() {
    this.failed = true;
    this.#failedAt = Date.now();
  }
}
