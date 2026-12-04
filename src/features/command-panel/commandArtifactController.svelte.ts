import { pickQuickCommandArtifactLocation } from '../../lib/commandPanel';
import { openQuickCommandArtifactLocation, type QuickCommandEntry } from '../../lib/quickCommands';

export type ArtifactHost = {
  isDisposed(): boolean;
  /** The saved command the editor holds, if any. */
  selected(): QuickCommandEntry | null;
  structuralPending(): boolean;
  setArtifactLocation(path: string): void;
  setFormErrors(errors: string[]): void;
  setPanelError(message: string): void;
};

function errorText(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

/** The artifact folder: picking one for the editor, and opening the selected command's from History. */
export class CommandArtifactController {
  pickerBusy = $state(false);
  openBusy = $state(false);
  readonly #host: ArtifactHost;

  constructor(host: ArtifactHost) {
    this.#host = host;
  }

  pickLocation = async () => {
    if (this.#host.isDisposed() || this.pickerBusy) return;
    this.pickerBusy = true;
    this.#host.setFormErrors([]);
    try {
      const selected = await pickQuickCommandArtifactLocation();
      if (!this.#host.isDisposed() && selected !== null) this.#host.setArtifactLocation(selected);
    } catch (error) {
      if (!this.#host.isDisposed()) this.#host.setFormErrors([errorText(error)]);
    } finally {
      if (!this.#host.isDisposed()) this.pickerBusy = false;
    }
  };

  openSelectedLocation = async () => {
    const selected = this.#host.selected();
    if (!selected?.artifactLocation || this.openBusy || this.#host.structuralPending()) return;
    this.openBusy = true;
    this.#host.setPanelError('');
    try {
      await openQuickCommandArtifactLocation(selected.id);
    } catch (error) {
      if (!this.#host.isDisposed()) this.#host.setPanelError(errorText(error));
    } finally {
      if (!this.#host.isDisposed()) this.openBusy = false;
    }
  };
}
