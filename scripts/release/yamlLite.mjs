// A strict YAML subset parser, only for reading the repository's own GitHub workflow files in tests.
//
// No YAML dependency may be added to the project, and a lenient parser would let a workflow regression slip through
// the structural checks, so anything outside this subset throws `YamlLiteError` instead of being guessed at:
//   supported: block mappings and sequences (space indentation), plain / single / double quoted scalars, `|` `|-` `|+`
//              `>` `>-` block scalars, comments, `[]` and `{}`, one document (an optional leading `---`).
//   scalars:   true/false -> boolean, null/~/empty -> null, integers -> number, everything else (versions, expressions)
//              stays a string.
//   rejected:  tab indentation, anchors, aliases, tags, merge keys, non-empty flow collections, duplicate keys, a second
//              document, inconsistent indentation, unterminated quotes, multi-line quoted scalars.

export class YamlLiteError extends Error {
  constructor(message, line) {
    super(line ? `${message} (line ${line})` : message);
    this.name = 'YamlLiteError';
    this.line = line ?? null;
  }
}

const BLOCK_SCALAR = /^([|>])([+-]?)$/;

function indentOf(raw, number) {
  let count = 0;
  while (count < raw.length && raw[count] === ' ') count += 1;
  if (raw[count] === '\t') throw new YamlLiteError('tab characters are not allowed for indentation', number);
  return count;
}

/** Removes a trailing ` # comment`, ignoring `#` inside quotes. */
function stripComment(text) {
  let quote = null;
  for (let index = 0; index < text.length; index += 1) {
    const char = text[index];
    if (quote) {
      if (char === quote) quote = null;
    } else if (char === '"' || char === "'") {
      quote = char;
    } else if (char === '#' && (index === 0 || text[index - 1] === ' ')) {
      return text.slice(0, index).trimEnd();
    }
  }
  return text.trimEnd();
}

function parseQuoted(text, number) {
  const quote = text[0];
  let value = '';
  let index = 1;
  while (index < text.length) {
    const char = text[index];
    if (quote === '"' && char === '\\') {
      const next = text[index + 1];
      const escapes = { n: '\n', t: '\t', r: '\r', '"': '"', '\\': '\\', '/': '/', 0: '\0' };
      if (next === undefined || !(next in escapes)) throw new YamlLiteError('unsupported escape sequence', number);
      value += escapes[next];
      index += 2;
    } else if (quote === "'" && char === "'" && text[index + 1] === "'") {
      value += "'";
      index += 2;
    } else if (char === quote) {
      const rest = text.slice(index + 1).trim();
      if (rest !== '' && !rest.startsWith('#')) throw new YamlLiteError('unexpected text after a quoted scalar', number);
      return value;
    } else {
      value += char;
      index += 1;
    }
  }
  throw new YamlLiteError('unterminated quoted scalar', number);
}

function parseScalar(text, number) {
  const value = text.trim();
  if (value === '' || value === '~' || value === 'null') return null;
  if (value[0] === '"' || value[0] === "'") return parseQuoted(value, number);
  if (value[0] === '&' || value[0] === '*') throw new YamlLiteError('anchors and aliases are not supported', number);
  if (value[0] === '!') throw new YamlLiteError('tags are not supported', number);
  if (value[0] === '[' || value[0] === '{') {
    if (value === '[]') return [];
    if (value === '{}') return {};
    throw new YamlLiteError('flow collections other than [] and {} are not supported', number);
  }
  if (value[0] === '@' || value[0] === '`' || value[0] === '%') throw new YamlLiteError('reserved indicator at the start of a scalar', number);
  const plain = stripComment(value);
  if (plain === 'true') return true;
  if (plain === 'false') return false;
  if (/^-?(0|[1-9]\d*)$/.test(plain)) return Number(plain);
  return plain;
}

/** Splits `key: rest` (quoted or plain key); returns null when the text is not a mapping entry. */
function splitEntry(text, number) {
  let keyEnd;
  let key;
  if (text[0] === '"' || text[0] === "'") {
    const quote = text[0];
    let index = 1;
    while (index < text.length && !(text[index] === quote && !(quote === "'" && text[index + 1] === "'") && text[index - 1] !== '\\')) {
      index += quote === "'" && text[index] === "'" ? 2 : 1;
    }
    if (index >= text.length) throw new YamlLiteError('unterminated quoted key', number);
    key = parseQuoted(text.slice(0, index + 1), number);
    keyEnd = index + 1;
    if (text[keyEnd] !== ':') return null;
  } else {
    keyEnd = -1;
    for (let index = 0; index < text.length; index += 1) {
      if (text[index] === ':' && (index + 1 === text.length || text[index + 1] === ' ')) {
        keyEnd = index;
        break;
      }
      if (text[index] === '"' || text[index] === "'") return null;
    }
    if (keyEnd <= 0) return null;
    key = text.slice(0, keyEnd).trim();
    if (key[0] === '&' || key[0] === '*') throw new YamlLiteError('anchors and aliases are not supported', number);
    if (key[0] === '!') throw new YamlLiteError('tags are not supported', number);
    if (key === '<<') throw new YamlLiteError('merge keys are not supported', number);
    if (key === '?' || key === '-') return null;
  }
  const rest = text.slice(keyEnd + 1);
  if (rest !== '' && rest[0] !== ' ') return null;
  return { key, rest: rest.trim() };
}

export function parse(source) {
  if (typeof source !== 'string') throw new YamlLiteError('source must be a string');
  const rawLines = source.replace(/\r\n?/g, '\n').split('\n');
  const lines = rawLines.map((raw, index) => ({ raw, number: index + 1, indent: -1, text: '' }));
  let cursor = 0;
  let documentStarted = false;

  const prepare = (line) => {
    if (line.indent !== -1) return;
    const body = line.raw.replace(/\s+$/, '');
    if (body.trim() === '') {
      line.indent = Infinity;
      line.text = '';
      return;
    }
    line.indent = indentOf(body, line.number);
    line.text = body.slice(line.indent);
  };

  /** The next line that carries content (not blank, not comment-only), or null. */
  const peek = () => {
    while (cursor < lines.length) {
      const line = lines[cursor];
      prepare(line);
      if (line.text === '' || line.text.startsWith('#')) {
        cursor += 1;
        continue;
      }
      if (line.text === '---' || line.text.startsWith('--- ')) {
        if (documentStarted) throw new YamlLiteError('multiple documents are not supported', line.number);
        documentStarted = true;
        cursor += 1;
        continue;
      }
      if (line.text === '...') throw new YamlLiteError('document end markers are not supported', line.number);
      documentStarted = true;
      return line;
    }
    return null;
  };

  const blockScalar = (indicator, parentIndent, number) => {
    const [, style, chomp] = BLOCK_SCALAR.exec(indicator);
    const collected = [];
    let contentIndent = -1;
    while (cursor < lines.length) {
      const line = lines[cursor];
      const body = line.raw.replace(/\s+$/, '');
      if (body.trim() === '') {
        collected.push('');
        cursor += 1;
        continue;
      }
      const indent = indentOf(body, line.number);
      if (indent <= parentIndent) break;
      if (contentIndent === -1) contentIndent = indent;
      if (indent < contentIndent) throw new YamlLiteError('block scalar line is indented less than its first line', line.number);
      collected.push(body.slice(contentIndent));
      cursor += 1;
    }
    let trailingBlank = 0;
    while (collected.length > 0 && collected[collected.length - 1] === '') {
      collected.pop();
      trailingBlank += 1;
    }
    if (contentIndent === -1) return '';
    let text;
    if (style === '|') {
      text = collected.join('\n');
    } else {
      text = collected.reduce((acc, current, index) => {
        if (index === 0) return current;
        const previous = collected[index - 1];
        if (current === '') return `${acc}\n`;
        return previous === '' ? `${acc}${current}` : `${acc} ${current}`;
      }, '');
    }
    if (chomp === '-') return text;
    if (chomp === '+') return `${text}\n${'\n'.repeat(trailingBlank)}`;
    return `${text}\n`;
  };

  const valueAfter = (rest, parentIndent, number, allowSameIndentSequence) => {
    if (BLOCK_SCALAR.test(rest)) return blockScalar(rest, parentIndent, number);
    if (rest !== '' && !rest.startsWith('#')) return parseScalar(rest, number);
    const next = peek();
    if (next && next.indent > parentIndent) return parseBlock(next.indent);
    if (allowSameIndentSequence && next && next.indent === parentIndent && (next.text === '-' || next.text.startsWith('- '))) return parseBlock(next.indent);
    return null;
  };

  const parseMapping = (indent) => {
    const result = {};
    for (;;) {
      const line = peek();
      if (!line || line.indent < indent) return result;
      if (line.indent > indent) throw new YamlLiteError('inconsistent indentation', line.number);
      if (line.text === '-' || line.text.startsWith('- ')) throw new YamlLiteError('a sequence item cannot appear inside a mapping', line.number);
      const entry = splitEntry(line.text, line.number);
      if (!entry) throw new YamlLiteError('expected a "key: value" entry', line.number);
      if (Object.hasOwn(result, entry.key)) throw new YamlLiteError(`duplicate key "${entry.key}"`, line.number);
      cursor += 1;
      result[entry.key] = valueAfter(entry.rest, indent, line.number, true);
    }
  };

  const parseSequence = (indent) => {
    const result = [];
    for (;;) {
      const line = peek();
      if (!line || line.indent < indent) return result;
      if (line.indent > indent) throw new YamlLiteError('inconsistent indentation', line.number);
      if (!(line.text === '-' || line.text.startsWith('- '))) return result;
      const afterDash = line.text.slice(1);
      const offset = afterDash.length - afterDash.trimStart().length;
      const rest = afterDash.trimStart();
      if (rest === '' || rest.startsWith('#')) {
        cursor += 1;
        const next = peek();
        result.push(next && next.indent > indent ? parseBlock(next.indent) : null);
        continue;
      }
      const entry = rest === '-' || rest.startsWith('- ') ? null : splitEntry(rest, line.number);
      if (entry || rest === '-' || rest.startsWith('- ')) {
        // The first entry of the item sits on the dash line: re-seat it at its own column and parse the block from there.
        line.indent = indent + 1 + offset;
        line.text = rest;
        result.push(parseBlock(line.indent));
      } else {
        cursor += 1;
        result.push(BLOCK_SCALAR.test(rest) ? blockScalar(rest, indent, line.number) : parseScalar(rest, line.number));
      }
    }
  };

  function parseBlock(indent) {
    const line = peek();
    if (!line) return null;
    return line.text === '-' || line.text.startsWith('- ') ? parseSequence(indent) : parseMapping(indent);
  }

  const first = peek();
  if (!first) return null;
  const isCollection = first.text === '-' || first.text.startsWith('- ') || splitEntry(first.text, first.number) !== null;
  const document = isCollection ? parseBlock(first.indent) : (cursor += 1, parseScalar(first.text, first.number));
  const trailing = peek();
  if (trailing) throw new YamlLiteError('unexpected content after the document', trailing.number);
  return document;
}
