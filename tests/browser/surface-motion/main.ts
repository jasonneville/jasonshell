import '../../../src/app.css';
import { emit } from '@tauri-apps/api/event';
import { mount } from 'svelte';
import { IPC_COMMANDS } from '../../../src/ipc/commands';
import { installPageMockIpc } from '../support/pageMockIpc';
// @ts-ignore plain fixture component
import Harness from './Harness.svelte';

const ackCommand = (IPC_COMMANDS as Record<string, string>).surfaceClosedAck;
const acks: { nonce: unknown; at: number }[] = [];
const handlers: Record<string, (args: { nonce: unknown }) => unknown> = {};
if (ackCommand) handlers[ackCommand] = (args) => { acks.push({ nonce: args.nonce, at: performance.now() }); return undefined; };
installPageMockIpc(handlers as never, { label: 'audio-panel' });

mount(Harness, { target: document.querySelector('#surface')! });

(window as unknown as Record<string, unknown>).surfaceMotionFixture = {
  missingCommands: ackCommand ? [] : ['surface_closed_ack'],
  acks,
  /** Mirrors Rust `surface:closing`; returns the emit time for timing assertions. */
  async closing(nonce: number, maxMs = 140) { const at = performance.now(); await emit('surface:closing', { nonce, reason: 'escape', maxMs }); return at; },
  async cancel(nonce: number) { await emit('surface:closing-cancelled', { nonce }); },
  /** Mirrors Rust `surface:shown`: native took the window from hidden to shown. */
  async shown() { await emit('surface:shown', {}); },
  /** Mirrors the document turning visible (also what uncovering a window does). */
  uncover() { Object.defineProperty(document, 'hidden', { configurable: true, get: () => false }); document.dispatchEvent(new Event('visibilitychange')); }
};
document.documentElement.dataset.ready = 'true';
