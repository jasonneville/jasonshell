import { commands } from '../../ipc/bindings.js';
import type { ListSearchPluginsRequest, ListSearchPluginsResponse } from '../../ipc/bindings.js';
import { createLatest } from '../../lib/latest';

export type SearchPluginRow = {
  id: string;
  name: string;
  description: string | null;
  entryCount: number;
  errors: readonly string[];
  /** Enabled in settings, but no readable manifest carries this id. */
  missing: boolean;
};

type ListPlugins = (request: ListSearchPluginsRequest) => Promise<ListSearchPluginsResponse>;

/** The search plugin manifests Rust found. Whether each one is enabled lives in the shell settings. */
export class SearchPluginsController {
  list = $state.raw<ListSearchPluginsResponse | null>(null);
  loading = $state(false);
  error = $state('');
  #retained = $state.raw<readonly string[]>([]);
  readonly #latest = createLatest();
  readonly #listPlugins: ListPlugins;

  constructor(listPlugins: ListPlugins = (request) => commands.listSearchPlugins(request)) {
    this.#listPlugins = listPlugins;
  }

  mount(): () => void {
    void this.load(false);
    return () => this.#latest.retire();
  }

  reload = () => void this.load(true);

  async load(reload: boolean) {
    const token = this.#latest.begin();
    this.loading = true;
    try {
      const list = await this.#listPlugins({ reload });
      if (!this.#latest.isCurrent(token)) return;
      // A malformed reply must not take the rest of Settings down with it.
      this.list = { plugins: list?.plugins ?? [], loadErrors: list?.loadErrors ?? [] };
      this.#retained = [];
      this.error = '';
    } catch (error) {
      if (!this.#latest.isCurrent(token)) return;
      console.error('Failed to list search plugins', error);
      const detail = error instanceof Error ? error.message : '';
      this.error = detail ? `Search plugins could not be listed: ${detail}` : 'Search plugins could not be listed.';
    } finally {
      if (this.#latest.isCurrent(token)) this.loading = false;
    }
  }

  retain(id: string) {
    if (!this.#retained.includes(id)) this.#retained = [...this.#retained, id];
  }

  /** Found plugins first, then enabled ids without a file so they can still be switched off. */
  rows(enabledIds: readonly string[]): SearchPluginRow[] {
    if (!this.list) return [];
    const found = this.list.plugins.map((plugin) => ({
      id: plugin.id,
      name: plugin.name,
      description: plugin.description,
      entryCount: plugin.entryCount,
      errors: plugin.errors,
      missing: false
    }));
    const known = new Set(found.map((plugin) => plugin.id));
    return found.concat(
      [...new Set([...enabledIds, ...this.#retained])]
        .filter((id) => !known.has(id))
        .map((id) => ({ id, name: id, description: null, entryCount: 0, errors: [], missing: true }))
    );
  }
}
