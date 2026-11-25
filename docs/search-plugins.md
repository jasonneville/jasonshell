# Search plugins (manifest schema version 1)

Status: current reference. Source and tests win on conflict: `src-tauri/src/search_plugins.rs` (parsing and loading), `src-tauri/src/search/providers/plugins.rs` (rows), `src-tauri/src/search_plugins_tier3_tests.rs`, `src-tauri/src/search/providers/plugins_tier3_tests.rs`.

A search plugin is a JSON data file. No code is loaded and nothing runs when a manifest is read. An entry can only open an http(s) URL, open an existing local file or folder (no arguments), or run an existing saved Quick Command by id. Plugins are off until you enable them in **Settings → Search**.

## Where files live and how they load

- Folder: `%LOCALAPPDATA%\JasonShell\search-plugins\`. Only regular `*.json` files are read; subfolders and symbolic links are skipped. Files are read in file-name order.
- At most 32 files are read (extra files are listed as errors); each file is at most 64 KiB. A UTF-8 byte-order mark is accepted.
- The folder is re-checked at most once a second (file names, sizes and modified times) and reloaded when the stamp changes, so an edit shows up on the next search or when Settings lists plugins. Settings shows each plugin, an enable toggle, and a per-file error list. Errors name the file (never a path) and never echo manifest content.
- A plugin yields rows only when its `id` is in the saved `search.enabledPlugins` list (at most 64 ids, each matching the id rule below). Disabled plugins are parsed for the Settings list but never searched.
- Each plugin contributes at most 5 rows per query.

## Schema

Parsing is strict: any field not listed here is an error (`UnknownField`), and a missing required field is an error.

Manifest (object):

| Field | Required | Rules |
|---|---|---|
| `schemaVersion` | yes | the number `1`; any other number is `UnsupportedVersion` |
| `id` | yes | `^[a-z0-9][a-z0-9._-]{0,63}$`; unique across all files (a later file reusing an id is `DuplicatePluginId`) |
| `name` | yes | 1-80 characters, no control characters |
| `description` | no | 1-200 characters, no control characters |
| `entries` | yes | 1-100 entries; entry ids unique inside the file |

Entry (object):

| Field | Required | Rules |
|---|---|---|
| `kind` | yes | `"static"` or `"template"` |
| `id` | yes | same id rule as the plugin id |
| `title` | yes | 1-80 characters, no control characters |
| `keywords` | static only | up to 8 words, each 1-32 characters of `a-z`, `0-9`, `-`; extra search terms for the entry (not allowed on a template) |
| `keyword` | template only, required | one trigger word, 1-32 characters of `a-z`, `0-9`, `-` (not allowed on a static entry) |
| `action` | yes | one of the actions below |

Actions (object with `type`):

| `type` | Fields | Rules |
|---|---|---|
| `openUrl` | `url` | validated http(s) URL (no credentials, whitespace, control characters, backslashes or other schemes). A static URL may not contain `{` or `}`. A template URL must contain exactly one `{query}`, after the host, and no other braces |
| `openPath` | `path` | absolute drive path such as `C:\Work\Project`, at most 260 characters; no UNC, device (`\\?\`), relative, `..`, stream (`:`) or reserved-name (`CON`, `PRN`, `AUX`, `NUL`, `COM1-9`, `LPT1-9`) forms, no `" < > \| * ? /`; a trailing dot or space in a component is refused. Static entries only |
| `runQuickCommand` | `commandId` | 1-64 characters of letters, digits, `_`, `-`; must name an existing saved Quick Command at activation. Static entries only |

A template entry must use `openUrl` with a `{query}` URL; a template with any other action is `TemplateWithoutPlaceholder`.

## How entries match

- Static entries match the typed text against the title and `keywords` with the shared search matcher.
- Template entries match only as `<keyword> <text>` (the keyword compares ASCII case-insensitively, the text after it must not be empty). The text is percent-encoded as UTF-8 (everything except letters, digits, `-`, `.`, `_`, `~`), substituted for `{query}`, and the resulting URL is validated again before it is opened, so typed text cannot change the scheme, host or length class. The row title shows the first 60 characters of the text.
- `openPath` rows are shown as a folder when the path was a folder on a fixed local drive when the plugins were loaded, otherwise as a file. A search never touches the disk for a plugin path; the path is checked when you activate the row.
- Plugin rows use the normal row actions (`Ctrl+K`): URL rows open or copy the URL, Quick Command rows run, show in panel or copy the label. Static plugin entries count toward the usage ranking; template text never does.

## Examples

A static URL, a keyword template, a folder, a file and a Quick Command:

```json
{
  "schemaVersion": 1,
  "id": "work",
  "name": "Work shortcuts",
  "description": "Links and folders I open every day",
  "entries": [
    {
      "kind": "static",
      "id": "wiki",
      "title": "Team wiki",
      "keywords": ["wiki", "docs"],
      "action": { "type": "openUrl", "url": "https://wiki.example.com/" }
    },
    {
      "kind": "template",
      "id": "ticket",
      "title": "Search tickets",
      "keyword": "ticket",
      "action": { "type": "openUrl", "url": "https://tracker.example.com/search?q={query}" }
    },
    {
      "kind": "static",
      "id": "project",
      "title": "Project folder",
      "action": { "type": "openPath", "path": "C:\\Work\\Project" }
    },
    {
      "kind": "static",
      "id": "notes",
      "title": "Daily notes",
      "action": { "type": "openPath", "path": "C:\\Work\\notes.txt" }
    },
    {
      "kind": "static",
      "id": "deploy",
      "title": "Deploy staging",
      "keywords": ["staging"],
      "action": { "type": "runQuickCommand", "commandId": "deploy-staging" }
    }
  ]
}
```

Typing `ticket login bug` shows `Search tickets: login bug` and opens `https://tracker.example.com/search?q=login%20bug`.

Common errors (shown in Settings): `The file has a field this version does not support` (an unknown field or a field on the wrong kind), `A template URL needs exactly one {query} after the host`, `A static URL may not contain braces`, `A path is not an absolute drive path`, `Two entries share one id`, `Another file already defines this plugin id`, `Only the first 32 files are read`, `The file is larger than 64 KiB`, `More than 100 entries`.
