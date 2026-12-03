# Quick Commands: console with declared inputs and in-place editor (implementation plan)

Status: implemented on branch `feat/quick-commands-inputs-editor` (2026-12-03); not yet merged, live Tauri/Windows smoke pending and consent-gated. Current behavior is in [`master_spec.md`](../../master_spec.md) ("Quick Commands panel and declared inputs") and `README.md`; this file is the original plan. Deviations from the plan as built: the narrow-layout breakpoint is 400 px (not 600) with a 460 px default panel; concurrent runs exist (Enter is refused only while another launch is in flight or that command already runs); batch-script trailing-backslash handling keeps Rust std quoting (documented limit, not escaped); the panel-open event payload carries a `kind: 'command'` field; `focusInputs` is set only for `OpenPanelReason::DeclaredInputs`. Original status: draft plan, 2026-12-01. Design source: [`docs/mockups/quick-commands-console-input-editor-draft.html`](../mockups/quick-commands-console-input-editor-draft.html) (its "Keys, focus, model and decisions" section). Source, tests and `master_spec.md` win over this file. Items marked *(inferred)* or *(verify)* were not confirmed in source.

## 0. Findings that shape the plan

1. **Settings load is strict.** `settings::load_settings_from_path` (`src-tauri/src/settings.rs:1418`) validates every entry with `validate_quick_command_entry` (`:1723`). One invalid entry fails the whole load. A new save-blocking rule must therefore not apply to entries that already exist. For example, a saved block containing `if ($x) {exit}` would suddenly fail as an "unknown placeholder". → **D1:** placeholder syntax applies only when `entry.inputs` is non-empty.
2. **The secret-key scanner checks setting keys.** `reject_secret_setting_keys` / `is_secret_key` (`settings.rs:2070-2131`) refuse any key containing `token|secret|password|credential|api_key|apikey|authorization|cookie`. The new field names are safe, and `"secret"` as the value of `kind` is fine. Remembered values must be stored as `[{name, value}]` arrays, never as an object keyed by input name.
3. **`$env:NAME` breaks next to a dot.** `{tag}.zip` would become `$env:JS_INPUT_TAG.zip`, which PowerShell reads as a property access. → **D2:** rewrite to `${env:JS_INPUT_TAG}`. The editor warns (non-blocking) when a placeholder sits inside single quotes, where nothing expands.
4. **The child inherits JasonShell's environment today.** `windows_launch::create_suspended` passes `None` as the environment to `CreateProcessW` (`quick_commands/windows_launch.rs:~238`). Injecting variables needs a full UTF-16 environment block plus `CREATE_UNICODE_ENVIRONMENT`.
5. **Search, Ctrl+K, hotkeys, voice and the CLI already share one launch path.** It runs through `plan_search_quick_command_launch`. `AutomationRun::PanelOpenRequired` (`quick_commands.rs:973`, `shell_executor.rs:431`) already opens the panel. "Needs input → open panel" extends this path; no new plumbing is needed.
6. **Escape ownership** *(verify)*: `tests/browser/ui-audit/escape.mjs` expects Escape to call `hide_command_panel`. Find that handler before Phase 3. The rename, dialog, form and editor layers must consume Escape first.
7. **A `Debug` derive leaks a value today.** `SendQuickCommandInputRequest` derives `Debug` over a plaintext `value` (`quick_commands.rs:306`). Replace it with a redacting impl, and give the new request types the same treatment. `observability::instrument_handler` logs only the command name and window, never payloads.

## 1. Current state (verified)

**Data model**
- `QuickCommandEntry { id, label, mode, target_path, args, commands, cwd, artifact_location }` (`settings.rs:501`). There is no `deny_unknown_fields`, so older builds ignore new fields.
- After validation only two modes exist, `Direct` and `CommandBlock`; legacy `PowershellFile`/`CmdFile` are rewritten into block mode.
- `QuickCommandsSettings { order_version, entries, history, list_width, completion_sound }`. `SETTINGS_VERSION = 1`.
- Rust has **no caps** on entry count, label length or command length. The renderer caps the label at 96.
- History lives in settings: `QuickCommandRunHistoryEntry` holds stdout, stderr and the transcript. `HISTORY_LIMIT=20`, `OUTPUT_LIMIT=16 KiB`, `TRANSCRIPT_LIMIT=256` (`quick_commands.rs:62-64`).
- `settings_for_caller` sends Quick Commands to `command-panel` only.
- `src/lib/quickCommands.ts` builds `coerceQuickCommandEntry` and `validateQuickCommandEntry` field by field. Unless updated, a renderer save would silently **drop `inputs`**.

**Launch**
- `run_quick_command({id})` → `build_spawn_plan` (`:1153`) → `spawn_quick_command_with_completion` (`:1237`).
- Direct mode runs `target_path` with its args, CRT-quoted. `.bat`/`.cmd` targets are wrapped in `cmd.exe /e:ON /v:OFF /d /c` with `append_batch_arg`.
- Block mode runs `pwsh.exe -NoLogo -NoProfile -Command <script>`. The whole script is on the command line.
- Ad-hoc runtime input:
  1. The child writes an OSC 777 marker.
  2. `handle_marker` (`:1694`) records the pending request.
  3. The renderer shows `CommandInputRequest.svelte`.
  4. `send_quick_command_input` writes the value to stdin and records `[redacted]` for secrets.
- A command whose text requests runtime input makes search open the panel instead of running (`requests_panel_input`, `:1131`).

**Entry points**
- Search Enter: `topBarSearchActivation.ts` → `runSearchQuickCommand`. An `openPanel` result calls `revealQuickCommand` → `show_command_panel` → `RunTarget { run_id: "" }` (reveal only).
- Ctrl+K Run: `search/actions.rs:1195`.
- Hotkeys, voice and CLI: `shell_executor::run_quick_command` → `run_for_automation`.
- The search provider matches labels only.

**ACL**
- `run_quick_command`, `send_quick_command_input` and `save_quick_commands_settings` are allowed from `command-panel` only.
- `run_search_quick_command` is `top-bar` only.
- `save_ui_state` is not granted to `command-panel`.

**Frontend**
- `CommandPanelSurface.svelte` has a list plus tabs **Configuration | Previous runs**.
- Controllers: `commandPanelController`, `commandHistoryController`, `settingsMutationQueue`; editor model in `commandEditor.ts`.
- `src/ui/` has no Dialog primitive.
- `tests/designSystemGuard.test.mjs` ratchet: new files may contain zero raw `<button>` and zero literal colours.

## 2. Data model and migration

```rust
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase", deny_unknown_fields)]
pub enum QuickCommandInput {
    Text   { name, label, required: bool, max_length: Option<u32>, default: Option<String> },
    Secret { name, label, required: bool, max_length: Option<u32>, env: Option<String> },
}
// QuickCommandEntry: #[serde(default, skip_serializing_if = "Vec::is_empty")] pub inputs: Vec<QuickCommandInput>
```

- `deny_unknown_fields` makes a hand-edited secret `default` fail loudly instead of being saved.
- `skip_serializing_if` keeps entries without inputs byte-identical on disk.
- About 23 struct literals in Rust tests need `inputs: vec![]`.

**Validation** (`validate_quick_command_inputs`, Rust authoritative, mirrored in TS):

| Rule | Limit |
|---|---|
| Count | ≤ 16 inputs |
| `name` | `^[a-z_][a-z0-9_]{0,31}$`, unique |
| `label` | 1-96 chars, no control chars |
| `maxLength` | 1..=4096, default 1024 (D4) |
| Text `default` | ≤ maxLength, no control chars, must not look secret (`contains_secret_like_arg`) |
| Env name | `^[A-Za-z_][A-Za-z0-9_]{0,63}$`, unique ignoring case (derived `JS_INPUT_<NAME>` included) |

- **Reserved env names** are refused, ignoring case: `PATH`, `PATHEXT`, `SYSTEMROOT`, `WINDIR`, `SYSTEMDRIVE`, `COMSPEC`, `PSMODULEPATH`, `PSEXECUTIONPOLICYPREFERENCE`, `TEMP`, `TMP`, `USERPROFILE`, `USERNAME`, `USERDOMAIN`, `HOMEDRIVE`, `HOMEPATH`, `APPDATA`, `LOCALAPPDATA`, `PROGRAMDATA`, `PROGRAMFILES`, `PROGRAMFILES(X86)`, `COMMONPROGRAMFILES`, `ALLUSERSPROFILE`, `PUBLIC`, `OS`, `NUMBER_OF_PROCESSORS`, `PROCESSOR_ARCHITECTURE`, `COMPUTERNAME`.
- **Reserved prefixes:** `PSMODULE`, `POWERSHELL_`, `__PS`, `COR_`, `CORECLR_`, `DOTNET_`, `COMPlus_`, `JASONSHELL`, `WEBVIEW2_`, and any name starting with `=`.
- **Placeholders** are checked only when `inputs` is non-empty (D1). Each of these is an error:
  - an unknown `{ident}`;
  - a `{secretName}` (fix: "use `${env:X}`");
  - any placeholder in `target_path`.
- `{{` means a literal `{`. An unused input is only a warning.
- Errors use a stable prefix (`quick command '<id>' input '<name>': …`) so the editor can map them to fields.

**Parity:** `tests/fixtures/quick-command-inputs.json` holds validation, parse and render cases. Rust reads it with `include_str!`; `tests/quickCommandInputs.test.mjs` reads it on the TS side.

**Compatibility:**
- Old settings file on the new build: no inputs, so behaviour is unchanged.
- New settings file on an old build (rollback): `inputs` is ignored, placeholders run as literal text, and the next save drops `inputs`. Note this in the changelog.
- No version bump.

## 3. Launch pipeline (Rust authoritative)

- **Request:** `RunQuickCommandRequest { id, #[serde(default)] inputs: Vec<QuickCommandInputValue{name, value: Zeroizing<String>}> }`.
  - Deserialize only, with a hand-written redacting `Debug`; no `Serialize`, no `Clone`.
  - Add `zeroize` as a direct dependency (it is already transitive).
  - Zeroizing is best effort: serde, IPC buffers and the WebView keep copies.
- **`resolve_inputs`** (pure, in new `quick_commands/inputs.rs`):
  - refuses unknown or duplicate names, values over `maxLength`, NUL, and CR/LF (D5);
  - text values come from what was supplied, then remembered values, then the default;
  - a required input left empty is an error;
  - an optional secret that wasn't supplied leaves its variable **unset**.
- **`render_plan`, block mode:** text inputs are set as `JS_INPUT_<NAME>`, and `{name}` is rewritten to `${env:JS_INPUT_<NAME>}`. Values never enter the script.
- **`render_plan`, direct mode:** a value is substituted inside its own argument and never split. A whole-argument `{x}` with an empty optional value drops that argument (D6). Text inputs are also exported as env vars (D7).
- **Secrets:** env vars only, in both modes.
- **Env block:** `build_environment_block`
  - starts from `std::env::vars_os()`, removes names that are overridden (ignoring case), adds the overrides;
  - sorts by uppercase name, encodes UTF-16, and must stay under 32,767 chars;
  - is zeroized after `CreateProcessW`;
  - is passed only when overrides exist, so the no-inputs path is byte-identical to today.
  - Env values go in a separate struct with no `Debug`, so existing plan equality tests keep working.
- **Transcript:**
  - A new non-pending entry `kind:"inputs"` lists `JS_INPUT_TAG=v1.2.0` and `GH_TOKEN=[secret]`, passed through `mask_command_line`.
  - `deriveQuickCommandPendingInputRequest` ignores it.
  - Whole scripts are not echoed into the transcript.
- **Secret output masking** (D8, recommended):
  - Exact secret values of at least 4 chars are replaced with `[secret]` in streamed output.
  - A held-back tail catches a value split across chunks.
  - History stdout, stderr and transcript are masked again before saving.
- **Guaranteed:** secrets never reach settings, command text, argv, the inputs line, remembered values, or CLI replies.
- **Best effort only:** echo masking (encoded output defeats it), and the child's environment, which other processes of the same user can read and which descendants inherit.

## 4. Remembered text values

Values live in a Rust-owned file written only by Rust: new `quick_commands/memory.rs`, file `jasonshell-quick-command-inputs-v1.json` (`.dev.json` in debug builds), written through `atomic_file.rs`.

```json
{ "version": 1, "commands": [ { "id": "...", "values": [ {"name":"tag","value":"v1.2.0"} ], "updatedAtEpochMs": 0 } ] }
```

- **Caps:** 256 commands (least recently used dropped first), 16 values each, each value within its input's maxLength, file ≤ 256 KiB. A corrupt or oversized file is backed up and the store starts empty.
- **Writes:** text values are stored after a successful spawn. Secrets are never stored; the types make it impossible. Saving settings prunes values for deleted commands, removed inputs, and inputs that became secret.
- **Read:** new IPC `get_quick_command_input_memory({id})`, `command-panel` only. Rust also reads the file directly when resolving search and automation runs.
- **Why not elsewhere:**
  - `ui_state` can be read by every surface and `command-panel` cannot save to it.
  - `localStorage` is invisible to Rust, which hotkey runs need.
  - Settings would bring in the secret-key scanner and the settings feed.

## 5. Entry points

`plan_search_quick_command_launch` (`quick_commands.rs:1106`) adds `OpenPanelReason { RuntimeInput, DeclaredInputs }`. `DeclaredInputs` applies when a required secret exists, or when a required text input has no remembered value and no default. `SearchQuickCommandRunResult::OpenPanel` gains a `reason` field (additive).

| Entry | Unsatisfied required inputs | Satisfied |
|---|---|---|
| Search Enter | reveal with `focusInputs: true` | run |
| Shift+Enter / Ctrl+K "open in panel" | reveal only | n/a |
| Ctrl+K Run | `RevealQuickCommand { focus_inputs: true }` | run |
| Hotkey / voice / CLI | existing `PanelOpenRequired` path, payload `focusInputs`; CLI replies "needs input; panel opened; not started" with no values | run |

- **`focusInputs` plumbing:**
  - `ShowCommandPanelRequest.focus_inputs` (`command_panel.rs:34`);
  - `RunTarget.focus_inputs`;
  - `topBarPanels.revealQuickCommand(id, opts)`;
  - the event payload (`topBarEvents.ts:66`);
  - `openNotificationTarget` opens the form. A dirty editor keeps today's blocking message.
- Voice and CLI cannot pass values in v1.
- The label-only search contract is unchanged.

## 6. Frontend

**Layout** (`src/features/command-panel/`):
- The slim list stays. Tabs become **Output | History | Edit** (`'output'|'history'|'edit'`).
- Panel ids are renamed; update `tests/browser/ui-audit/command-layout.mjs` and the notification deep link.
- "Previous runs" becomes "History" in the README and spec.

**Components**
- `CommandList.svelte`: F2 inline rename. Enter = **Run**; it opens the form when the command declares inputs.
- `CommandEditorView.svelte` becomes the Edit tab, with new pieces:
  - `InputsEditor.svelte`: rows with name, label, kind, required, max length, default or env, the "becomes `${env:…}`" hint, and remove with Undo;
  - a placeholder picker opened by typing `{`;
  - `ValidationSummary.svelte`: links that focus the bad field, plus `aria-describedby` on each field;
  - `RunPreview.svelte`: env block shown separately from the run line, secrets as `••••`.
- `CommandRunForm.svelte` slides over Output:
  - counters, show/hide on secrets (`aria-pressed`), focus trap;
  - Ctrl+Enter runs, Esc cancels;
  - prefilled from defaults and remembered values; secrets are never prefilled and are cleared from state after submit.
- `UnsavedChangesDialog.svelte`: `role="alertdialog"`, dims the whole panel, Keep editing has initial focus, plus Discard and Save and switch. Built from `src/ui` `Button` only.
- `CommandInputRequest.svelte`:
  - adds show/hide, a counter and Ctrl+Shift+I to jump to the prompt;
  - adds "Declare as an input", which opens Edit with a prefilled row and never edits the script.
- Failure banner: "Run again with new values" (secrets start empty) or "Edit command", which focuses the relevant line.
- Narrow layout (<600px, container query): the list becomes a Select and fields stack.

**Controllers and keys**
- `commandPanelController`:
  - `openEditor(focusField?)` for Ctrl+E;
  - `requestNavigation` (dirty check, then the dialog);
  - `saveEntry({andRun})` for Ctrl+S and Ctrl+Enter;
  - rename, and `#returnFocusToRow`.
- New `commandRunFormController.svelte.ts`.
- `runEntry(entry, inputs?)`.
- Escape order: rename → dialog → form → editor (dirty → dialog) → panel close. Each layer calls `preventDefault` and `stopPropagation`.

**Accessibility**
- One polite live region for "Form opened", "Saved" and "Run started". The failure banner is `role="alert"`.
- `aria-keyshortcuts` on new shortcuts.
- `src/ui` primitives and tokens only.

## 7. Phased delivery

Each phase writes its tests first and shows them failing (RED). Gates follow `master_spec.md` "Validation commands" and the E2E rule in `AGENTS.md`.

| Phase | Scope | Key tests | Live smoke |
|---|---|---|---|
| 1 | Types, validation, placeholder parser, TS mirror, shared fixture; no user-visible change | Rust serde/validation/reserved names/D1 legacy load/fixture parity; settings feed keeps defaults panel-only; node fixture + coerce keeps `inputs` | No |
| 2 | Run request with values, `resolve_inputs`/`render_plan`, env block, inputs transcript line, masking (D8), memory store, `OpenPanelReason` + `focusInputs` plumbing, `get_quick_command_input_memory` ACL | Pure render/env block tests; real Windows spawn printing `${env:JS_INPUT_TAG}` and a secret's length, with the secret absent from argv/transcript/history; batch hostile values; chunk-split masking; `Debug` contains no value; memory caps, pruning, corruption, no secrets on disk; automation reply has no values; wiring tests; regenerated capabilities | **Yes** (consent-gated): env delivery through job-contained `CreateProcessW`; hotkey or voice opening the form |
| 3 | Console layout, Output/History/Edit tabs, editor in place, F2, Ctrl+E/S/Enter, unsaved dialog (no inputs UI yet) | Component behaviour tests; new browser fixture `tests/browser/quick-command-console/` + spec (keyboard-only, light/dark, 600px); ui-audit, a11y and forced-colors suites; design baseline only goes down | Optional |
| 4 | Inputs editor, validation summary, preview, placeholder picker | Component tests (add/remove/Undo, each error with its quick fix, summary focus, preview equals fixture); browser spec checks that the Rust-mirrored error refuses the save | No |
| 5 | Pre-run form, remembered values, search/hotkey form focus, failure banner actions | Form focus, trap, secrets cleared, prefill order, counters; full Publish release journey with the exact `run_quick_command` payload asserted; `focusInputs` target opens the form | **Yes** (consent-gated): hotkey on a required-secret command |
| 6 | Prompt bar upgrades, Ctrl+Shift+I, "Declare as an input" | A prompt arriving never steals focus from the editor; Declare prefills a secret row and leaves the script unchanged | No |
| 7 | Docs and evidence | n/a | Record results or gaps |

Phase 3 can run alongside Phases 1-2. Phases 4-6 need both 1 and 2.

## 8. Risks and security review

- **Injection**
  - Block mode only ever writes `${env:…}` references into the script; review the parser for `{{` and for non-identifier braces.
  - Direct mode with normal executables uses CRT quoting, which is safe.
  - `.bat`/`.cmd` targets send values through cmd.exe parsing: run hostile-value tests, and consider D10.
  - A direct target such as `pwsh -Command {x}` parses values again. That's the user's choice; the editor warns *(inferred)*.
- **Env clobbering:** check the reserved names and prefixes in Rust at both save and launch, because the file can be hand-edited.
- **Leak surfaces:**
  - IPC payloads and devtools (*verify* devtools are off in release);
  - `Debug` impls;
  - panic and error text: errors name the input, never the value;
  - transcript and history (D8);
  - the memory store (text only, enforced by types);
  - settings (no secret field exists);
  - the child's environment (inherent; document it).
- **Load fragility:** a bad hand edit to `inputs` fails the whole settings load, the same as other invalid fields today. The fixture keeps Rust and TS validation identical.
- **Lazy teardown:** an unsaved draft can be lost when the lazy window is torn down (D11).

## 9. Open decisions (recommendation in brackets)

- **D1.** Placeholders only active when `inputs` is non-empty. [yes]
- **D2.** Rewrite to `${env:JS_INPUT_X}`, and update the mockup copy. [yes]
- **D3.** `deny_unknown_fields` on inputs, accepting that a rollback after a future `choice` kind ships would fail to load. [accept]
- **D4.** Caps: 16 inputs, maxLength ≤ 4096, default 1024. [accept]
- **D5.** Refuse CR/LF in text values in v1. [yes]
- **D6.** Direct mode: an empty optional whole-argument placeholder drops that argument. [yes]
- **D7.** Direct mode also exports text inputs as env vars. [yes]
- **D8.** Mask exact secret values in output and history, documented as best effort. [yes]
- **D9.** A "Clear remembered values" action. [v1.1]
- **D10.** Refuse `"` in values for `.bat`/`.cmd` direct targets. [yes]
- **D11.** Block idle teardown of the lazy window while the editor is dirty. [yes]

## 10. Docs to update when shipping

- **`master_spec.md`:**
  - Search providers (declared-input open reason);
  - completion banners (History tab);
  - Backend and native (env block, reserved names, masking scope);
  - Command execution / IPC (request shape, new command, `focusInputs`);
  - a remembered-values subsection;
  - Automation/CLI/hotkeys/voice;
  - Safety and no-persistence contracts (guaranteed vs best effort);
  - Active known validation gaps (pending live smoke).
- **`README.md` Quick Commands:** declared inputs, the form, secrets as env vars, the History tab, keyboard map, remembered values, the rollback note.
- **`changelog.md`:** one entry per shipped phase, per `CHANGELOG_POLICY.md`.

## Critical files

`src-tauri/src/quick_commands.rs`, `src-tauri/src/quick_commands/windows_launch.rs`, `src-tauri/src/settings.rs`, `src-tauri/src/command_panel.rs`, `src-tauri/src/shell_executor.rs`, `src-tauri/src/search/actions.rs`, `src-tauri/ipc/commands.json`, `src/lib/quickCommands.ts`, `src/features/command-panel/commandPanelController.svelte.ts`, `src/features/command-panel/commandEditor.ts`, `src/components/CommandPanelSurface.svelte`, `src/features/top-bar/topBarSearchActivation.ts`, `tests/fixtures/design-system-baseline.json`.
