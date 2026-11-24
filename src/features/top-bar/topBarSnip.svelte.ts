import { tick } from 'svelte';
import { hasIpcCode } from '../../ipc/invoke.js';
import { isSnipHotkeyFeedback, isSnipToken, sameSnip, snipBarReady, startSnip, type SnipToken } from '../../lib/snipping';
import type { TopBarRefs } from './topBarRefs';

/** Screenshot-snip start button and the prepare/release handshake with the native capture overlay. */
export class SnipController {
  preparing = $state.raw<SnipToken | null>(null);
  startPending = $state(false);
  startError = $state('');
  #mounted = false;
  #latestToken: SnipToken | null = null;
  #epoch = 0;
  #frame: number | null = null;
  #latestHotkeyAttempt = 0n;
  #hotkeyErrorReported = false;
  readonly #refs: TopBarRefs;

  constructor(refs: TopBarRefs) {
    this.#refs = refs;
  }

  mount() {
    this.#mounted = true;
  }

  dispose() {
    this.#mounted = false;
    this.#invalidateFrame();
    this.preparing = null;
  }

  receiveHotkeyFeedback = (value: unknown) => {
    // Validate the complete payload before advancing the exact u64 watermark.
    if (!this.#mounted || !isSnipHotkeyFeedback(value)) return;
    const attempt = BigInt(value.attempt);
    if (attempt < this.#latestHotkeyAttempt) return;
    if (attempt > this.#latestHotkeyAttempt) {
      this.#latestHotkeyAttempt = attempt;
      this.#hotkeyErrorReported = false;
      this.startError = '';
    }
    if (value.status !== 'error' || this.#hotkeyErrorReported) return;
    this.#hotkeyErrorReported = true;
    this.startError = value.code === 'readiness-timeout'
      ? 'Screen snip timed out. Try again.'
      : 'Could not capture screen. Try again.';
  };

  async requestSnip() {
    if (this.startPending || this.preparing) return;
    this.startPending = true;
    this.startError = '';
    try {
      // Remove prior failure feedback before native capture can begin.
      await tick();
      if (!this.#mounted) return;
      await startSnip();
    } catch (error) {
      if (!this.#mounted) return;
      this.startError = hasIpcCode(error, 'timeout')
        ? 'Screen snip timed out. Try again.'
        : 'Could not capture screen. Try again.';
    } finally {
      this.startPending = false;
    }
  }

  #invalidateFrame() {
    ++this.#epoch;
    if (this.#frame !== null) cancelAnimationFrame(this.#frame);
    this.#frame = null;
  }

  prepareBar = async (value: unknown) => {
    if (!this.#mounted || !isSnipToken(value)) return;
    if (this.#latestToken && BigInt(value.generation) <= BigInt(this.#latestToken.generation)) return;
    this.#invalidateFrame();
    const token = { generation: value.generation, captureId: value.captureId };
    this.#latestToken = token;
    this.preparing = token;
    // Native hotkey starts also discard feedback from an earlier failed click.
    this.startError = '';
    const epoch = this.#epoch;
    await tick();
    if (!this.#mounted || epoch !== this.#epoch || !sameSnip(this.preparing, token)) return;
    this.#frame = requestAnimationFrame(() => {
      this.#frame = null;
      const root = this.#refs.root;
      if (!this.#mounted || epoch !== this.#epoch || !sameSnip(this.preparing, token)
        || !root?.isConnected || !root.classList.contains('snip-preparing')) return;
      const tooltips = root.querySelectorAll('.melt-action-button-tooltip');
      if (Array.from(tooltips).some((tooltip) => getComputedStyle(tooltip).display !== 'none')) return;
      void snipBarReady(token).catch(() => undefined);
    });
  };

  releaseBar = (value: unknown) => {
    if (!this.#mounted || !isSnipToken(value) || !sameSnip(this.preparing, value)) return;
    this.#invalidateFrame();
    this.preparing = null;
  };
}
