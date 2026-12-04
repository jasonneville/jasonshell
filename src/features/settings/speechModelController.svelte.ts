import { createLatest } from '../../lib/latest';
import {
  cancelSpeechModelDownload,
  downloadSpeechModel,
  importSpeechModel,
  importSpeechModelFolder,
  SPEECH_MODEL_DOWNLOAD_BYTES,
  type SpeechModelStatus
} from '../../lib/speech';
import { stateFeed } from '../../lib/stateFeed.svelte';

type ImportModel = typeof importSpeechModel;

export type SpeechModelApi = {
  importArchive: ImportModel;
  importFolder: ImportModel;
  download: typeof downloadSpeechModel;
  cancelDownload: typeof cancelSpeechModelDownload;
};

const defaultApi: SpeechModelApi = {
  importArchive: importSpeechModel,
  importFolder: importSpeechModelFolder,
  download: downloadSpeechModel,
  cancelDownload: cancelSpeechModelDownload
};

function errorText(error: unknown, fallback: string): string {
  return typeof error === 'string' ? error : error instanceof Error ? error.message : fallback;
}

/** "~661 MB" / "~1.2 GB" (decimal units, as download sizes are usually quoted). */
function sizeLabel(bytes: number): string {
  return bytes >= 1e9 ? `~${(bytes / 1e9).toFixed(1)} GB` : `~${Math.round(bytes / 1e6)} MB`;
}

/**
 * Speech model status, one-click download, and archive/folder import. The status is the Rust `speech-model`
 * feed: Rust notifies on every lifecycle transition (load started or finished, import or download began or
 * ended, download progress, idle unload), so there is no polling. A command's reply is not state; the next
 * frame is.
 */
export class SpeechModelController {
  model = $state.raw<SpeechModelStatus | null>(null);
  busy = $state(false);
  /** A download started from this window is awaiting its reply. */
  downloadBusy = $state(false);
  /** Cancel was requested for the running download. */
  cancelling = $state(false);
  error = $state('');
  readonly downloadLabel = `Download speech model (${sizeLabel(SPEECH_MODEL_DOWNLOAD_BYTES)})`;
  readonly #feed = stateFeed('speech-model');
  /** The feed ended in an error or is closed before any status arrived: shown as unavailable, never as "checking". */
  readonly #unavailable = $derived(
    this.model === null
      && (this.#feed.status === 'error' || this.#feed.status === 'closed' || this.#feed.error !== null)
  );

  /** A download runs: either Rust says so, or this window just asked for one. */
  readonly downloading = $derived(this.downloadBusy || this.model?.state === 'downloading');
  /** Every byte arrived; Rust is loading the model to validate it (cancel no longer applies). */
  readonly verifying = $derived(this.downloadBusy && this.model?.state === 'loading');
  /** The one-click download is offered only while no model is installed or loadable. */
  readonly canDownload = $derived(
    !this.downloading && !this.busy && (this.model?.state === 'missing' || this.model?.state === 'error')
  );
  /** Any model operation in flight: imports and downloads exclude each other. */
  readonly locked = $derived(this.busy || this.downloading);
  /** Whole percent 0..100 of the running download; never NaN for an unknown total. */
  readonly percent = $derived.by(() => {
    const progress = this.model?.state === 'downloading' ? this.model.download : null;
    if (!progress || !(progress.totalBytes > 0)) return 0;
    return Math.max(0, Math.min(100, Math.floor((progress.receivedBytes * 100) / progress.totalBytes)));
  });

  readonly label = $derived(
    this.verifying
      ? 'Verifying speech model…'
      : this.downloading
      ? this.model?.state === 'downloading' && this.model.download && this.model.download.totalBytes > 0
        ? `Downloading speech model… ${this.percent}% (${this.model.download.file})`
        : 'Downloading speech model…'
      : this.model?.state === 'ready'
        ? `Speech model ready (${this.model.source === 'installed' ? 'installed' : 'bundled'}).`
        : this.model?.state === 'unloaded'
          ? 'Speech model installed. It loads on first use.'
          : this.model?.state === 'loading'
            ? 'Loading speech model…'
            : this.model?.state === 'missing'
              ? 'Speech model not installed.'
              : this.model?.state === 'error' || this.#unavailable
                ? 'Speech model unavailable. Download it, or import a compatible archive or folder.'
                : 'Checking speech model…'
  );

  #mounted = false;
  /** The message of the last rejected import or download (cleared when the next one starts). */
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
      if (model.state !== 'downloading') this.cancelling = false;
      // An operation in flight owns the message line until it settles.
      // A rejected operation's error stays until the user acts (a new one) or a frame carries an error of its own.
      if (!this.busy && !this.downloadBusy) this.error = model.error ?? this.#importError;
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
    if (this.locked) return;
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

  /** Rust owns the transfer and its progress; this only starts it and reports how it ended. */
  download = async () => {
    if (this.locked || !this.canDownload) return;
    const token = this.#requests.begin();
    this.downloadBusy = true;
    this.error = '';
    this.#importError = '';
    try {
      const result = await this.#api.download();
      if (!this.#mounted || !this.#requests.isCurrent(token)) return;
      this.error = result.model.error ?? '';
    } catch (error) {
      if (!this.#mounted || !this.#requests.isCurrent(token)) return;
      this.#importError = errorText(error, 'Download failed. Check your connection and try again.');
      this.error = this.#importError;
    } finally {
      if (this.#mounted && this.#requests.isCurrent(token)) {
        this.downloadBusy = false;
        this.cancelling = false;
      }
    }
  };

  /** Asks Rust to stop the running download (also one that was started before this window opened). */
  cancelDownload = async () => {
    if (!this.downloading || this.cancelling) return;
    this.cancelling = true;
    try {
      await this.#api.cancelDownload();
    } catch (error) {
      if (!this.#mounted) return;
      this.cancelling = false;
      this.error = errorText(error, 'Could not cancel the download.');
    }
  };
}
