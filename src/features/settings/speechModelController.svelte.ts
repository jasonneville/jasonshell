import { createLatest } from '../../lib/latest';
import { importSpeechModel, importSpeechModelFolder, type SpeechModelStatus } from '../../lib/speech';
import { stateFeed } from '../../lib/stateFeed.svelte';

type ImportModel = typeof importSpeechModel;

export type SpeechModelApi = {
  importArchive: ImportModel;
  importFolder: ImportModel;
};

const defaultApi: SpeechModelApi = {
  importArchive: importSpeechModel,
  importFolder: importSpeechModelFolder
};

function errorText(error: unknown, fallback: string): string {
  return typeof error === 'string' ? error : error instanceof Error ? error.message : fallback;
}

/**
 * Speech model status and archive/folder import. The status is the Rust `speech-model` feed: Rust notifies on every
 * lifecycle transition (load started or finished, import began or ended, idle unload), so there is no polling while
 * the model loads. An import's reply is not state; the next frame is.
 */
export class SpeechModelController {
  model = $state.raw<SpeechModelStatus | null>(null);
  busy = $state(false);
  error = $state('');
  readonly #feed = stateFeed('speech-model');
  /** The feed ended in an error or is closed before any status arrived: shown as unavailable, never as "checking". */
  readonly #unavailable = $derived(
    this.model === null
      && (this.#feed.status === 'error' || this.#feed.status === 'closed' || this.#feed.error !== null)
  );

  readonly label = $derived(
    this.model?.state === 'ready'
      ? `Speech model ready (${this.model.source === 'installed' ? 'installed' : 'bundled'}).`
      : this.model?.state === 'unloaded'
        ? 'Speech model installed. It loads on first use.'
        : this.model?.state === 'loading'
          ? 'Loading speech model…'
          : this.model?.state === 'missing'
            ? 'Speech model not installed.'
            : this.model?.state === 'error' || this.#unavailable
              ? 'Speech model unavailable. Import a compatible archive or folder.'
              : 'Checking speech model…'
  );

  #mounted = false;
  /** The message of the last rejected import (cleared when the next import starts). */
  #importError = '';
  #requests = createLatest();
  readonly #api: SpeechModelApi;

  constructor(api: Partial<SpeechModelApi> = {}) {
    this.#api = { ...defaultApi, ...api };
  }

  /** Start following the feed; returns the disposer. */
  mount(): () => void {
    this.#mounted = true;
    const stop = this.#feed.onSnapshot((model) => {
      if (!this.#mounted) return;
      this.model = model;
      // An import in flight owns the message line until it settles.
      // A rejected import's error stays until the user acts (a new import) or a frame carries an error of its own.
      if (!this.busy) this.error = model.error ?? this.#importError;
    });
    const release = this.#feed.start();
    return () => {
      this.#mounted = false;
      this.#requests.retire();
      stop();
      release();
    };
  }

  importArchive = () => this.#import(this.#api.importArchive);
  importFolder = () => this.#import(this.#api.importFolder);

  async #import(importModel: ImportModel) {
    if (this.busy) return;
    const token = this.#requests.begin();
    this.busy = true;
    this.error = '';
    this.#importError = '';
    try {
      const result = await importModel();
      if (!this.#mounted || !this.#requests.isCurrent(token)) return;
      this.error = result.model.error ?? '';
    } catch (error) {
      if (!this.#mounted || !this.#requests.isCurrent(token)) return;
      this.#importError = errorText(error, 'Import failed. Choose a complete Parakeet v2 int8 archive or folder and try again.');
      this.error = this.#importError;
    } finally {
      if (this.#mounted && this.#requests.isCurrent(token)) this.busy = false;
    }
  }
}
