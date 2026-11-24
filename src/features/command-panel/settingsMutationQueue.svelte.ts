import type { SettingsSnapshot } from './commandEditor';
import { cloneSettings } from './commandEditor';

type SettingsMutation = {
  revision: number;
  desired: SettingsSnapshot;
  rollback: SettingsSnapshot;
  focusId: string | null;
  resolve: (value: SettingsSnapshot) => void;
  reject: (error: unknown) => void;
};

export type SettingsMutationHost = {
  /** Persist a snapshot and return what the backend accepted. */
  save(snapshot: SettingsSnapshot): Promise<SettingsSnapshot>;
  isDisposed(): boolean;
  /** The newest queued mutation was accepted: show the accepted settings. */
  applyAccepted(accepted: SettingsSnapshot): void;
  /** The last queued mutation failed: show `snapshot` again and return focus to `focusId`. */
  rollbackTo(snapshot: SettingsSnapshot, focusId: string | null): void;
};

/**
 * Serialises quick-command settings saves. Mutations apply optimistically in the caller; this queue
 * saves them one at a time and, when the final one fails, rolls back to the last accepted state
 * (or the failing mutation's own rollback when nothing newer was accepted).
 */
export class SettingsMutationQueue {
  /** A save is running or waiting: structural edits (delete, reorder, duplicate) must not start. */
  saving = $state(false);
  /** Same as `saving` for the structural-edit guard, kept distinct to mirror the in-flight/queued rule. */
  structuralPending = $state(false);

  #revision = 0;
  #latestAcceptedRevision = 0;
  #latestAccepted: SettingsSnapshot;
  #queue: SettingsMutation[] = [];
  #inFlight = false;
  readonly #host: SettingsMutationHost;

  constructor(host: SettingsMutationHost, initial: SettingsSnapshot) {
    this.#host = host;
    this.#latestAccepted = initial;
  }

  /** Record backend settings loaded outside a save (initial load) as the rollback baseline. */
  setBaseline(snapshot: SettingsSnapshot) {
    this.#latestAccepted = snapshot;
  }

  enqueue(desired: SettingsSnapshot, rollback: SettingsSnapshot, focusId: string | null): Promise<SettingsSnapshot> {
    const revision = ++this.#revision;
    this.saving = true;
    this.#syncPending();
    return new Promise<SettingsSnapshot>((resolve, reject) => {
      this.#queue.push({ revision, desired, rollback, focusId, resolve, reject });
      void this.#drain();
    });
  }

  #syncPending() {
    this.structuralPending = this.#inFlight || this.#queue.length > 0;
  }

  async #drain() {
    if (this.#inFlight || this.#host.isDisposed()) return;
    const mutation = this.#queue.shift();
    if (!mutation) {
      this.saving = false;
      this.#syncPending();
      return;
    }
    this.#inFlight = true;
    this.#syncPending();
    try {
      const saved = await this.#host.save(mutation.desired);
      if (this.#host.isDisposed()) {
        mutation.resolve(cloneSettings(saved));
        return;
      }
      const accepted = cloneSettings(saved);
      this.#latestAccepted = accepted;
      this.#latestAcceptedRevision = mutation.revision;
      if (mutation.revision === this.#revision) this.#host.applyAccepted(accepted);
      mutation.resolve(accepted);
    } catch (error) {
      if (this.#queue.length === 0) {
        const rollback = this.#latestAcceptedRevision < mutation.revision ? mutation.rollback : this.#latestAccepted;
        this.#host.rollbackTo(rollback, mutation.focusId);
      }
      mutation.reject(error);
    } finally {
      this.#inFlight = false;
      this.saving = this.#queue.length > 0;
      this.#syncPending();
      if (this.#queue.length > 0) void this.#drain();
    }
  }
}
