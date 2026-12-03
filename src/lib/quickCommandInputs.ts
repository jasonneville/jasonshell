// Quick Commands declared inputs: renderer mirror of src-tauri/src/quick_commands/inputs.rs (Phase 1).
// Rust is authoritative; tests/fixtures/quick-command-inputs.json pins both sides to the same cases.
//
// Placeholder syntax: `{ident}` (`[A-Za-z_][A-Za-z0-9_]*`) names an input, `{{` is a literal `{`. Anything else
// (`{ 1 }`, `{}`, `${env:X}`) is literal text. Block mode never inlines values: `{name}` becomes
// `${env:JS_INPUT_NAME}` and the value travels in the child environment.

export const QUICK_COMMAND_INPUTS_MAX = 16;
export const QUICK_COMMAND_INPUT_MAX_LENGTH = 4096;
export const QUICK_COMMAND_INPUT_DEFAULT_MAX_LENGTH = 1024;
export const QUICK_COMMAND_INPUT_LABEL_MAX_CHARS = 96;
export const QUICK_COMMAND_INPUT_NAME_MAX_CHARS = 32;
export const QUICK_COMMAND_INPUT_ENV_MAX_CHARS = 64;
export const QUICK_COMMAND_INPUT_DERIVED_ENV_PREFIX = 'JS_INPUT_';

export const QUICK_COMMAND_INPUT_RESERVED_ENV_NAMES: readonly string[] = [
  'PATH',
  'PATHEXT',
  'SYSTEMROOT',
  'WINDIR',
  'SYSTEMDRIVE',
  'COMSPEC',
  'PSMODULEPATH',
  'PSEXECUTIONPOLICYPREFERENCE',
  'TEMP',
  'TMP',
  'USERPROFILE',
  'USERNAME',
  'USERDOMAIN',
  'HOMEDRIVE',
  'HOMEPATH',
  'APPDATA',
  'LOCALAPPDATA',
  'PROGRAMDATA',
  'PROGRAMFILES',
  'PROGRAMFILES(X86)',
  'COMMONPROGRAMFILES',
  'ALLUSERSPROFILE',
  'PUBLIC',
  'OS',
  'NUMBER_OF_PROCESSORS',
  'PROCESSOR_ARCHITECTURE',
  'COMPUTERNAME'
];

export const QUICK_COMMAND_INPUT_RESERVED_ENV_PREFIXES: readonly string[] = [
  'PSMODULE',
  'POWERSHELL_',
  '__PS',
  'COR_',
  'CORECLR_',
  'DOTNET_',
  'COMPlus_',
  'JASONSHELL',
  'WEBVIEW2_',
  '='
];

export type QuickCommandTextInput = {
  kind: 'text';
  name: string;
  label: string;
  required: boolean;
  maxLength?: number;
  default?: string;
};

export type QuickCommandSecretInput = {
  kind: 'secret';
  name: string;
  label: string;
  required: boolean;
  maxLength?: number;
  env?: string;
};

export type QuickCommandInput = QuickCommandTextInput | QuickCommandSecretInput;

/** The slice of a Quick Command entry the inputs rules read. */
export interface QuickCommandInputsHost {
  id: string;
  mode: 'direct' | 'commandBlock';
  targetPath: string;
  args: readonly string[];
  commands: readonly string[];
  inputs?: readonly QuickCommandInput[];
}

export interface QuickCommandRunPreviewEnv {
  name: string;
  /** `null` for secrets: a preview never holds a secret value. */
  value: string | null;
  secret: boolean;
}

export interface QuickCommandRunPreview {
  commands: string[];
  args: string[];
  env: QuickCommandRunPreviewEnv[];
}

// Unicode White_Space, matching Rust `char::is_whitespace` (JS `\s` differs: it includes U+FEFF, omits U+0085).
const WHITESPACE_CLASS = '\\t\\n\\v\\f\\r \\u0085\\u00a0\\u1680\\u2000-\\u200a\\u2028\\u2029\\u202f\\u205f\\u3000';
const LEADING_WHITESPACE = new RegExp(`^[${WHITESPACE_CLASS}]+`, 'u');
const TRAILING_WHITESPACE = new RegExp(`[${WHITESPACE_CLASS}]+$`, 'u');
const WHITESPACE_RUN = new RegExp(`[${WHITESPACE_CLASS}]+`, 'u');
const LABEL_EDGE = new RegExp(`^[${WHITESPACE_CLASS}\\ufeff]+|[${WHITESPACE_CLASS}\\ufeff]+$`, 'gu');
const SECRET_KEY_NEEDLES = [
  'token',
  'secret',
  'password',
  'credential',
  'api_key',
  'apikey',
  'authorization',
  'cookie'
];
const SECRET_VALUE_PREFIXES = ['sk-', 'ghp_', 'gho_', 'github_pat_', 'xoxb-', 'akia'];
const INPUT_NAME_PATTERN = /^[a-z_][a-z0-9_]*$/u;
const ENV_NAME_PATTERN = /^[A-Za-z_][A-Za-z0-9_]*$/u;
const TEXT_KEYS = new Set(['kind', 'name', 'label', 'required', 'maxLength', 'default']);
const SECRET_KEYS = new Set(['kind', 'name', 'label', 'required', 'maxLength', 'env']);

function isSecretKey(key: string): boolean {
  return SECRET_KEY_NEEDLES.some((needle) => key.includes(needle));
}

/** Mirrors Rust `contains_secret_like_arg` (settings.rs): ASCII-only lowercasing, `starts_with` prefixes. */
export function isSecretLikeText(value: string): boolean {
  const lowered = value.replace(/[A-Z]/gu, (char) => char.toLowerCase());
  if (lowered.includes('bearer ')) return true;
  if (SECRET_VALUE_PREFIXES.some((prefix) => lowered.startsWith(prefix))) return true;
  const equals = lowered.indexOf('=');
  if (equals >= 0) {
    const key = lowered.slice(0, equals).replace(LEADING_WHITESPACE, '').replace(TRAILING_WHITESPACE, '').replace(/^-+/u, '');
    if (isSecretKey(key)) return true;
  }
  if (lowered.startsWith('--')) {
    const flag = lowered.replace(/^-+/u, '').split(WHITESPACE_RUN).find((part) => part !== '') ?? '';
    if (isSecretKey(flag)) return true;
  }
  return false;
}

/** Label trim rule mirroring Rust `trim_label`: Unicode White_Space plus U+FEFF on both sides. */
export function trimLabel(label: string): string {
  return label.replace(LABEL_EDGE, '');
}

/** `JS_INPUT_<UPPER(name)>`: the variable that carries a text input (and an env-less secret). */
export function derivedEnvName(name: string): string {
  return `${QUICK_COMMAND_INPUT_DERIVED_ENV_PREFIX}${name.toUpperCase()}`;
}

type Token = { placeholder: false; text: string } | { placeholder: true; text: string };

function tokenize(text: string): Token[] {
  const chars = [...text];
  const tokens: Token[] = [];
  let literal = '';
  let index = 0;
  while (index < chars.length) {
    const char = chars[index];
    if (char === '{') {
      if (chars[index + 1] === '{') {
        literal += '{';
        index += 2;
        continue;
      }
      const end = placeholderEnd(chars, index + 1);
      if (end !== null) {
        if (literal) {
          tokens.push({ placeholder: false, text: literal });
          literal = '';
        }
        tokens.push({ placeholder: true, text: chars.slice(index + 1, end).join('') });
        index = end + 1;
        continue;
      }
    }
    literal += char;
    index += 1;
  }
  if (literal) tokens.push({ placeholder: false, text: literal });
  return tokens;
}

function placeholderEnd(chars: readonly string[], start: number): number | null {
  if (!/^[A-Za-z_]$/u.test(chars[start] ?? '')) return null;
  let end = start + 1;
  while (end < chars.length && /^[A-Za-z0-9_]$/u.test(chars[end])) end += 1;
  return chars[end] === '}' ? end : null;
}

/** Placeholders with whether a literal `$` directly precedes them (`${tag}` reads as a PowerShell variable). */
function placeholdersWithContext(text: string): { name: string; afterDollar: boolean }[] {
  const found: { name: string; afterDollar: boolean }[] = [];
  let previousEndsWithDollar = false;
  for (const token of tokenize(text)) {
    if (token.placeholder) {
      found.push({ name: token.text, afterDollar: previousEndsWithDollar });
      previousEndsWithDollar = false;
    } else {
      previousEndsWithDollar = token.text.endsWith('$');
    }
  }
  return found;
}

/** Placeholder names in order of appearance (duplicates kept). */
export function parsePlaceholders(text: string): string[] {
  return tokenize(text)
    .filter((token) => token.placeholder)
    .map((token) => token.text);
}

/** Block mode: `{name}` becomes `${env:JS_INPUT_NAME}` and `{{` becomes `{`. */
export function rewriteBlockPlaceholders(text: string): string {
  return tokenize(text)
    .map((token) => (token.placeholder ? `\${env:${derivedEnvName(token.text)}}` : token.text))
    .join('');
}

function charCount(value: string): number {
  return [...value].length;
}

function hasControlChar(value: string): boolean {
  return /\p{Cc}/u.test(value);
}

function isReservedEnvName(name: string): boolean {
  const upper = name.toUpperCase();
  return (
    QUICK_COMMAND_INPUT_RESERVED_ENV_NAMES.some((reserved) => reserved.toUpperCase() === upper) ||
    QUICK_COMMAND_INPUT_RESERVED_ENV_PREFIXES.some((prefix) => upper.startsWith(prefix.toUpperCase()))
  );
}

/**
 * Semantic checks mirroring Rust `validate_quick_command_inputs` and `validate_quick_command_placeholders`.
 * Returns the first error message, or `null`. Shape errors (unknown fields or kinds) are
 * `coerceQuickCommandInputs`' job.
 */
export function validateQuickCommandInputs(entry: QuickCommandInputsHost): string | null {
  const inputs = entry.inputs ?? [];
  const id = entry.id;
  if (inputs.length > QUICK_COMMAND_INPUTS_MAX) {
    return `Quick command '${id}': too many inputs (maximum ${QUICK_COMMAND_INPUTS_MAX}).`;
  }
  const fail = (name: string, fragment: string) => `Quick command '${id}' input '${name}': ${fragment}`;
  const names = new Set<string>();
  const envNames = new Set<string>();
  for (const input of inputs) {
    const { name } = input;
    if (!INPUT_NAME_PATTERN.test(name) || charCount(name) > QUICK_COMMAND_INPUT_NAME_MAX_CHARS) {
      return fail(
        name,
        'invalid name (lowercase letters, digits and underscore, 1-32 chars, not starting with a digit).'
      );
    }
    if (names.has(name)) return fail(name, 'duplicate name.');
    names.add(name);
    const label = trimLabel(input.label);
    if (!label || charCount(label) > QUICK_COMMAND_INPUT_LABEL_MAX_CHARS || hasControlChar(label)) {
      return fail(name, 'invalid label (1-96 characters, no control characters).');
    }
    const { maxLength } = input;
    if (
      maxLength !== undefined &&
      (!Number.isInteger(maxLength) || maxLength < 1 || maxLength > QUICK_COMMAND_INPUT_MAX_LENGTH)
    ) {
      return fail(name, 'invalid maxLength (1-4096).');
    }
    let envName: string;
    if (input.kind === 'text') {
      const { default: defaultValue } = input;
      if (defaultValue !== undefined) {
        const limit = maxLength ?? QUICK_COMMAND_INPUT_DEFAULT_MAX_LENGTH;
        if (charCount(defaultValue) > limit || hasControlChar(defaultValue) || isSecretLikeText(defaultValue)) {
          return fail(
            name,
            'invalid default (within maxLength, no control characters, must not look like a secret).'
          );
        }
      }
      envName = derivedEnvName(name);
    } else if (input.env !== undefined) {
      if (!ENV_NAME_PATTERN.test(input.env) || charCount(input.env) > QUICK_COMMAND_INPUT_ENV_MAX_CHARS) {
        return fail(name, 'invalid env name.');
      }
      if (isReservedEnvName(input.env)) return fail(name, 'reserved env name.');
      envName = input.env;
    } else {
      envName = derivedEnvName(name);
    }
    if (envNames.has(envName.toUpperCase())) return fail(name, 'duplicate env name.');
    envNames.add(envName.toUpperCase());
  }

  // D1: placeholders only mean something once inputs are declared; legacy brace text stays untouched.
  if (inputs.length === 0) return null;
  const direct = entry.mode === 'direct';
  if (direct && parsePlaceholders(entry.targetPath).length > 0) {
    return `Quick command '${id}': target path must not contain placeholders.`;
  }
  for (const text of direct ? entry.args : entry.commands) {
    for (const { name: placeholder, afterDollar } of placeholdersWithContext(text)) {
      const declared = inputs.find((input) => input.name === placeholder);
      if (!declared) {
        return `Quick command '${id}': unknown placeholder '{${placeholder}}' (write '{{' for a literal brace).`;
      }
      if (declared.kind === 'secret') {
        return `Quick command '${id}': secret input '${placeholder}' cannot be used as a placeholder; use \${env:NAME} instead.`;
      }
      if (afterDollar) {
        return `Quick command '${id}': dollar before placeholder '{${placeholder}}' (write '\${env:NAME}' for an environment variable).`;
      }
    }
  }
  return null;
}

export type QuickCommandInputIssueCode =
  | 'too-many'
  | 'invalid-name'
  | 'duplicate-name'
  | 'invalid-label'
  | 'invalid-max-length'
  | 'invalid-default'
  | 'invalid-env'
  | 'reserved-env'
  | 'duplicate-env'
  | 'target-placeholder'
  | 'unknown-placeholder'
  | 'secret-placeholder'
  | 'dollar-placeholder';

/** One problem found by `collectQuickCommandInputIssues`, located well enough for an editor to point at it. */
export interface QuickCommandInputIssue {
  code: QuickCommandInputIssueCode;
  /** The full Rust-mirrored message (what `validateQuickCommandInputs` returns for the first problem). */
  message: string;
  /** The message without its `Quick command '<id>'` (and input) prefix. */
  detail: string;
  /** Index into `entry.inputs` for a problem that belongs to one input. */
  inputIndex?: number;
  /** The placeholder name for placeholder problems. */
  placeholder?: string;
}

/**
 * Every problem `validateQuickCommandInputs` would report, in the same order, instead of only the first. The first
 * issue's `message` always equals `validateQuickCommandInputs(entry)`. Placeholder problems are reported once per
 * placeholder and kind.
 */
export function collectQuickCommandInputIssues(entry: QuickCommandInputsHost): QuickCommandInputIssue[] {
  const inputs = entry.inputs ?? [];
  const id = entry.id;
  const issues: QuickCommandInputIssue[] = [];
  if (inputs.length > QUICK_COMMAND_INPUTS_MAX) {
    const detail = `too many inputs (maximum ${QUICK_COMMAND_INPUTS_MAX}).`;
    issues.push({ code: 'too-many', message: `Quick command '${id}': ${detail}`, detail });
  }
  const names = new Set<string>();
  const envNames = new Set<string>();
  inputs.forEach((input, inputIndex) => {
    const { name } = input;
    const fail = (code: QuickCommandInputIssueCode, detail: string) =>
      issues.push({ code, message: `Quick command '${id}' input '${name}': ${detail}`, detail, inputIndex });
    if (!INPUT_NAME_PATTERN.test(name) || charCount(name) > QUICK_COMMAND_INPUT_NAME_MAX_CHARS) {
      fail('invalid-name', 'invalid name (lowercase letters, digits and underscore, 1-32 chars, not starting with a digit).');
    } else if (names.has(name)) {
      fail('duplicate-name', 'duplicate name.');
    }
    names.add(name);
    const label = trimLabel(input.label);
    if (!label || charCount(label) > QUICK_COMMAND_INPUT_LABEL_MAX_CHARS || hasControlChar(label)) {
      fail('invalid-label', 'invalid label (1-96 characters, no control characters).');
    }
    const { maxLength } = input;
    const maxLengthValid = maxLength === undefined || (Number.isInteger(maxLength) && maxLength >= 1 && maxLength <= QUICK_COMMAND_INPUT_MAX_LENGTH);
    if (!maxLengthValid) fail('invalid-max-length', 'invalid maxLength (1-4096).');
    let envName: string | null;
    if (input.kind === 'text') {
      const { default: defaultValue } = input;
      if (defaultValue !== undefined) {
        const limit = maxLengthValid ? maxLength ?? QUICK_COMMAND_INPUT_DEFAULT_MAX_LENGTH : QUICK_COMMAND_INPUT_DEFAULT_MAX_LENGTH;
        if (charCount(defaultValue) > limit || hasControlChar(defaultValue) || isSecretLikeText(defaultValue)) {
          fail('invalid-default', 'invalid default (within maxLength, no control characters, must not look like a secret).');
        }
      }
      envName = derivedEnvName(name);
    } else if (input.env !== undefined) {
      envName = null;
      if (!ENV_NAME_PATTERN.test(input.env) || charCount(input.env) > QUICK_COMMAND_INPUT_ENV_MAX_CHARS) fail('invalid-env', 'invalid env name.');
      else if (isReservedEnvName(input.env)) fail('reserved-env', 'reserved env name.');
      else envName = input.env;
    } else {
      envName = derivedEnvName(name);
    }
    if (envName !== null) {
      if (envNames.has(envName.toUpperCase())) fail('duplicate-env', 'duplicate env name.');
      envNames.add(envName.toUpperCase());
    }
  });

  if (inputs.length === 0) return issues;
  const direct = entry.mode === 'direct';
  if (direct && parsePlaceholders(entry.targetPath).length > 0) {
    const detail = 'target path must not contain placeholders.';
    issues.push({ code: 'target-placeholder', message: `Quick command '${id}': ${detail}`, detail });
  }
  const reported = new Set<string>();
  const report = (code: QuickCommandInputIssueCode, placeholder: string, detail: string) => {
    const key = `${code}:${placeholder}`;
    if (reported.has(key)) return;
    reported.add(key);
    issues.push({ code, message: `Quick command '${id}': ${detail}`, detail, placeholder });
  };
  for (const text of direct ? entry.args : entry.commands) {
    for (const { name: placeholder, afterDollar } of placeholdersWithContext(text)) {
      const declared = inputs.find((input) => input.name === placeholder);
      if (!declared) {
        report('unknown-placeholder', placeholder, `unknown placeholder '{${placeholder}}' (write '{{' for a literal brace).`);
      } else if (declared.kind === 'secret') {
        report('secret-placeholder', placeholder, `secret input '${placeholder}' cannot be used as a placeholder; use \${env:NAME} instead.`);
      } else if (afterDollar) {
        report('dollar-placeholder', placeholder, `dollar before placeholder '{${placeholder}}' (write '\${env:NAME}' for an environment variable).`);
      }
    }
  }
  return issues;
}

/** All problems as messages; the first element equals `validateQuickCommandInputs(entry)`. */
export function validateQuickCommandInputsAll(entry: QuickCommandInputsHost): string[] {
  return collectQuickCommandInputIssues(entry).map((issue) => issue.message);
}

/**
 * Shape check for stored inputs: mirrors Rust's `deny_unknown_fields` tagged enum. Throws on unknown kinds,
 * unknown fields and wrongly typed values. Absent or null optional fields are omitted from the result.
 */
export function coerceQuickCommandInputs(value: unknown, commandId: string): QuickCommandInput[] {
  if (value === undefined || value === null) return [];
  if (!Array.isArray(value)) throw new Error(`Quick command '${commandId}' inputs must be an array.`);
  return value.map((raw): QuickCommandInput => {
    if (typeof raw !== 'object' || raw === null || Array.isArray(raw)) {
      throw new Error(`Quick command '${commandId}': invalid input (expected an object).`);
    }
    const record = raw as Record<string, unknown>;
    const name = typeof record.name === 'string' ? record.name : '';
    const where = `Quick command '${commandId}' input '${name}'`;
    if (record.kind !== 'text' && record.kind !== 'secret') {
      throw new Error(`${where}: unknown variant '${String(record.kind)}', expected 'text' or 'secret'.`);
    }
    const allowed = record.kind === 'text' ? TEXT_KEYS : SECRET_KEYS;
    for (const key of Object.keys(record)) {
      if (!allowed.has(key)) throw new Error(`${where}: unknown field '${key}'.`);
    }
    if (typeof record.name !== 'string') throw new Error(`${where}: invalid name.`);
    if (typeof record.label !== 'string') throw new Error(`${where}: invalid label.`);
    if (typeof record.required !== 'boolean') throw new Error(`${where}: missing or invalid required flag.`);
    const base = { name: record.name, label: trimLabel(record.label), required: record.required };
    let maxLength: number | undefined;
    if (record.maxLength !== undefined && record.maxLength !== null) {
      if (typeof record.maxLength !== 'number' || !Number.isInteger(record.maxLength)) {
        throw new Error(`${where}: invalid maxLength.`);
      }
      maxLength = record.maxLength;
    }
    const optionalString = (key: 'default' | 'env', fragment: string): string | undefined => {
      const item = record[key];
      if (item === undefined || item === null) return undefined;
      if (typeof item !== 'string') throw new Error(`${where}: ${fragment}.`);
      return item;
    };
    if (record.kind === 'text') {
      const defaultValue = optionalString('default', 'invalid default');
      return {
        kind: 'text',
        ...base,
        ...(maxLength === undefined ? {} : { maxLength }),
        ...(defaultValue === undefined ? {} : { default: defaultValue })
      };
    }
    const env = optionalString('env', 'invalid env name');
    return {
      kind: 'secret',
      ...base,
      ...(maxLength === undefined ? {} : { maxLength }),
      ...(env === undefined ? {} : { env })
    };
  });
}

/**
 * Display-only preview of what a run would execute. Mirrors Rust `render_launch`: text values fall back to the
 * default, secrets appear only when a non-empty value is supplied and never carry that value.
 */
export function renderRunPreview(
  entry: QuickCommandInputsHost,
  values: Readonly<Record<string, string>>
): QuickCommandRunPreview {
  const inputs = entry.inputs ?? [];
  const direct = entry.mode === 'direct';
  if (inputs.length === 0) {
    return {
      commands: direct ? [] : [...entry.commands],
      args: direct ? [...entry.args] : [],
      env: []
    };
  }
  const textValue = (name: string): string | undefined => {
    const input = inputs.find((candidate) => candidate.name === name);
    if (!input || input.kind !== 'text') return undefined;
    return values[name] ?? input.default ?? '';
  };
  const env: QuickCommandRunPreviewEnv[] = [];
  for (const input of inputs) {
    if (input.kind === 'text') {
      env.push({ name: derivedEnvName(input.name), value: textValue(input.name) ?? '', secret: false });
    } else if ((values[input.name] ?? '') !== '') {
      env.push({ name: input.env ?? derivedEnvName(input.name), value: null, secret: true });
    }
  }
  if (!direct) {
    return { commands: entry.commands.map(rewriteBlockPlaceholders), args: [], env };
  }
  const args: string[] = [];
  for (const arg of entry.args) {
    const tokens = tokenize(arg);
    if (tokens.length === 1 && tokens[0].placeholder) {
      const input = inputs.find((candidate) => candidate.name === tokens[0].text);
      if (input?.kind === 'text' && !input.required && textValue(input.name) === '') continue;
    }
    args.push(
      tokens.map((token) => (token.placeholder ? (textValue(token.text) ?? `{${token.text}}`) : token.text)).join('')
    );
  }
  return { commands: [], args, env };
}
