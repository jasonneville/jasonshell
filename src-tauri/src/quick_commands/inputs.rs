//! Quick Commands declared inputs: pure validation, placeholder parsing and render helpers.
//!
//! `resolve_inputs`, `render_launch` and `build_environment_block` feed the launch pipeline in `quick_commands.rs`
//! (`prepare_launch`); the pure helpers here stay free of Tauri state.
//! The TypeScript mirror lives in `src/lib/quickCommandInputs.ts`; both sides are held in step by
//! `tests/fixtures/quick-command-inputs.json`.
//!
//! Placeholder syntax: `{ident}` (`[A-Za-z_][A-Za-z0-9_]*`) names an input; `{{` is a literal `{`. Any other brace
//! use (`{ 1 }`, `{}`, `${env:X}`) is literal text. Block mode never inlines values: `{name}` becomes
//! `${env:JS_INPUT_NAME}` and the value travels in the child environment.

use super::QuickCommandInputValue;
use crate::settings::{
    contains_secret_like_arg, QuickCommandEntry, QuickCommandInput, QuickCommandMode,
    QuickCommandTranscriptEntry,
};
use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fmt;
use zeroize::Zeroizing;

/// Windows limit for one `NAME=VALUE` environment string, in UTF-16 units (exclusive).
const ENV_VAR_MAX_UNITS: usize = 32_767;

pub(crate) const INPUTS_MAX: usize = 16;
pub(crate) const INPUT_LABEL_MAX_CHARS: usize = 96;
pub(crate) const INPUT_NAME_MAX_CHARS: usize = 32;
pub(crate) const INPUT_MAX_LENGTH: u32 = 4096;
pub(crate) const INPUT_DEFAULT_MAX_LENGTH: u32 = 1024;
pub(crate) const ENV_NAME_MAX_CHARS: usize = 64;
pub(crate) const DERIVED_ENV_PREFIX: &str = "JS_INPUT_";

pub(crate) const RESERVED_ENV_NAMES: &[&str] = &[
    "PATH",
    "PATHEXT",
    "SYSTEMROOT",
    "WINDIR",
    "SYSTEMDRIVE",
    "COMSPEC",
    "PSMODULEPATH",
    "PSEXECUTIONPOLICYPREFERENCE",
    "TEMP",
    "TMP",
    "USERPROFILE",
    "USERNAME",
    "USERDOMAIN",
    "HOMEDRIVE",
    "HOMEPATH",
    "APPDATA",
    "LOCALAPPDATA",
    "PROGRAMDATA",
    "PROGRAMFILES",
    "PROGRAMFILES(X86)",
    "COMMONPROGRAMFILES",
    "ALLUSERSPROFILE",
    "PUBLIC",
    "OS",
    "NUMBER_OF_PROCESSORS",
    "PROCESSOR_ARCHITECTURE",
    "COMPUTERNAME",
];

pub(crate) const RESERVED_ENV_PREFIXES: &[&str] = &[
    "PSMODULE",
    "POWERSHELL_",
    "__PS",
    "COR_",
    "CORECLR_",
    "DOTNET_",
    "COMPlus_",
    "JASONSHELL",
    "WEBVIEW2_",
    "=",
];

/// `JS_INPUT_<UPPER(name)>`: the environment variable that carries a text input (and an env-less secret).
pub(crate) fn derived_env_name(name: &str) -> String {
    format!("{DERIVED_ENV_PREFIX}{}", name.to_ascii_uppercase())
}

fn input_name(input: &QuickCommandInput) -> &str {
    match input {
        QuickCommandInput::Text { name, .. } | QuickCommandInput::Secret { name, .. } => name,
    }
}

/// Label trim rule (mirrored in TS `trimLabel`): Unicode White_Space plus U+FEFF, which `str::trim` keeps but
/// which renders as nothing.
fn trim_label(label: &str) -> &str {
    label.trim_matches(|c: char| c.is_whitespace() || c == '\u{FEFF}')
}

fn is_valid_input_name(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    name.chars().count() <= INPUT_NAME_MAX_CHARS
        && (first.is_ascii_lowercase() || first == '_')
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

fn is_valid_env_name(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    name.chars().count() <= ENV_NAME_MAX_CHARS
        && (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn is_reserved_env_name(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    RESERVED_ENV_NAMES.iter().any(|reserved| *reserved == upper)
        || RESERVED_ENV_PREFIXES
            .iter()
            .any(|prefix| upper.starts_with(&prefix.to_ascii_uppercase()))
}

/// Validates declared inputs and returns them normalized (labels trimmed). Errors carry the stable prefix
/// `quick command '<id>' input '<name>': <fragment>` so the editor can map them to fields.
pub(crate) fn validate_quick_command_inputs(
    command_id: &str,
    inputs: &[QuickCommandInput],
) -> Result<Vec<QuickCommandInput>, String> {
    if inputs.len() > INPUTS_MAX {
        return Err(format!(
            "quick command '{command_id}': too many inputs (maximum {INPUTS_MAX})"
        ));
    }
    let fail = |name: &str, fragment: &str| {
        format!("quick command '{command_id}' input '{name}': {fragment}")
    };
    let mut seen_names = HashSet::new();
    let mut seen_env = HashSet::new();
    let mut normalized = Vec::with_capacity(inputs.len());
    for input in inputs {
        let name = input_name(input);
        if !is_valid_input_name(name) {
            return Err(fail(
                name,
                "invalid name (lowercase letters, digits and underscore, 1-32 chars, not starting with a digit)",
            ));
        }
        if !seen_names.insert(name.to_string()) {
            return Err(fail(name, "duplicate name"));
        }
        let (label, max_length) = match input {
            QuickCommandInput::Text {
                label, max_length, ..
            }
            | QuickCommandInput::Secret {
                label, max_length, ..
            } => (trim_label(label), *max_length),
        };
        let label_chars = label.chars().count();
        if label_chars == 0
            || label_chars > INPUT_LABEL_MAX_CHARS
            || label.chars().any(char::is_control)
        {
            return Err(fail(
                name,
                "invalid label (1-96 characters, no control characters)",
            ));
        }
        if let Some(max) = max_length {
            if !(1..=INPUT_MAX_LENGTH).contains(&max) {
                return Err(fail(name, "invalid maxlength (1-4096)"));
            }
        }
        let env_name = match input {
            QuickCommandInput::Text { default, .. } => {
                if let Some(default) = default {
                    let limit = max_length.unwrap_or(INPUT_DEFAULT_MAX_LENGTH) as usize;
                    if default.chars().count() > limit
                        || default.chars().any(char::is_control)
                        || contains_secret_like_arg(default)
                    {
                        return Err(fail(
                            name,
                            "invalid default (within maxLength, no control characters, must not look like a secret)",
                        ));
                    }
                }
                derived_env_name(name)
            }
            QuickCommandInput::Secret { env, .. } => match env {
                Some(env) => {
                    if !is_valid_env_name(env) {
                        return Err(fail(name, "invalid env name"));
                    }
                    if is_reserved_env_name(env) {
                        return Err(fail(name, "reserved env name"));
                    }
                    env.clone()
                }
                None => derived_env_name(name),
            },
        };
        if !seen_env.insert(env_name.to_ascii_uppercase()) {
            return Err(fail(name, "duplicate env name"));
        }
        let mut input = input.clone();
        match &mut input {
            QuickCommandInput::Text { label: l, .. }
            | QuickCommandInput::Secret { label: l, .. } => {
                *l = label.to_string();
            }
        }
        normalized.push(input);
    }
    Ok(normalized)
}

/// Checks `{placeholder}` use against declared inputs. A no-op when no inputs are declared (D1), so
/// pre-existing brace-bearing commands keep loading.
pub(crate) fn validate_quick_command_placeholders(
    command_id: &str,
    inputs: &[QuickCommandInput],
    mode: QuickCommandMode,
    target_path: &str,
    args: &[String],
    commands: &[String],
) -> Result<(), String> {
    if inputs.is_empty() {
        return Ok(());
    }
    let (body, target_checked): (&[String], bool) = match mode {
        QuickCommandMode::Direct => (args, true),
        _ => (commands, false),
    };
    if target_checked && !parse_placeholders(target_path).is_empty() {
        return Err(format!(
            "quick command '{command_id}': target path must not contain placeholders"
        ));
    }
    for text in body {
        for (placeholder, after_dollar) in placeholders_with_context(text) {
            match inputs.iter().find(|input| input_name(input) == placeholder) {
                None => {
                    return Err(format!(
                        "quick command '{command_id}': unknown placeholder '{{{placeholder}}}' (write '{{{{' for a literal brace)"
                    ))
                }
                Some(QuickCommandInput::Secret { .. }) => {
                    return Err(format!(
                        "quick command '{command_id}': secret input '{placeholder}' cannot be used as a placeholder; use ${{env:NAME}} instead"
                    ))
                }
                Some(QuickCommandInput::Text { .. }) => {}
            }
            if after_dollar {
                return Err(format!(
                    "quick command '{command_id}': dollar before placeholder '{{{placeholder}}}' (write '${{env:NAME}}' for an environment variable)"
                ));
            }
        }
    }
    Ok(())
}

enum Token {
    Literal(String),
    Placeholder(String),
}

fn placeholder_end(chars: &[char], start: usize) -> Option<usize> {
    let first = *chars.get(start)?;
    if !(first.is_ascii_alphabetic() || first == '_') {
        return None;
    }
    let mut end = start + 1;
    while chars
        .get(end)
        .is_some_and(|c| c.is_ascii_alphanumeric() || *c == '_')
    {
        end += 1;
    }
    (chars.get(end) == Some(&'}')).then_some(end)
}

fn tokenize(text: &str) -> Vec<Token> {
    let chars: Vec<char> = text.chars().collect();
    let mut tokens = Vec::new();
    let mut literal = String::new();
    let mut index = 0;
    while index < chars.len() {
        let c = chars[index];
        if c == '{' {
            if chars.get(index + 1) == Some(&'{') {
                literal.push('{');
                index += 2;
                continue;
            }
            if let Some(end) = placeholder_end(&chars, index + 1) {
                if !literal.is_empty() {
                    tokens.push(Token::Literal(std::mem::take(&mut literal)));
                }
                tokens.push(Token::Placeholder(chars[index + 1..end].iter().collect()));
                index = end + 1;
                continue;
            }
        }
        literal.push(c);
        index += 1;
    }
    if !literal.is_empty() {
        tokens.push(Token::Literal(literal));
    }
    tokens
}

/// Placeholders with whether a literal `$` directly precedes them (`${tag}` reads as a PowerShell variable).
fn placeholders_with_context(text: &str) -> Vec<(String, bool)> {
    let mut previous_ends_with_dollar = false;
    let mut found = Vec::new();
    for token in tokenize(text) {
        match token {
            Token::Literal(literal) => previous_ends_with_dollar = literal.ends_with('$'),
            Token::Placeholder(name) => {
                found.push((name, previous_ends_with_dollar));
                previous_ends_with_dollar = false;
            }
        }
    }
    found
}

/// Placeholder names in order of appearance (duplicates kept).
pub(crate) fn parse_placeholders(text: &str) -> Vec<String> {
    tokenize(text)
        .into_iter()
        .filter_map(|token| match token {
            Token::Placeholder(name) => Some(name),
            Token::Literal(_) => None,
        })
        .collect()
}

/// Block mode: `{name}` becomes `${env:JS_INPUT_NAME}` and `{{` becomes `{`.
pub(crate) fn rewrite_block_placeholders(text: &str) -> String {
    tokenize(text)
        .into_iter()
        .map(|token| match token {
            Token::Literal(text) => text,
            Token::Placeholder(name) => format!("${{env:{}}}", derived_env_name(&name)),
        })
        .collect()
}

/// One environment variable to set on the child. `Debug` hides secret values.
pub(crate) struct RenderedEnv {
    pub name: String,
    /// Wiped on drop (best effort): a secret value lives here for the length of the launch.
    pub value: Zeroizing<String>,
    pub secret: bool,
}

impl fmt::Debug for RenderedEnv {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RenderedEnv")
            .field("name", &self.name)
            .field(
                "value",
                if self.secret {
                    &"[secret]"
                } else {
                    &*self.value
                },
            )
            .field("secret", &self.secret)
            .finish()
    }
}

#[derive(Debug)]
pub(crate) struct RenderedLaunch {
    /// Block mode: rewritten command lines. Empty for direct mode.
    pub commands: Vec<String>,
    /// Direct mode: argv after the target. Empty for block mode.
    pub args: Vec<String>,
    /// Ordered by declaration: text inputs always, secrets only when a non-empty value was supplied.
    pub env: Vec<RenderedEnv>,
}

/// Renders an entry with resolved values. Text values fall back to the declared default when absent.
/// Block mode never inlines values; direct mode substitutes inside one argument and never splits it (D6, D7).
pub(crate) fn render_launch<V: AsRef<str>>(
    entry: &crate::settings::QuickCommandEntry,
    values: &HashMap<String, V>,
) -> RenderedLaunch {
    let direct = entry.mode == QuickCommandMode::Direct;
    if entry.inputs.is_empty() {
        return RenderedLaunch {
            commands: if direct {
                Vec::new()
            } else {
                entry.commands.clone()
            },
            args: if direct {
                entry.args.clone()
            } else {
                Vec::new()
            },
            env: Vec::new(),
        };
    }
    let text_value = |name: &str| -> Option<String> {
        entry.inputs.iter().find_map(|input| match input {
            QuickCommandInput::Text {
                name: n, default, ..
            } if n == name => Some(
                values
                    .get(name)
                    .map(|value| value.as_ref().to_string())
                    .or_else(|| default.clone())
                    .unwrap_or_default(),
            ),
            _ => None,
        })
    };
    let optional_text = |name: &str| {
        entry.inputs.iter().any(|input| {
            matches!(input, QuickCommandInput::Text { name: n, required: false, .. } if n == name)
        })
    };

    let mut env = Vec::new();
    for input in &entry.inputs {
        match input {
            QuickCommandInput::Text { name, .. } => env.push(RenderedEnv {
                name: derived_env_name(name),
                value: Zeroizing::new(text_value(name).unwrap_or_default()),
                secret: false,
            }),
            QuickCommandInput::Secret {
                name,
                env: env_name,
                ..
            } => {
                if let Some(value) = values
                    .get(name)
                    .map(|value| value.as_ref())
                    .filter(|value| !value.is_empty())
                {
                    env.push(RenderedEnv {
                        name: env_name.clone().unwrap_or_else(|| derived_env_name(name)),
                        value: Zeroizing::new(value.to_string()),
                        secret: true,
                    });
                }
            }
        }
    }

    if !direct {
        return RenderedLaunch {
            commands: entry
                .commands
                .iter()
                .map(|command| rewrite_block_placeholders(command))
                .collect(),
            args: Vec::new(),
            env,
        };
    }

    let mut args = Vec::with_capacity(entry.args.len());
    for arg in &entry.args {
        let tokens = tokenize(arg);
        if let [Token::Placeholder(name)] = tokens.as_slice() {
            if optional_text(name) && text_value(name).is_some_and(|value| value.is_empty()) {
                continue;
            }
        }
        args.push(
            tokens
                .into_iter()
                .map(|token| match token {
                    Token::Literal(text) => text,
                    Token::Placeholder(name) => {
                        text_value(&name).unwrap_or_else(|| format!("{{{name}}}"))
                    }
                })
                .collect(),
        );
    }
    RenderedLaunch {
        commands: Vec::new(),
        args,
        env,
    }
}

pub(crate) fn declared_max_length(input: &QuickCommandInput) -> usize {
    match input {
        QuickCommandInput::Text { max_length, .. }
        | QuickCommandInput::Secret { max_length, .. } => {
            max_length.unwrap_or(INPUT_DEFAULT_MAX_LENGTH) as usize
        }
    }
}

/// The one rule for a runtime or remembered value: within `max_chars` and free of every control character
/// (NUL, line breaks, ESC, tab, DEL, C1). Mirrored by the run form's client validation.
pub(crate) fn value_is_clean(value: &str, max_chars: usize) -> bool {
    value.chars().count() <= max_chars && !value.chars().any(char::is_control)
}

/// A remembered value for `input` that may still be used: Text only, clean against the input's CURRENT
/// maxLength, and not secret-like. Shared by the store, the planner and resolution so they agree.
pub(crate) fn remembered_value_usable(input: &QuickCommandInput, value: &str) -> bool {
    matches!(input, QuickCommandInput::Text { .. })
        && value_is_clean(value, declared_max_length(input))
        && !contains_secret_like_arg(value)
}

/// Combines supplied, remembered and default values into one value per input (D4, D5).
///
/// Every text input is present (supplied, even `""`, then remembered, then default, else `""`). A secret is
/// present only when a non-empty value was supplied; remembered values never apply to it. Errors name the
/// input and never carry a value.
pub(crate) fn resolve_inputs(
    entry: &QuickCommandEntry,
    supplied: &[QuickCommandInputValue],
    remembered: &HashMap<String, String>,
) -> Result<HashMap<String, Zeroizing<String>>, String> {
    let mut given: HashMap<&str, &str> = HashMap::with_capacity(supplied.len());
    for item in supplied {
        // The name came from the renderer: bound what an error can echo back.
        let shown: String = item.name.chars().take(INPUT_NAME_MAX_CHARS).collect();
        let Some(input) = entry
            .inputs
            .iter()
            .find(|input| input_name(input) == item.name)
        else {
            return Err(format!("unknown input '{shown}'"));
        };
        if given
            .insert(item.name.as_str(), item.value.as_str())
            .is_some()
        {
            return Err(format!("input '{shown}' was supplied more than once"));
        }
        if !value_is_clean(&item.value, declared_max_length(input)) {
            return Err(format!(
                "input '{shown}' is too long or contains a control character"
            ));
        }
    }
    let mut resolved = HashMap::with_capacity(entry.inputs.len());
    for input in &entry.inputs {
        let name = input_name(input);
        match input {
            QuickCommandInput::Text {
                required, default, ..
            } => {
                let limit = declared_max_length(input);
                let value = given
                    .get(name)
                    .map(|value| (*value).to_string())
                    .or_else(|| {
                        remembered
                            .get(name)
                            .filter(|value| value_is_clean(value, limit))
                            .cloned()
                    })
                    .or_else(|| default.clone())
                    .unwrap_or_default();
                if *required && value.is_empty() {
                    return Err(format!("input '{name}' is required"));
                }
                resolved.insert(name.to_string(), Zeroizing::new(value));
            }
            QuickCommandInput::Secret { required, .. } => {
                match given.get(name).filter(|value| !value.is_empty()) {
                    Some(value) => {
                        resolved.insert(name.to_string(), Zeroizing::new((*value).to_string()));
                    }
                    None if *required => return Err(format!("input '{name}' is required")),
                    None => {}
                }
            }
        }
    }
    Ok(resolved)
}

fn os_units(value: &OsStr) -> Vec<u16> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        value.encode_wide().collect()
    }
    #[cfg(not(windows))]
    {
        value.to_string_lossy().encode_utf16().collect()
    }
}

/// Builds the UTF-16 environment block for `CreateProcessW` (`CREATE_UNICODE_ENVIRONMENT`): the base variables
/// minus those overridden (ignoring case), plus the overrides, sorted by uppercase name, double-NUL
/// terminated. `None` when there are no overrides, so the launch is then unchanged. The block holds secrets:
/// the caller drops it as `Zeroizing`.
pub(crate) fn build_environment_block(
    base: &[(OsString, OsString)],
    overrides: &[RenderedEnv],
) -> Result<Option<Zeroizing<Vec<u16>>>, String> {
    if overrides.is_empty() {
        return Ok(None);
    }
    for item in overrides {
        if item.name.is_empty() || item.name.contains(['=', '\0']) {
            return Err("invalid environment variable name".into());
        }
        if item.value.contains('\0') {
            return Err(format!(
                "environment variable '{}' has an invalid value",
                item.name
            ));
        }
    }
    let overridden: HashSet<String> = overrides
        .iter()
        .map(|item| item.name.to_uppercase())
        .collect();
    // (sort key, name units, value units)
    let mut entries: Vec<(String, Vec<u16>, Zeroizing<Vec<u16>>)> =
        Vec::with_capacity(base.len() + overrides.len());
    for (name, value) in base {
        let key = name.to_string_lossy().to_uppercase();
        if key.is_empty() || overridden.contains(&key) {
            continue;
        }
        entries.push((key, os_units(name), Zeroizing::new(os_units(value))));
    }
    for item in overrides {
        entries.push((
            item.name.to_uppercase(),
            item.name.encode_utf16().collect(),
            Zeroizing::new(item.value.encode_utf16().collect()),
        ));
    }
    entries.sort_by(|left, right| left.0.cmp(&right.0));
    // Sized up front (every `NAME=` and NUL, plus the final NUL) so filling it never reallocates and frees an
    // unwiped copy of a secret.
    let total: usize = entries
        .iter()
        .map(|(_, name, value)| name.len() + 1 + value.len() + 1)
        .sum::<usize>()
        + 1;
    let mut block: Zeroizing<Vec<u16>> = Zeroizing::new(Vec::with_capacity(total));
    for (_, name, value) in &entries {
        // Windows limits each `NAME=VALUE` string (not the whole block) to under 32,767 UTF-16 units.
        if name.len() + 1 + value.len() >= ENV_VAR_MAX_UNITS {
            return Err(format!(
                "environment variable '{}' is too large",
                String::from_utf16_lossy(name)
            ));
        }
        block.extend_from_slice(name);
        block.push(u16::from(b'='));
        block.extend_from_slice(value);
        block.push(0);
    }
    block.push(0);
    Ok(Some(block))
}

/// The `inputs` transcript line: `NAME=value` per text input, `NAME=[secret]` per secret, in env order.
pub(crate) fn inputs_transcript_entry(
    env: &[RenderedEnv],
    sequence: u64,
    at_epoch_ms: u64,
) -> Option<QuickCommandTranscriptEntry> {
    if env.is_empty() {
        return None;
    }
    let body = env
        .iter()
        .map(|item| {
            if item.secret {
                format!("{}=[secret]", item.name)
            } else {
                // Defense in depth: a text value that looks like a secret flag is masked as well.
                crate::diagnostics::mask_command_line(&format!(
                    "{}={}",
                    item.name,
                    item.value.as_str()
                ))
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    Some(QuickCommandTranscriptEntry {
        kind: "inputs".into(),
        body,
        request_id: None,
        prompt: None,
        secret: false,
        max_length: None,
        redacted: false,
        sequence,
        at_epoch_ms,
        pending: false,
    })
}
