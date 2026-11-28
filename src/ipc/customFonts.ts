// SEC-09: Settings "Install font" goes through this one wrapper. Rust downloads the Google font once into local
// app data; the webview only ever loads the local `http://font.localhost/<id>/font.css` stylesheet.
import { commands, type InstalledFont } from './bindings.js';

export type { InstalledFont };

/** Downloads (once) the font behind a normalized `https://fonts.googleapis.com/css2?...` URL. */
export function installCustomFont(cssUrl: string): Promise<InstalledFont> {
  return commands.installCustomFont(cssUrl);
}
