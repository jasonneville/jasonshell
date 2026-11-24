import { createLatest } from '../../lib/latest';
import {
  getSpeechModelStatus,
  importSpeechModel,
  importSpeechModelFolder,
  type SpeechModelStatus
} from '../../lib/speech';

type ImportModel = typeof importSpeechModel;

export type SpeechModelApi = {
  getStatus: typeof getSpeechModelStatus;
  importArchive: ImportModel;
  importFolder: ImportModel;
};

const defaultApi: SpeechModelApi = {
  getStatus: getSpeechModelStatus,
  importArchive: importSpeechModel,
  importFolder: importSpeechModelFolder
};

const POLL_WHILE_LOADING_MS = 1000;

function errorText(error: unknown, fallback: string): string {
  return typeof error === 'string' ? error : error instanceof Error ? error.message : fallback;
}

/** Speech model status, polling while the model loads, and archive/folder import. */
export class SpeechModelController {
  model = $state.raw<SpeechModelStatus | null>(null);
  busy = $state(false);
  error = $state('');

  readonly label = $derived(
    this.model?.state === 'ready'
      ? `Speech model ready (${this.model.source === 'installed' ? 'installed' : 'bundled'}).`
      : this.model?.state === 'loading'
        ? 'Loading speech model…'
        : this.model?.state === 'missing'
          ? 'Speech model not installed.'
          : this.model?.state === 'error'
            ? 'Speech model unavailable. Import a compatible archive or folder.'
            : 'Checking speech model…'
  );

  #mounted = false;
  #requests = createLatest();
  #timer: ReturnType<typeof setTimeout> | undefined;
  readonly #api: SpeechModelApi;

  constructor(api: Partial<SpeechModelApi> = {}) {
    this.#api = { ...defaultApi, ...api };
  }

  /** Start tracking; returns the disposer. */
  mount(): () => void {
    this.#mounted = true;
    void this.refresh();
    return () => {
      this.#mounted = false;
      this.#requests.retire();
      clearTimeout(this.#timer);
    };
  }

  #scheduleRefresh() {
    clearTimeout(this.#timer);
    if (this.#mounted && !this.busy && this.model?.state === 'loading') {
      this.#timer = setTimeout(() => void this.refresh(), POLL_WHILE_LOADING_MS);
    }
  }

  async refresh(preserveImportError = false) {
    const token = this.#requests.begin();
    try {
      const model = await this.#api.getStatus();
      if (!this.#mounted || !this.#requests.isCurrent(token)) return;
      this.model = model;
      if (!preserveImportError) this.error = model.error ?? '';
      this.#scheduleRefresh();
    } catch (error) {
      if (!this.#mounted || !this.#requests.isCurrent(token)) return;
      this.model = { state: 'error', source: null, error: null };
      if (!preserveImportError) {
        this.error = errorText(error, 'Could not check speech model. Try importing a compatible archive or folder.');
      }
    }
  }

  importArchive = () => this.#import(this.#api.importArchive);
  importFolder = () => this.#import(this.#api.importFolder);

  async #import(importModel: ImportModel) {
    if (this.busy) return;
    const token = this.#requests.begin();
    clearTimeout(this.#timer);
    this.busy = true;
    this.error = '';
    try {
      const result = await importModel();
      if (!this.#mounted || !this.#requests.isCurrent(token)) return;
      this.model = result.model;
      this.error = result.model.error ?? '';
    } catch (error) {
      if (!this.#mounted || !this.#requests.isCurrent(token)) return;
      this.error = errorText(error, 'Import failed. Choose a complete Parakeet v2 int8 archive or folder and try again.');
      if (!this.model) {
        this.busy = false;
        void this.refresh(true);
      }
    } finally {
      if (this.#mounted && this.#requests.isCurrent(token)) {
        this.busy = false;
        this.#scheduleRefresh();
      }
    }
  }
}
